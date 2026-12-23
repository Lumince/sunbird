//! Puts the avatars of who reacted on each reaction, like Vencord's
//! `WhoReacted`.
//!
//! A message Discord draws tells its reactions but not who added them, so those
//! are asked for one reaction at a time, the message drawn last first. When a
//! reaction comes or goes, only that one is asked for again, and who it showed
//! before stays until then. Discord can draw the change much later, like once
//! its window is back, and has this asked again when it does.

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      VecDeque,
   },
};

use sunbird::plugin::{
   discord::{
      Response,
      get,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      sleep,
   },
   json::Value,
   stores::drawn_message,
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
   },
};
use sunbird_sdk::{
   Decoration,
   Event,
};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "avatars",
      title = "Avatars per reaction",
      description = "How many people to show on each reaction, from 1 to 10. The rest are counted",
      default = 5.0
   )]
   avatars:        f64,
   #[setting(
      key = "reactionLimit",
      title = "Most reactions",
      description = "Skip messages with more different reactions than this, from 1 to 20",
      default = 8.0
   )]
   reaction_limit: f64,
   #[setting(
      key = "reactorLimit",
      title = "Most people",
      description = "Skip reactions more people than this added. 0 never skips one",
      default = 0.0
   )]
   reactor_limit:  f64,
}

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Tag)]
enum Hook {
   Draw,
   Changed,
   Cleared,
   /// Asks for the people who are missing.
   Fetch,
}

/// Messages whose reactions are kept, the oldest dropped first.
const KEPT: usize = 512;
/// Between two requests, as Vencord waits.
const PACE_MS: u32 = 250;
/// How long Discord gets to draw a changed reaction.
const DRAW_MS: u32 = 500;
/// Before asking again after a failure.
const RETRY_MS: u32 = 2000;
const RATE_LIMITED: u16 = 429;
/// How often one reaction is asked for before it is left alone.
const TRIES: u8 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Reaction {
   /// The emoji as the reaction route takes it.
   key:    String,
   /// A custom emoji's id or a unicode emoji, as the client tells reactions
   /// apart.
   emoji:  String,
   /// How many people added it, those of the super reaction beside it apart.
   total:  u64,
   people: Vec<Person>,
   /// Whether `people` is current.
   known:  bool,
   /// Requests that failed since `people` was current.
   failed: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Person {
   id:     u64,
   /// Their avatar's hash, empty for a default one.
   avatar: String,
}

struct Reacted {
   channel:   u64,
   reactions: Vec<Reaction>,
}

#[derive(Default)]
struct State {
   messages:       HashMap<u64, Reacted>,
   order:          VecDeque<u64>,
   waiting:        VecDeque<u64>,
   fetching:       bool,
   drawn:          Option<Decorator>,
   _subscriptions: Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn whole(value: f64, low: f64, high: f64) -> usize {
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "clamped to a small range"
   )]
   let value = value.round().clamp(low, high) as usize;
   value
}

/// `text` as one part of a URL's path.
fn escaped(text: &str) -> String {
   text
      .bytes()
      .map(|byte| {
         if byte.is_ascii_alphanumeric() || b"-_.~:".contains(&byte) {
            char::from(byte).to_string()
         } else {
            format!("%{byte:02X}")
         }
      })
      .collect()
}

/// An emoji as the reaction route takes it and as [`Reaction::emoji`], `None`
/// for a deleted one.
fn emoji(value: &Value) -> Option<(String, String)> {
   let name = value.get("name").and_then(|name| name.text()).filter(|name| !name.is_empty())?;
   Some(match value.get("id").and_then(|id| id.unsigned()) {
      Some(id) => (format!("{}:{id}", escaped(&name)), id.to_string()),
      None => (escaped(&name), name),
   })
}

