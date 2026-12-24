use std::cell::RefCell;

use sunbird::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   storage,
   ui::{
      VoiceStatus,
      add_voice_status,
   },
};
use sunbird_sdk::Event;

/// The call the timer is on as `channel started`, so reloading the plugin
/// during a call goes on from the same start.
const CALL: &str = "call";

#[derive(Default)]
struct State {
   hooks:   Vec<Subscription>,
   status:  Option<VoiceStatus>,
   me:      Option<u64>,
   /// READY's voice session. A voice state for another session is another
   /// device's call.
   session: Option<String>,
   channel: Option<u64>,
   /// When the current call started, 0 outside one. A tick loop stops once it
   /// no longer matches.
   started: u64,
   /// Whether the call is one kept from before the plugin loaded, which a READY
   /// means is from before Discord started.
   kept:    bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

/// `MM:SS`, or `H:MM:SS` past an hour.
fn format(ms: u64) -> String {
   let seconds = ms / 1000;
   let minutes = seconds / 60;
   if minutes >= 60 {
      format!("{}:{:02}:{:02}", minutes / 60, minutes % 60, seconds % 60)
   } else {
      format!("{minutes:02}:{:02}", seconds % 60)
   }
}

/// Moves to `channel`, and returns when the call started if a new one did.
fn follow(state: &mut State, channel: Option<u64>, session: Option<String>) -> Option<u64> {
   // You have one voice state, so a call another device took ends this one.
   // A plugin loaded after READY doesn't know the session.
   let channel = if state.session.is_some() && session.is_some() && session != state.session {
      None
   } else {
      channel
   };
   state.kept = false;
   if channel == state.channel {
      return None;
   }
   state.channel = channel;
   state.started = if channel.is_some() { now() } else { 0 };
   keep(state);
   if state.started == 0 {
      if let Some(status) = &state.status {
         status.update(None);
      }
      return None;
   }
   Some(state.started)
}

/// Keeps the call for the next load, or forgets it once it ended.
fn keep(state: &State) {
   match state.channel {
      Some(channel) => {
         let _ = storage::set(CALL, &format!("\"{channel} {}\"", state.started));
      },
      None => storage::delete(CALL),
   }
}

/// The channel and start [`keep`] wrote.
fn kept(text: &str) -> Option<(u64, u64)> {
   let (channel, started) = text.trim_matches('"').split_once(' ')?;
   Some((channel.parse().ok()?, started.parse().ok()?))
}

/// Draws the time since `since` every second until the call it is of ends.
async fn count(since: u64) {
   while STATE.with_borrow(|state| {
      let live = state.started == since;
      if live && let Some(status) = &state.status {
         status.update(Some(&format(now().saturating_sub(since))));
      }
      live
   }) {
      let wait = 1000 - now().saturating_sub(since) % 1000;
      sleep(u32::try_from(wait).unwrap_or(1000)).await;
   }
}

struct CallTimer;

#[sunbird_sdk::plugin(
   platform: "desktop",
   grants: [gateway],
   description: "Shows elapsed time under the voice channel name (Desktop, after a restart)",
   version: "0.4.1",
   min_sunbird: "2026.12.19.1221",
   author: "pieter0101",
)]
impl Plugin for CallTimer {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let status = add_voice_status()?;
      let hooks = vec![
         subscribe(0, Event::Ready.name(), all)?,
         subscribe(0, Event::VoiceStateUpdate.name(), all)?,
      ];

      let since = STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.status = Some(status);
         state.me = current_user();
         let (channel, started) = storage::get(CALL).as_deref().and_then(kept)?;
         state.channel = Some(channel);
         state.started = started;
         state.kept = true;
         Some(started)
      });
      if let Some(since) = since {
         defer(0, since);
      }
      Ok(())
   }

   async fn deferred(_tag: u32, since: u64) {
      count(since).await;
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if payload.event() == Event::Ready.name() {
         let me = json
            .get("user")
            .and_then(|user| user.get("id"))
            .and_then(|id| id.unsigned());
         let session = json.get("session_id").and_then(|id| id.text());
         STATE.with_borrow_mut(|state| {
            state.me = me.or(state.me);
            state.session = session;
            if std::mem::take(&mut state.kept) {
               state.channel = None;
               state.started = 0;
               keep(state);
               if let Some(status) = &state.status {
                  status.update(None);
               }
            }
         });
         return;
      }

      let user = json.get("user_id").and_then(|id| id.unsigned());
      let channel = json.get("channel_id").and_then(|id| id.unsigned());
      let session = json.get("session_id").and_then(|id| id.text());
      let Some(since) = STATE.with_borrow_mut(|state| {
         if user.is_none() || user != state.me {
            return None;
         }
         follow(state, channel, session)
      }) else {
         return;
      };

      count(since).await;
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_back_the_kept_call() {
      assert_eq!(kept("\"500 1700000000000\""), Some((500, 1_700_000_000_000)));
      assert_eq!(kept("\"500\""), None);
   }
}
