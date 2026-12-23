//! Names who reacted under a message, like Vencord's `WhoReacted`, which shows
//! their avatars on the reactions.
//!
//! A message Discord draws tells its reactions but not who added them, so those
//! are asked for one reaction at a time, the message drawn last first. When a
//! reaction comes or goes, only that one is asked for again, and what it said
//! before shows until then.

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
      key = "names",
      title = "Names per reaction",
      description = "How many people to name for each reaction, from 1 to 20. The rest are counted",
      default = 5.0
   )]
   names:          f64,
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
   #[setting(
      key = "clickable",
      title = "Clickable names",
      description = "Show people as mentions, which open their profile. Someone Discord hasn't \
                     loaded shows as unknown",
      default = false
   )]
   clickable:      bool,
}

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Tag)]
enum Hook {
   Line,
   Changed,
   Cleared,
   /// Asks for the names that are missing.
   Fetch,
}

/// Messages whose reactions are kept, the oldest dropped first.
const KEPT: usize = 512;
/// Messages waiting for names. Scrolling past more drops the oldest, which ask
/// again when they are drawn again.
const WAITING: usize = 30;
/// Between two requests, as Vencord waits.
const PACE_MS: u32 = 250;
/// How long Discord gets to draw a changed reaction.
const DRAW_MS: u32 = 500;
const RATE_LIMITED: u16 = 429;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Reaction {
   /// The emoji as the reaction route takes it.
   key:    String,
   /// The emoji as Discord markup.
   label:  String,
   /// How many people added it, and how many of those as a super reaction.
   total:  u64,
   supers: u64,
   people: Vec<Person>,
   /// Whether `people` is current.
   known:  bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Person {
   id:   u64,
   name: String,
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
   line:           Option<Decorator>,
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

/// `text` drawn as it is, not as markup.
fn plain(text: &str) -> String {
   text
      .chars()
      .flat_map(|c| [c.is_ascii_punctuation().then_some('\\'), Some(c)])
      .flatten()
      .filter(|c| !c.is_control())
      .collect()
}

/// An emoji as the reaction route takes it and as markup, `None` for a deleted
/// one.
fn emoji(value: &Value) -> Option<(String, String)> {
   let name = value.get("name").and_then(|name| name.text()).filter(|name| !name.is_empty())?;
   let Some(id) = value.get("id").and_then(|id| id.unsigned()) else {
      return Some((escaped(&name), name));
   };
   let animated = value.get("animated").and_then(|on| on.boolean()).unwrap_or(false);
   let mark = if animated { "a" } else { "" };
   Some((format!("{}:{id}", escaped(&name)), format!("<{mark}:{name}:{id}>")))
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
         let (key, label) = emoji(&reaction.get("emoji")?)?;
         let total = reaction.get("count")?.unsigned()?;
         let supers = reaction
            .get("count_details")
            .and_then(|details| details.get("burst"))
            .and_then(|burst| burst.unsigned())
            .unwrap_or(0);
         (total > 0).then_some(Reaction {
            key,
            label,
            total,
            supers: supers.min(total),
            people: Vec::new(),
            known: false,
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
         state.messages.remove(&id);
         return true;
      };
      if let Some(before) = state.messages.remove(&id) {
         for reaction in &mut now.reactions {
            if let Some(old) = before.reactions.iter().find(|old| old.key == reaction.key) {
               reaction.known = old.known
                  && (old.total, old.supers) == (reaction.total, reaction.supers);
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
         while state.waiting.len() > WAITING {
            if let Some(old) = state.waiting.pop_front() {
               state.messages.remove(&old);
            }
         }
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
      if let Some(line) = &state.line {
         line.invalidate(id);
      }
   });
}

/// One GET, again after the wait Discord asks for.
async fn ask(path: String) -> Option<Response> {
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
   get(path).await.ok()
}

/// Up to `most` people who added `reaction` to message `id`, `None` when
/// Discord won't say.
async fn people(channel: u64, id: u64, reaction: &Reaction, most: usize) -> Option<Vec<Person>> {
   let mut people = Vec::<Person>::new();
   for (kind, count) in [(0, reaction.total - reaction.supers), (1, reaction.supers)] {
      if count == 0 || people.len() >= most {
         continue;
      }
      let path = format!(
         "/channels/{channel}/messages/{id}/reactions/{}?limit={}&type={kind}",
         reaction.key,
         most - people.len(),
      );
      let answer = ask(path).await?;
      if answer.status != 200 {
         return None;
      }
      for user in Value::parse(&answer.body)?.items() {
         let Some(user_id) = user.get("id").and_then(|id| id.unsigned()) else {
            continue;
         };
         let name = ["global_name", "username"]
            .into_iter()
            .find_map(|key| user.get(key)?.text().filter(|name| !name.is_empty()));
         if let Some(name) = name
            && people.iter().all(|person| person.id != user_id)
         {
            people.push(Person { id: user_id, name });
         }
      }
      sleep(PACE_MS).await;
   }
   Some(people)
}

/// Asks for every missing name, the message drawn last first.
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
      let Some((channel, missing)) = missing else {
         continue;
      };
      let most = whole(Options::load().names, 1.0, 20.0);
      for reaction in missing {
         let found = people(channel, id, &reaction, most).await;
         STATE.with_borrow_mut(|state| {
            let kept = state.messages.get_mut(&id).and_then(|message| {
               message.reactions.iter_mut().find(|kept| kept.key == reaction.key)
            });
            // One that changed meanwhile is asked for again.
            if let Some(kept) = kept
               && (kept.total, kept.supers) == (reaction.total, reaction.supers)
            {
               kept.known = true;
               kept.people = found.unwrap_or_default();
            }
         });
      }
      redraw(Some(id));
   }
   STATE.with_borrow_mut(|state| state.fetching = false);
}

fn line(message: &Reacted, options: &Options) -> Option<String> {
   let most = whole(options.names, 1.0, 20.0);
   let parts = message
      .reactions
      .iter()
      .filter(|reaction| !reaction.people.is_empty())
      .map(|reaction| {
         let names = reaction
            .people
            .iter()
            .take(most)
            .map(|person| {
               if options.clickable {
                  format!("<@{}>", person.id)
               } else {
                  plain(&person.name)
               }
            })
            .collect::<Vec<_>>();
         let more = reaction.total.saturating_sub(names.len() as u64);
         let more = if more > 0 { format!(" +{more}") } else { String::new() };
         format!("{} {}{more}", reaction.label, names.join(", "))
      })
      .collect::<Vec<_>>();
   (!parts.is_empty()).then(|| format!("-# {}", parts.join("  •  ")))
}

struct WhoReacted;

#[sunbird_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [gateway, discord_read],
   description: "Names the people who reacted under each message",
   version: "1.0.0",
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
      let line = decorate(Hook::Line.into(), Decoration::MessageContentMarkup.name(), 0)?;
      STATE.with_borrow_mut(|state| {
         state._subscriptions = subscriptions;
         state.line = Some(line);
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
      if !STATE.with_borrow(|state| state.messages.contains_key(&id)) {
         read(id);
      }
      let text = STATE.with_borrow(|state| line(state.messages.get(&id)?, &Options::load()))?;
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }
}