/// The reactions message `id` was last drawn with and its channel, nothing
/// where it has none or more than the settings take.
fn drawn(id: u64) -> Option<Reacted> {
   let message = drawn_message(id)?;
   let channel = message.channel()?;
   let options = Options::load();
   let reactions = message
      .json()
      .get("reactions")?
      .items()
      .iter()
      .filter_map(|reaction| {
         let (key, emoji) = emoji(&reaction.get("emoji")?)?;
         let all = reaction.get("count")?.unsigned()?;
         let supers = reaction
            .get("count_details")
            .and_then(|details| details.get("burst"))
            .and_then(|burst| burst.unsigned())
            .unwrap_or(0);
         let total = all.saturating_sub(supers);
         (total > 0).then_some(Reaction {
            key,
            emoji,
            total,
            people: Vec::new(),
            known: false,
            failed: 0,
         })
      })
      .collect::<Vec<_>>();
   if reactions.is_empty() || reactions.len() > whole(options.reaction_limit, 1.0, 20.0) {
      return None;
   }
   let most = whole(options.reactor_limit, 0.0, 1e6) as u64;
   let reactions = reactions
      .into_iter()
      .filter(|reaction| most == 0 || reaction.total <= most)
      .collect();
   Some(Reacted { channel, reactions })
}

/// Reads message `id` as it is drawn now, keeps who is known already, and has
/// the rest asked for. Whether nothing is missing.
fn read(id: u64) -> bool {
   let now = drawn(id);
   let ready = STATE.with_borrow_mut(|state| {
      let Some(mut now) = now else {
         if state.messages.remove(&id).is_some() {
            state.order.retain(|kept| *kept != id);
         }
         return true;
      };
      if let Some(before) = state.messages.remove(&id) {
         for reaction in &mut now.reactions {
            if let Some(old) = before.reactions.iter().find(|old| old.key == reaction.key) {
               reaction.known = old.known && old.total == reaction.total;
               reaction.failed = old.failed;
               reaction.people.clone_from(&old.people);
            }
         }
      } else {
         state.order.push_back(id);
      }
      let ready = now.reactions.iter().all(|reaction| reaction.known);
      state.messages.insert(id, now);
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.messages.remove(&old);
         }
      }
      if !ready {
         state.waiting.retain(|waiting| *waiting != id);
         state.waiting.push_back(id);
      }
      ready
   });
   if !ready {
      defer(Hook::Fetch.into(), id);
   }
   ready
}

fn redraw(id: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(drawn) = &state.drawn {
         drawn.invalidate(id);
      }
   });
}

/// One GET, again after each wait Discord asks for.
async fn ask(path: String) -> Option<Response> {
   for _ in 0..TRIES {
      let answer = get(path.clone()).await.ok()?;
      if answer.status != RATE_LIMITED {
         return Some(answer);
      }
      let secs = Value::parse(&answer.body)
         .and_then(|body| body.get("retry_after")?.number())
         .unwrap_or(1.0);
      #[expect(
         clippy::cast_possible_truncation,
         clippy::cast_sign_loss,
         reason = "clamped to a minute"
      )]
      sleep((secs.clamp(0.0, 60.0) * 1000.0) as u32 + PACE_MS).await;
   }
   None
}

/// Up to `most` people who added `reaction` to message `id`, `None` when it is
/// worth asking again.
async fn people(channel: u64, id: u64, reaction: &Reaction, most: usize) -> Option<Vec<Person>> {
   let answer = ask(format!(
      "/channels/{channel}/messages/{id}/reactions/{}?limit={most}&type=0",
      reaction.key,
   ))
   .await?;
   // A deleted message or a channel out of reach stays that way.
   if (400..500).contains(&answer.status) {
      return Some(Vec::new());
   }
   if answer.status != 200 {
      return None;
   }
   let people = Value::parse(&answer.body)?
      .items()
      .iter()
      .filter_map(|user| {
         Some(Person {
            id:     user.get("id")?.unsigned()?,
            avatar: user.get("avatar").and_then(|hash| hash.text()).unwrap_or_default(),
         })
      })
      .collect();
   sleep(PACE_MS).await;
   Some(people)
}

