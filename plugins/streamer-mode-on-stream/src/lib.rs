//! Keeps Discord's Streamer Mode on while you stream in Discord, a port of
//! StreamerModeOnStream for Vencord.

use std::cell::RefCell;

use sunbird::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      take,
   },
};
use sunbird_sdk::{
   Event,
   Tweak,
};

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

#[derive(Default)]
struct State {
   hooks:  Vec<Subscription>,
   /// The stream it is on for, by its key.
   stream: Option<(String, Held)>,
}

/// Whether the stream `key` names is `user`'s own, like
/// `guild:<server>:<channel>:<user>` or `call:<channel>:<user>`.
fn owned(key: &str, user: u64) -> bool {
   key.rsplit(':').next().and_then(|id| id.parse().ok()) == Some(user)
}

fn started(key: String) {
   match take(Tweak::StreamerMode.name()) {
      Ok(held) => STATE.with_borrow_mut(|state| state.stream = Some((key, held))),
      Err(err) => write(Level::Warn, &format!("Streamer Mode: {}", err.name())),
   }
}

struct StreamerModeOnStream;

#[sunbird_sdk::plugin(
   platform: ["windows-x86_64", "linux-x86_64"],
   grants: [gateway],
   description: "Turns on Streamer Mode while you stream in Discord, and turns it off again after",
   version: "1.0.0",
   author: "Lumince",
)]
impl Plugin for StreamerModeOnStream {
   async fn init() -> Result<(), String> {
      let mut hooks = Vec::new();
      for event in [
         Event::StreamCreate,
         Event::StreamDelete,
         // A new session has no stream left from the one before.
         Event::Ready,
      ] {
         hooks.push(subscribe(0, event.name(), Filter {
            channel: None,
            guild:   None,
            author:  None,
         })?);
      }
      STATE.with_borrow_mut(|state| state.hooks = hooks);
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let event = payload.event();
      if event == Event::Ready.name() {
         STATE.with_borrow_mut(|state| state.stream = None);
         return;
      }
      let Some(key) = payload.json().get("stream_key").and_then(|key| key.text()) else {
         return;
      };
      if event == Event::StreamCreate.name() {
         let user = payload.source_account().or_else(current_user);
         if user.is_some_and(|user| owned(&key, user)) {
            started(key);
         }
      } else {
         STATE.with_borrow_mut(|state| {
            if state.stream.as_ref().is_some_and(|(ours, _)| *ours == key) {
               state.stream = None;
            }
         });
      }
   }
}
