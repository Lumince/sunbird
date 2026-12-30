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
      current_user,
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
/// Where the status to go back to is kept, with the one the game set and the
/// account it is for, for a Discord that closes during a game.
const BEFORE: &str = "before";
/// Discord's activity type for a game.
const PLAYING: i64 = 0;
/// What `deferred` is asked for: a game started or closed, or Discord started
/// with a status still to go back to.
const CHANGED: u32 = 0;
const LEFT_OVER: u32 = 1;
/// How long a game gets to be found after Discord starts.
const FIND_GAMES_MS: u32 = 60_000;
/// How often a change Discord refused is tried again, and how long after.
const RETRIES: u32 = 3;
const RETRY_MS: u32 = 5_000;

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
   /// The last change couldn't be made, so the next update tries it again.
   pending: bool,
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

/// What a game that started leaves for when it closes.
struct Saved {
   before:  String,
   /// The status the game set.
   set:     String,
   account: Option<u64>,
}

impl Saved {
   fn load() -> Option<Self> {
      let saved = Value::parse(&storage::get(BEFORE)?)?;
      let text = |key| saved.get(key).and_then(|value| value.text());
      Some(Self {
         before:  text("before")?,
         set:     text("set")?,
         account: saved
            .get("account")
            .and_then(|id| id.unsigned())
            .filter(|&id| id != 0),
      })
   }

   fn store(&self) -> Result<(), String> {
      let Self {
         before,
         set,
         account,
      } = self;
      let account = account.unwrap_or_default();
      storage::set(
         BEFORE,
         &format!(r#"{{"before":"{before}","set":"{set}","account":"{account}"}}"#),
      )
      .map_err(|_| "it can't be saved for later".to_owned())
   }

   /// Whether the account in front is the one the game changed.
   fn is_ours(&self) -> bool {
      self.account.is_none_or(|id| current_user() == Some(id))
   }
}

/// How bringing the status in line went.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Synced {
   Done,
   /// The status isn't known yet, or another account is in front.
   Later,
}

/// Sets the account's status, which is the latest until an update says another.
async fn set(status: String) -> Result<(), String> {
   set_account_text(STATUS.to_owned(), status.clone()).await?;
   STATE.with_borrow_mut(|state| state.status = Some(status));
   Ok(())
}

/// Sets the game's status and keeps the one before it.
async fn start(now: Option<String>, options: &Options) -> Result<Synced, String> {
   let Some(before) = now else {
      return Ok(Synced::Later);
   };
   let wanted = options.status.name();
   if before == wanted || (before == "invisible" && options.keep_invisible) {
      return Ok(Synced::Done);
   }
   // Kept first, so a status that did change can always go back.
   Saved {
      before,
      set: wanted.to_owned(),
      account: current_user(),
   }
   .store()?;
   if let Err(err) = set(wanted.to_owned()).await {
      storage::delete(BEFORE);
      return Err(err);
   }
   Ok(Synced::Done)
}

/// Goes back to the status before the game. Without `now`, the status is the
/// one the game set.
async fn go_back(saved: Saved, now: Option<String>) -> Result<Synced, String> {
   if !saved.is_ours() {
      return Ok(Synced::Later);
   }
   // Whoever changed it during the game keeps what they picked.
   if now.is_none_or(|now| now == saved.set) {
      set(saved.before).await?;
   }
   storage::delete(BEFORE);
   Ok(Synced::Done)
}

/// Brings the status in line with whether a game runs.
async fn sync(playing: bool, now: Option<String>) -> Result<Synced, String> {
   match (playing, Saved::load()) {
      (true, None) => start(now, &Options::load()).await,
      (false, Some(saved)) => go_back(saved, now).await,
      _ => Ok(Synced::Done),
   }
}

/// What the last update said: whether a game runs, and the status.
fn latest() -> (bool, Option<String>) {
   STATE.with_borrow(|state| (state.playing == Some(true), state.status.clone()))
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
      if Saved::load().is_some() {
         defer(LEFT_OVER, 0);
      }
      Ok(())
   }

   async fn account_switched(_user: u64) {
      let pending = STATE.with_borrow_mut(|state| {
         // The status was another account's.
         state.status = None;
         state.pending
      });
      if pending {
         defer(CHANGED, 0);
      }
   }

   async fn stopping() {
      let hook = STATE.with_borrow_mut(|state| state.hook.take());
      drop(hook);
      while STATE.with_borrow(|state| state.busy) {
         sleep(10).await;
      }
      if let Some(saved) = Saved::load() {
         let (_, now) = latest();
         if let Err(err) = go_back(saved, now).await {
            write(Level::Warn, &format!("status: {err}"));
         }
      }
   }

   fn gateway_send(_tag: u32, _op: u32, d: String) -> Verdict {
      if let Some((playing, status)) = read(&d, &Options::load().ignored) {
         let changed = STATE.with_borrow_mut(|state| {
            state.status = status.or_else(|| state.status.take());
            state.playing.replace(playing) != Some(playing) || state.pending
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
      let mut tries = 0;
      loop {
         let (playing, now) = latest();
         let synced = sync(playing, now).await;
         if let Err(err) = &synced {
            write(Level::Warn, &format!("status: {err}"));
            tries += 1;
            // The hook goes when the plugin stops.
            if tries <= RETRIES && STATE.with_borrow(|state| state.hook.is_some()) {
               sleep(RETRY_MS).await;
               continue;
            }
         }
         // A game can start or close meanwhile.
         let settled = STATE.with_borrow_mut(|state| {
            let settled = (state.playing == Some(true)) == playing;
            state.busy = !settled;
            state.pending = synced != Ok(Synced::Done);
            settled
         });
         if settled {
            return;
         }
      }
   }
}