/// Asks for everyone missing, the message drawn last first.
async fn fetch() {
   if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.fetching, true)) {
      return;
   }
   while let Some(id) = STATE.with_borrow_mut(|state| state.waiting.pop_back()) {
      let missing = STATE.with_borrow(|state| {
         state.messages.get(&id).map(|message| {
            let missing = message
               .reactions
               .iter()
               .filter(|reaction| !reaction.known)
               .cloned()
               .collect::<Vec<_>>();
            (message.channel, missing)
         })
      });
      let Some((channel, missing)) = missing.filter(|(_, missing)| !missing.is_empty()) else {
         continue;
      };
      let most = whole(Options::load().avatars, 1.0, 10.0);
      let mut again = false;
      for reaction in missing {
         let found = people(channel, id, &reaction, most).await;
         STATE.with_borrow_mut(|state| {
            let kept = state.messages.get_mut(&id).and_then(|message| {
               message.reactions.iter_mut().find(|kept| kept.key == reaction.key)
            });
            // One that changed meanwhile is asked for again.
            if let Some(kept) = kept
               && kept.total == reaction.total
            {
               if let Some(found) = found {
                  kept.people = found;
                  kept.known = true;
                  kept.failed = 0;
               } else {
                  kept.failed += 1;
                  kept.known = kept.failed >= TRIES;
                  again |= !kept.known;
               }
            }
         });
      }
      if again {
         sleep(RETRY_MS).await;
         STATE.with_borrow_mut(|state| {
            if !state.waiting.contains(&id) {
               state.waiting.push_front(id);
            }
         });
      }
      redraw(Some(id));
   }
   STATE.with_borrow_mut(|state| state.fetching = false);
}

/// `reaction` as `message-reactions` takes it, `None` while nobody is known.
fn piece(reaction: &Reaction, most: usize) -> Option<Piece> {
   if reaction.people.is_empty() {
      return None;
   }
   let mut text = reaction.emoji.clone();
   for person in reaction.people.iter().take(most) {
      text.push_str(&format!(" {}:{}", person.id, person.avatar));
   }
   let shown = reaction.people.len().min(most) as u64;
   let more = reaction.total.saturating_sub(shown);
   if more > 0 {
      text.push_str(&format!(" +{more}"));
   }
   Some(Piece {
      text,
      color: None,
      icons: Vec::new(),
   })
}

struct WhoReacted;

#[sunbird_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [gateway, discord_read],
   description: "Shows the avatars of who reacted on each reaction",
   version: "2.0.1",
   author: "Lumince",
   tags: Hook,
   enabled: false,
)]
impl Plugin for WhoReacted {
   async fn init() -> Result<(), String> {
      let any = || Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let subscriptions = [
         (Hook::Changed, Event::MessageReactionAdd),
         (Hook::Changed, Event::MessageReactionAddMany),
         (Hook::Changed, Event::MessageReactionRemove),
         (Hook::Cleared, Event::MessageReactionRemoveAll),
         (Hook::Cleared, Event::MessageReactionRemoveEmoji),
      ]
      .into_iter()
      .map(|(hook, event)| subscribe(hook.into(), event.name(), any()))
      .collect::<Result<Vec<_>, _>>()?;
      let drawn = decorate(Hook::Draw.into(), Decoration::MessageReactions.name(), 0)?;
      STATE.with_borrow_mut(|state| {
         state._subscriptions = subscriptions;
         state.drawn = Some(drawn);
      });
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      STATE.with_borrow_mut(|state| {
         state.messages.clear();
         state.order.clear();
         state.waiting.clear();
      });
      redraw(None);
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let json = payload.json();
      let Some(id) = json.get("message_id").and_then(|id| id.unsigned()) else {
         return;
      };
      // A message nobody is looking at asks when it is drawn.
      let shown = STATE.with_borrow_mut(|state| {
         let Some(message) = state.messages.get_mut(&id) else {
            return false;
         };
         let changed = json.get("emoji").and_then(|value| emoji(&value));
         for reaction in &mut message.reactions {
            // Someone can take a reaction back as another adds it, which
            // leaves the count as it was.
            if changed.as_ref().is_none_or(|(key, _)| *key == reaction.key) {
               reaction.known = false;
               reaction.failed = 0;
            }
         }
         true
      });
      if !shown && drawn_message(id).is_none() {
         return;
      }
      sleep(DRAW_MS).await;
      if read(id) {
         redraw(Some(id));
      }
   }

   async fn deferred(_tag: Hook, _id: u64) {
      fetch().await;
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      read(id);
      let most = whole(Options::load().avatars, 1.0, 10.0);
      let pieces = STATE.with_borrow(|state| {
         let message = state.messages.get(&id)?;
         Some(
            message
               .reactions
               .iter()
               .filter_map(|reaction| piece(reaction, most))
               .collect::<Vec<_>>(),
         )
      })?;
      (!pieces.is_empty()).then_some(Rendered { pieces, tint: None })
   }
}
