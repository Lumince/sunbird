use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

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
   json::Value,
   storage,
   ui::{
      VoiceStatus,
      add_voice_status,
   },
};
use sunbird_sdk::Event;

/// The calls as `user channel started` triples, so reloading the plugin during
/// a call goes on from the same start.
const CALLS: &str = "calls";

#[derive(Default)]
struct State {
   hooks:    Vec<Subscription>,
   status:   Option<VoiceStatus>,
   me:       Option<u64>,
   /// Each signed-in account's READY session. A voice state for another
   /// session is another device's call.
   sessions: HashMap<u64, String>,
   /// Active call `(channel, started)` per logged-in account.
   calls:    HashMap<u64, (u64, u64)>,
   /// Accounts whose call was kept from before the plugin loaded, which their
   /// READY means is from before Discord started.
   kept:     HashSet<u64>,
   /// Generation of the running tick loop, incremented when the shown call changes.
   tick:     u64,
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

fn active_user(state: &State) -> Option<u64> {
   current_user().or(state.me)
}

fn sync_display(state: &mut State) -> Option<(u64, u64)> {
   state.tick += 1;
   let started = active_user(state)
      .and_then(|me| state.calls.get(&me))
      .map(|&(_, started)| started);
   if let Some(since) = started {
      Some((state.tick, since))
   } else {
      if let Some(status) = &state.status {
         status.update(None);
      }
      None
   }
}

/// Keeps the calls for the next load, or forgets them once all ended.
fn keep(state: &State) {
   if state.calls.is_empty() {
      storage::delete(CALLS);
      return;
   }
   let calls = state
      .calls
      .iter()
      .map(|(user, (channel, started))| format!("{user} {channel} {started}"))
      .collect::<Vec<_>>()
      .join(" ");
   let _ = storage::set(CALLS, &format!("\"{calls}\""));
}

/// The calls [`keep`] wrote.
fn kept(text: &str) -> HashMap<u64, (u64, u64)> {
   let words = text
      .trim_matches('"')
      .split(' ')
      .map_while(|word| word.parse().ok())
      .collect::<Vec<u64>>();
   words
      .chunks_exact(3)
      .map(|call| (call[0], (call[1], call[2])))
      .collect()
}

/// Updates one voice state entry and returns `(tick, since)` if the shown
/// timer should start or restart.
fn update_voice(state: &mut State, entry: &Value) -> Option<(u64, u64)> {
   let user = entry.get("user_id").and_then(|id| id.unsigned())?;
   let front = active_user(state);
   if Some(user) != front && !state.sessions.contains_key(&user) {
      return None;
   }
   let channel = entry.get("channel_id").and_then(|id| id.unsigned());
   let session = entry.get("session_id").and_then(|id| id.text());
   // You have one voice state, so a call another device took ends this one.
   let known = state.sessions.get(&user);
   let channel = if session.is_some()
      && known.is_some_and(|known| session.as_deref() != Some(known.as_str()))
   {
      None
   } else {
      channel
   };
   state.kept.remove(&user);
   if channel == state.calls.get(&user).map(|&(ch, _)| ch) {
      return None;
   }
   match channel {
      Some(ch) => {
         state.calls.insert(user, (ch, now()));
      },
      None => {
         state.calls.remove(&user);
      },
   }
   keep(state);
   if Some(user) != front {
      return None;
   }
   sync_display(state)
}

async fn run_timer(tick: u64, since: u64) {
   while STATE.with_borrow(|state| {
      let live = state.tick == tick;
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
   description: "Shows elapsed time under the voice channel name (Desktop)",
   version: "0.4.2",
   min_sunbird: "2026.12.24.1300",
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
      let mut hooks = vec![
         subscribe(0, Event::Ready.name(), all)?,
         subscribe(0, Event::VoiceStateUpdate.name(), all)?,
      ];
      if let Ok(batch) = subscribe(0, Event::VoiceStateUpdateBatch.name(), all) {
         hooks.push(batch);
      }

      let next = STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.status = Some(status);
         state.me = current_user();
         state.calls = storage::get(CALLS).as_deref().map(kept).unwrap_or_default();
         state.kept = state.calls.keys().copied().collect();
         sync_display(state)
      });
      if next.is_some() {
         defer(0, 0);
      }
      Ok(())
   }

   async fn deferred(_tag: u32, _value: u64) {
      let next = STATE.with_borrow_mut(sync_display);
      if let Some((tick, since)) = next {
         run_timer(tick, since).await;
      }
   }

   async fn account_switched(user: u64) {
      let next = STATE.with_borrow_mut(|state| {
         state.me = Some(user);
         sync_display(state)
      });
      if let Some((tick, since)) = next {
         run_timer(tick, since).await;
      }
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if payload.event() == Event::Ready.name() {
         let me = json
            .get("user")
            .and_then(|user| user.get("id"))
            .and_then(|id| id.unsigned());
         let session = json.get("session_id").and_then(|id| id.text());
         let next = STATE.with_borrow_mut(|state| {
            if let Some(me) = me {
               if state.me.is_none() {
                  state.me = Some(me);
               }
               if let Some(session) = session {
                  state.sessions.insert(me, session);
               }
               if state.kept.remove(&me) && state.calls.remove(&me).is_some() {
                  keep(state);
                  return sync_display(state);
               }
            }
            None
         });
         if let Some((tick, since)) = next {
            run_timer(tick, since).await;
         }
         return;
      }

      let next = STATE.with_borrow_mut(|state| {
         if let Some(states) = json.get("voice_states") {
            let mut next = None;
            for entry in states.items() {
               if let Some(found) = update_voice(state, &entry) {
                  next = Some(found);
               }
            }
            next
         } else {
            update_voice(state, &json)
         }
      });
      if let Some((tick, since)) = next {
         run_timer(tick, since).await;
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_back_the_kept_calls() {
      let calls = kept("\"1 500 1700000000000 2 600 1700000000001\"");
      assert_eq!(calls.len(), 2);
      assert_eq!(calls[&1], (500, 1_700_000_000_000));
      assert!(kept("\"500\"").is_empty());
   }
}
