//! The `deny-encoders` tweak: video encoder backends Discord's media engine
//! skips, through the deny list it reads when it starts
//! ([`phoenix_runtime::encoders`]).
//!
//! The engine reads `LIBDISCORD_VIDEO_DENY_ENCODERS` once, as it starts for
//! the first call or stream, so a hold taken at plugin start reaches it, and
//! one taken or changed later reaches the next start of Discord. Only Windows
//! takes the hold, where the environment may change while other threads read
//! it.

use std::sync::{
   Mutex,
   PoisonError,
};

use phoenix_runtime::encoders::{
   self,
   Encoders,
};

const VAR: &str = "LIBDISCORD_VIDEO_DENY_ENCODERS";

/// The variable as Discord started with it, read before the first change,
/// and what was last set.
static STATE: Mutex<Option<(Option<String>, Encoders)>> = Mutex::new(None);

/// Sets the deny list to what Discord started with plus `held`, or back to
/// what it started with when nothing is held.
pub fn deny(held: Encoders) {
   let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
   if state.is_none() && held.is_empty() {
      return;
   }
   let (original, last) =
      state.get_or_insert_with(|| (std::env::var(VAR).ok(), Encoders::default()));
   if *last == held {
      return;
   }
   *last = held;
   match encoders::joined(original.as_deref(), held) {
      Some(list) => {
         log::info!("video encoders: the media engine skips {list} from its next start");
         // SAFETY: Windows serializes environment changes and reads, so
         // Discord's threads reading it see the old or the new list.
         unsafe { std::env::set_var(VAR, list) };
      },
      None => {
         log::info!("video encoders: the media engine may use every encoder from its next start");
         // SAFETY: as above.
         unsafe { std::env::remove_var(VAR) };
      },
   }
}
