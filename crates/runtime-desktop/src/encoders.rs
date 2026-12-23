//! The `deny-encoders` tweak: video encoder backends Discord's media engine
//! skips, through the deny list it reads when it starts
//! ([`phoenix_runtime::encoders`]).
//!
//! The engine reads `LIBDISCORD_VIDEO_DENY_ENCODERS` once, as it starts. That
//! was for the first call or stream, and since 2.0.101991 it is with Discord,
//! before plugins load. So the list last held is kept in a file, which
//! [`prepare`] sets before Discord starts while the plugin is still on, and a
//! change reaches the next start of Discord. Only Windows takes the hold,
//! where the environment may change while other threads read it.

use std::{
   io::ErrorKind,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_runtime::encoders::{
   self,
   Encoders,
};

const VAR: &str = "LIBDISCORD_VIDEO_DENY_ENCODERS";
#[cfg(windows)]
const PLUGIN: &str = "stream-encoder-filter";
/// The list last held, for the next start.
const FILE: &str = "denied-encoders";

static SAVED: OnceLock<PathBuf> = OnceLock::new();

/// The variable as Discord started with it, read before the first change,
/// and what was last set.
static STATE: Mutex<Option<(Option<String>, Encoders)>> = Mutex::new(None);

/// Sets the list the last run held before Discord's engine reads it, unless
/// its plugin was turned off since or this start has plugins off.
#[cfg(windows)]
pub fn prepare(home: &Path) {
   let path = SAVED.get_or_init(|| home.join(FILE));
   if crate::safe_mode::pending(home) || !phoenix_runtime::wasm::opted_in(home, PLUGIN) {
      return;
   }
   match std::fs::read_to_string(path) {
      Ok(list) => {
         match list.trim().parse() {
            Ok(held) => {
               set(held);
            },
            Err(()) => log::warn!("video encoders: {FILE} names an unknown encoder, ignoring it"),
         }
      },
      Err(err) if err.kind() == ErrorKind::NotFound => {},
      Err(err) => log::warn!("video encoders: {FILE}: {err}"),
   }
}

/// Denies what plugins hold, now and on the next start.
pub fn deny(held: Encoders) {
   if set(held) {
      save(held);
   }
}

fn save(held: Encoders) {
   let Some(path) = SAVED.get() else { return };
   let saved = if held.is_empty() {
      std::fs::remove_file(path)
   } else {
      std::fs::write(path, held.to_string())
   };
   if let Err(err) = saved
      && err.kind() != ErrorKind::NotFound
   {
      log::warn!("video encoders: {FILE}: {err}");
   }
}

/// Sets the deny list to what Discord started with plus `held`, or back to
/// what it started with when nothing is held. Returns whether that changed it.
fn set(held: Encoders) -> bool {
   let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
   if state.is_none() && held.is_empty() {
      return false;
   }
   let (original, last) =
      state.get_or_insert_with(|| (std::env::var(VAR).ok(), Encoders::default()));
   if *last == held {
      return false;
   }
   *last = held;
   match encoders::joined(original.as_deref(), held) {
      Some(list) => {
         log::info!("video encoders: the media engine skips {list} when it next starts");
         // SAFETY: Windows serializes environment changes and reads, so
         // Discord's threads reading it see the old or the new list.
         unsafe { std::env::set_var(VAR, list) };
      },
      None => {
         log::info!("video encoders: the media engine may use every encoder when it next starts");
         // SAFETY: as above.
         unsafe { std::env::remove_var(VAR) };
      },
   }
   true
}
