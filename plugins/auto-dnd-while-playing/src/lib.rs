//! Changes your status while Discord shows you playing a game, and changes it
//! back after, a port of AutoDNDWhilePlaying for Vencord.
//!
//! The games and the status come from the presence updates the client sends,
//! so this sees what Discord does, less what hides a game from it.

use std::cell::RefCell;

use exports::sunbird::plugin::gateway_send_handler::Verdict;
use sunbird::plugin::{
   discord_write::set_account_text,
   gateway_send::{
      SendHook,
      intercept,
   },
   host::{
      defer,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
};
use sunbird_sdk::SendOp;

/// The account's setting that holds the status.
const STATUS: &str = "status.status";
/// Where the status to go back to is kept, for a Discord that closes during a
/// game.
const BEFORE: &str = "before";
/// Discord's activity type for a game.
const PLAYING: i64 = 0;
/// What `deferred` is asked for: a game started or closed, or Discord started
/// with a status still to go back to.
const CHANGED: u32 = 0;
const LEFT_OVER: u32 = 1;
/// How long a game gets to be found after Discord starts.
const FIND_GAMES_MS: u32 = 60_000;

/// The status a game sets.
#[derive(Clone, Copy, Default, PartialEq, Eq, sunbird_sdk::Choice)]
enum While {
   #[default]
   #[choice(value = "dnd", label = "Do Not Disturb")]
   Dnd,
   #[choice(value = "idle", label = "Idle")]
   Idle,
   #[choice(value = "invisible", label = "Invisible")]
   Invisible,
   #[choice(value = "online", label = "Online")]
   Online,
}

impl While {
   const fn name(self) -> &'static str {
      match self {
         Self::Dnd => "dnd",
         Self::Idle => "idle",
         Self::Invisible => "invisible",
         Self::Online => "online",
      }
   }
}

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "status",
      title = "Status while playing",
      description = "Your status goes back to what it was when the game closes",
      default = While::Dnd
   )]
   status:         While,
   #[setting(
      key = "keep-invisible",
      title = "Stay invisible",
      description = "Leaves your status alone when you are invisible as a game starts",
      default = true
   )]
   keep_invisible: bool,
   #[setting(
      key = "ignored",
      title = "Blacklist",
      description = "Games that don't change your status. One per line, by the name others see. \
                     Add your Custom RPC here if you use one. Case doesn't matter",
      default = "",
      multiline
   )]
   ignored:        String,
}

#[derive(Default)]
struct State {
   hook:    Option<SendHook>,
   /// Whether the last presence update had a game in it, once one was sent.
   playing: Option<bool>,
   /// The status in it, unless Discord went idle by itself.
   status:  Option<String>,
   /// A change is being made, so another waits for it.
   busy:    bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

/// Whether presence update `d` shows a game that counts, and the status in it
/// when it is the user's own.
fn read(d: &str, ignored: &str) -> Option<(bool, Option<String>)> {
   let ignored = ignored
      .lines()
      .map(|line| line.trim().to_lowercase())
      .filter(|line| !line.is_empty())
      .collect::<Vec<_>>();
   let presence = Value::parse(d)?;
   let activities = presence.get("activities")?.items();
   let playing = activities.iter().any(|activity| {
      let kind = activity.get("type").and_then(|kind| kind.integer());
      let name = activity
         .get("name")
         .and_then(|name| name.text())
         .unwrap_or_default();
      kind == Some(PLAYING) && !ignored.contains(&name.trim().to_lowercase())
   });
   // Discord says since when an account it found idle is.
   let found_idle = presence
      .get("since")
      .and_then(|since| since.integer())
      .is_some_and(|since| since != 0);
   let status = presence.get("status").and_then(|status| status.text());
   Some((playing, status.filter(|_| !found_idle)))
}

fn saved() -> Option<String> {
   storage::get(BEFORE).and_then(|json| Value::parse(&json)?.text())
}

/// The status to set and the one to remember for later, if any, from whether
/// a game runs, the status now, the one saved when the game started and what
/// the settings say.
fn next<'a>(
   playing: bool,
   now: &str,
   before: Option<&'a str>,
   options: &Options,
) -> (Option<&'a str>, bool) {
   let wanted = options.status.name();
   match (playing, before) {
      (true, None) if now == wanted || (now == "invisible" && options.keep_invisible) => {
         (None, false)
      },
      (true, None) => (Some(wanted), true),
      // Whoever changed it during the game keeps what they picked.
      (false, Some(before)) if now == wanted => (Some(before), false),
      _ => (None, false),
   }
}

/// Brings the status in line with whether a game runs.
async fn sync(playing: bool, now: &str) -> Result<(), String> {
   let before = saved();
   if playing == before.is_some() {
      return Ok(());
   }
   let (change, remember) = next(playing, now, before.as_deref(), &Options::load());
   if let Some(status) = change {
      if remember {
         // Kept first, so a status that did change can always go back.
         storage::set(BEFORE, &format!("\"{now}\"")).map_err(|_| "it can't be saved for later")?;
      }
      if let Err(err) = set_account_text(STATUS.to_owned(), status.to_owned()).await {
         if remember {
            storage::delete(BEFORE);
         }
         return Err(err);
      }
   }
   if !playing {
      storage::delete(BEFORE);
   }
   Ok(())
}

struct AutoDndWhilePlaying;

#[sunbird_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [discord_write, gateway_send],
   description: "Sets you to Do Not Disturb while you play a game, and puts your status back after",
   version: "1.0.0",
   author: "Lumince",
)]
impl Plugin for AutoDndWhilePlaying {
   async fn init() -> Result<(), String> {
      let hook = intercept(0, SendOp::PresenceUpdate.op())
         .map_err(|err| format!("presence updates can't be read: {err:?}"))?;
      STATE.with_borrow_mut(|state| state.hook = Some(hook));
      if saved().is_some() {
         defer(LEFT_OVER, 0);
      }
      Ok(())
   }

   fn gateway_send(_tag: u32, _op: u32, d: String) -> Verdict {
      if let Some((playing, status)) = read(&d, &Options::load().ignored) {
         let changed = STATE.with_borrow_mut(|state| {
            state.status = status.or_else(|| state.status.take());
            state.playing.replace(playing) != Some(playing)
         });
         if changed {
            defer(CHANGED, 0);
         }
      }
      Verdict::Keep
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == LEFT_OVER {
         sleep(FIND_GAMES_MS).await;
         // Discord sends no update while nothing changes.
         if STATE.with_borrow(|state| state.playing.is_some()) {
            return;
         }
      }
      if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.busy, true)) {
         return;
      }
      loop {
         let (playing, now) = STATE.with_borrow(|state| {
            let now = state.status.clone();
            (state.playing == Some(true), now)
         });
         // Without an update yet, the status is the one set before Discord closed.
         let now = now.unwrap_or_else(|| Options::load().status.name().to_owned());
         if let Err(err) = sync(playing, &now).await {
            write(Level::Warn, &format!("status: {err}"));
         }
         // A game can start or close meanwhile.
         let settled = STATE.with_borrow_mut(|state| {
            let settled = (state.playing == Some(true)) == playing;
            state.busy = !settled;
            settled
         });
         if settled {
            return;
         }
      }
   }
}
