use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      HashMap,
      HashSet,
   },
};

use exports::sunbird::plugin::ui_handler::Event as UiEvent;
use sunbird::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      Gesture,
      Mounted,
      Shortcut,
      add_shortcut,
      start_gesture,
   },
};
use sunbird_sdk::Event;

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Tag)]
enum Hook {
   ReplyOlder,
   ReplyNewer,
   EditOlder,
   EditNewer,
   Created,
   Deleted,
}

/// Messages of a chat to pick from, the newest ones.
const KEPT: usize = 50;
/// Chats whose new messages are kept.
const CHATS: usize = 64;
/// A pick older than this starts over from the newest message, since Discord
/// doesn't tell when a reply is canceled.
const IDLE_MS: u64 = 60_000;
const EPHEMERAL: u64 = 1 << 6;
/// Message types with a Reply button: a message, a reply, and what a slash or
/// a context menu command answered.
const REPLYABLE: [u64; 4] = [0, 19, 20, 23];

#[derive(Clone, Copy)]
struct Picked {
   channel: u64,
   message: u64,
   gesture: Gesture,
   at:      u64,
}

#[derive(Default)]
struct State {
   /// The author of each message that came in, by its id, for each chat. The
   /// cache can take a moment to have them.
   arrived:   HashMap<u64, BTreeMap<u64, u64>>,
   deleted:   HashSet<u64>,
   picked:    Option<Picked>,
   hooks:     Vec<Subscription>,
   shortcuts: Vec<Mounted>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::default());
}

fn field(value: &Value, key: &str) -> Option<u64> {
   let value = value.get(key)?;
   match value.kind() {
      Kind::Text => value.text()?.parse().ok(),
      _ => value.unsigned(),
   }
}

/// The id and author of `message`, when Discord lets it be replied to.
fn replyable(message: &Value) -> Option<(u64, u64)> {
   let kind = field(message, "type").unwrap_or(0);
   let hidden = field(message, "flags").unwrap_or(0) & EPHEMERAL != 0;
   if hidden || !REPLYABLE.contains(&kind) {
      return None;
   }
   Some((field(message, "id")?, field(&message.get("author")?, "id")?))
}

async fn cached(channel: u64) -> BTreeMap<u64, u64> {
   let rows = sql(
      format!(
         "SELECT CAST(v AS TEXT) FROM messages WHERE k >= ? AND k < ? ORDER BY k DESC LIMIT {KEPT}"
      ),
      vec![format!("{channel:020}:"), format!("{channel:020};")],
   )
   .await;
   match rows {
      Ok(rows) => {
         rows
            .rows
            .into_iter()
            .filter_map(|row| {
               match row.into_iter().next()? {
                  Cell::Text(text) => replyable(&Value::parse(&text)?),
                  _ => None,
               }
            })
            .collect()
      },
      Err(err) => {
         write(Level::Warn, &format!("reading the chat's messages: {err}"));
         BTreeMap::new()
      },
   }
}

/// The message before or after `from` in `ids`, which ascend, or the newest one
/// without `from`. There is none newer than the newest.
fn next(ids: &[u64], from: Option<u64>, older: bool) -> Option<u64> {
   match (from, older) {
      (None, true) => ids.last().copied(),
      (None, false) => None,
      (Some(from), true) => ids.iter().rev().copied().find(|&id| id < from),
      (Some(from), false) => ids.iter().copied().find(|&id| id > from),
   }
}

async fn pick(channel: u64, gesture: Gesture, older: bool) {
   let mut messages = cached(channel).await;
   let me = current_user();
   let at = now();
   let (ids, from) = STATE.with_borrow(|state| {
      if let Some(arrived) = state.arrived.get(&channel) {
         messages.extend(arrived);
      }
      let ids = messages
         .iter()
         .filter(|&(id, &author)| {
            !state.deleted.contains(id) && (gesture == Gesture::Reply || Some(author) == me)
         })
         .map(|(&id, _)| id)
         .collect::<Vec<u64>>();
      let from = state.picked.filter(|picked| {
         picked.channel == channel
            && picked.gesture == gesture
            && at.saturating_sub(picked.at) < IDLE_MS
      });
      (ids, from.map(|picked| picked.message))
   });
   let mut from = from;
   while let Some(message) = next(&ids, from, older) {
      // One that Discord hasn't drawn can't be answered, so the next one is.
      if start_gesture(message, gesture).is_ok() {
         STATE.with_borrow_mut(|state| {
            state.picked = Some(Picked {
               channel,
               message,
               gesture,
               at,
            });
         });
         return;
      }
      from = Some(message);
   }
}

struct QuickReply;

#[sunbird_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   description: "Replies with Ctrl+Up and Ctrl+Down, and edits your messages with Shift held too",
   version: "1.0.0",
   author: "Lumince",
   tags: Hook,
   enabled: false,
)]
impl Plugin for QuickReply {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         subscribe(Hook::Created.into(), Event::MessageCreate.name(), all)?,
         subscribe(Hook::Deleted.into(), Event::MessageDelete.name(), all)?,
      ];
      let mut shortcuts = Vec::new();
      for (hook, key, shift) in [
         (Hook::ReplyOlder, "up", false),
         (Hook::ReplyNewer, "down", false),
         (Hook::EditOlder, "up", true),
         (Hook::EditNewer, "down", true),
      ] {
         let shortcut = Shortcut {
            key: key.to_owned(),
            ctrl: true,
            shift,
            alt: false,
         };
         match add_shortcut(hook.into(), &shortcut) {
            Ok(held) => shortcuts.push(held),
            Err(err) => write(Level::Warn, &format!("no {key} shortcut: {}", err.name())),
         }
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.shortcuts = shortcuts;
      });
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::Deleted {
         if let Some(message) = payload.id() {
            STATE.with_borrow_mut(|state| {
               if state.deleted.len() >= CHATS * KEPT {
                  state.deleted.clear();
               }
               state.deleted.insert(message);
            });
         }
         return;
      }
      let Some(channel) = payload.channel() else {
         return;
      };
      let sent = payload.author().is_some() && payload.author() == current_user();
      let message = replyable(&payload.json());
      STATE.with_borrow_mut(|state| {
         // Sending ends the reply or edit that was picked.
         if sent && state.picked.is_some_and(|picked| picked.channel == channel) {
            state.picked = None;
         }
         let Some((id, author)) = message else {
            return;
         };
         if state.arrived.len() >= CHATS && !state.arrived.contains_key(&channel) {
            state.arrived.clear();
         }
         let arrived = state.arrived.entry(channel).or_default();
         arrived.insert(id, author);
         if arrived.len() > KEPT {
            arrived.pop_first();
         }
      });
   }

   async fn ui_event(tag: Hook, event: UiEvent, place: Place) {
      let Some(channel) = place.channel else {
         return;
      };
      if !matches!(event, UiEvent::Press) {
         return;
      }
      let (gesture, older) = match tag {
         Hook::ReplyOlder => (Gesture::Reply, true),
         Hook::ReplyNewer => (Gesture::Reply, false),
         Hook::EditOlder => (Gesture::Edit, true),
         Hook::EditNewer => (Gesture::Edit, false),
         Hook::Created | Hook::Deleted => return,
      };
      pick(channel, gesture, older).await;
   }
}
