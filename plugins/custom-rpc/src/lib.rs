use std::cell::{
   Cell,
   RefCell,
};

use sunbird::plugin::{
   discord_write::set_activity,
   host::{
      defer,
      local_offset,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   ui::toast,
};

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Choice)]
enum Kind {
   #[choice(value = "0", label = "Playing")]
   Playing,
   #[choice(value = "2", label = "Listening")]
   Listening,
   #[choice(value = "3", label = "Watching")]
   Watching,
   #[choice(value = "5", label = "Competing")]
   Competing,
}

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Choice)]
enum Timer {
   #[choice(value = "none", label = "None")]
   None,
   #[choice(value = "now", label = "Since Discord opened")]
   Opened,
   #[choice(value = "time", label = "Same as your current time")]
   TimeOfDay,
   #[choice(value = "custom", label = "Custom")]
   Custom,
}

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "appID",
      title = "Application ID",
      description = "Needed. Make a free application at discord.com/developers/applications, then \
                     paste its Application ID, a number of about 19 digits",
      default = ""
   )]
   app:             String,
   #[setting(
      key = "appName",
      title = "Name",
      description = "What you are playing. The application's own name when empty",
      default = ""
   )]
   name:            String,
   #[setting(
      key = "type",
      title = "Type",
      description = "The word before the name",
      default = Kind::Playing
   )]
   kind:            Kind,
   #[setting(
      key = "details",
      title = "Details",
      description = "The first line",
      default = ""
   )]
   details:         String,
   #[setting(
      key = "state",
      title = "State",
      description = "The second line",
      default = ""
   )]
   state:           String,
   #[setting(
      key = "timestampMode",
      title = "Timer",
      description = "What the timer counts from",
      default = Timer::None
   )]
   timer:           Timer,
   #[setting(
      key = "startTime",
      title = "Custom timer start",
      description = "Unix time in seconds or milliseconds, for the Custom timer",
      default = ""
   )]
   start:           String,
   #[setting(
      key = "endTime",
      title = "Custom timer end",
      description = "Unix time in seconds or milliseconds, for the Custom timer",
      default = ""
   )]
   end:             String,
   #[setting(
      key = "imageBig",
      title = "Large image",
      description = "The name of an image uploaded to the application, or an https link to one",
      default = ""
   )]
   large_image:     String,
   #[setting(
      key = "imageBigTooltip",
      title = "Large image tooltip",
      description = "Shown when the large image is hovered",
      default = ""
   )]
   large_text:      String,
   #[setting(
      key = "imageSmall",
      title = "Small image",
      description = "The name of an image uploaded to the application, or an https link to one",
      default = ""
   )]
   small_image:     String,
   #[setting(
      key = "imageSmallTooltip",
      title = "Small image tooltip",
      description = "Shown when the small image is hovered",
      default = ""
   )]
   small_text:      String,
   #[setting(
      key = "buttonOneText",
      title = "First button",
      description = "Its text, up to 31 characters",
      default = ""
   )]
   button_one:      String,
   #[setting(
      key = "buttonOneURL",
      title = "First button link",
      description = "Where it leads, starting with https://",
      default = ""
   )]
   button_one_link: String,
   #[setting(
      key = "buttonTwoText",
      title = "Second button",
      description = "Its text, up to 31 characters",
      default = ""
   )]
   button_two:      String,
   #[setting(
      key = "buttonTwoURL",
      title = "Second button link",
      description = "Where it leads, starting with https://",
      default = ""
   )]
   button_two_link: String,
}

#[derive(sunbird_sdk::ToJson)]
struct Activity {
   #[json(skip_if_none)]
   name:       Option<String>,
   #[json(rename = "type")]
   kind:       u32,
   #[json(skip_if_none)]
   details:    Option<String>,
   #[json(skip_if_none)]
   state:      Option<String>,
   #[json(skip_if_none)]
   timestamps: Option<Timestamps>,
   #[json(skip_if_none)]
   assets:     Option<Assets>,
   #[json(skip_if_none)]
   buttons:    Option<Vec<Button>>,
   /// Whether joining needs the game, always false here.
   instance:   bool,
}

#[derive(sunbird_sdk::ToJson)]
struct Timestamps {
   #[json(skip_if_none)]
   start: Option<u64>,
   #[json(skip_if_none)]
   end:   Option<u64>,
}

#[derive(sunbird_sdk::ToJson)]
struct Assets {
   #[json(skip_if_none)]
   large_image: Option<String>,
   #[json(skip_if_none)]
   large_text:  Option<String>,
   #[json(skip_if_none)]
   small_image: Option<String>,
   #[json(skip_if_none)]
   small_text:  Option<String>,
}

#[derive(sunbird_sdk::ToJson)]
struct Button {
   label: String,
   url:   String,
}

const DAY_MS: u64 = 86_400_000;
/// Times below this are in seconds, since in milliseconds it is in 1973.
const FIRST_MS: u64 = 100_000_000_000;
/// Discord takes `name`, `details`, `state` and tooltips of 2 to 128 characters.
const LINE: usize = 128;
const LABEL: usize = 31;
const RETRY_MS: u32 = 15_000;
/// How long typing in a setting may pause before the activity changes.
const SETTLE_MS: u32 = 1_500;

thread_local! {
   static OPENED: Cell<u64> = const { Cell::new(0) };
   /// Counts settings changes, so only the last one is sent.
   static CHANGE: Cell<u64> = const { Cell::new(0) };
   /// The application the shown activity is for.
   static SHOWN: Cell<Option<u64>> = const { Cell::new(None) };
   static TOLD: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn cut(text: &str, most: usize) -> String {
   let mut units = 0;
   text
      .chars()
      .take_while(|letter| {
         units += letter.len_utf16();
         units <= most
      })
      .collect()
}

fn line(text: &str) -> Option<String> {
   let text = text.trim();
   if text.is_empty() {
      return None;
   }
   let mut line = cut(text, LINE);
   if line.encode_utf16().count() < 2 {
      // Keeps a single character without showing anything more.
      line.push('\u{200B}');
   }
   Some(line)
}

fn image(name: &str) -> Option<String> {
   let name = name.trim();
   (!name.is_empty()).then(|| name.to_owned())
}

fn button(label: &str, link: &str) -> Option<Button> {
   let (label, link) = (label.trim(), link.trim());
   let web = link.starts_with("https://") || link.starts_with("http://");
   (!label.is_empty() && web).then(|| {
      Button {
         label: cut(label, LABEL),
         url:   link.to_owned(),
      }
   })
}

/// A typed Unix time in milliseconds.
fn time(text: &str) -> Option<u64> {
   let time = text.trim().parse::<u64>().ok().filter(|&time| time > 0)?;
   if time < FIRST_MS {
      time.checked_mul(1000)
   } else {
      Some(time)
   }
}

/// When today began on this device, so the timer shows the clock.
fn midnight(now: u64) -> u64 {
   let offset = i64::from(local_offset(now).unwrap_or(0)) * 1000;
   let into_day = now.saturating_add_signed(offset) % DAY_MS;
   now.saturating_sub(into_day)
}

fn timestamps(options: &Options) -> Option<Timestamps> {
   let from = |start| Some(Timestamps { start, end: None });
   match options.timer {
      Timer::None => None,
      Timer::Opened => from(Some(OPENED.get())),
      Timer::TimeOfDay => from(Some(midnight(now()))),
      Timer::Custom => {
         let (start, end) = (time(&options.start), time(&options.end));
         (start.is_some() || end.is_some()).then_some(Timestamps { start, end })
      },
   }
}

fn activity(options: &Options) -> Activity {
   let large_image = image(&options.large_image);
   let small_image = image(&options.small_image);
   let assets = (large_image.is_some() || small_image.is_some()).then(|| {
      Assets {
         large_text: large_image.as_ref().and_then(|_| line(&options.large_text)),
         small_text: small_image.as_ref().and_then(|_| line(&options.small_text)),
         large_image,
         small_image,
      }
   });
   let buttons = [
      button(&options.button_one, &options.button_one_link),
      button(&options.button_two, &options.button_two_link),
   ]
   .into_iter()
   .flatten()
   .collect::<Vec<Button>>();
   Activity {
      name: line(&options.name),
      kind: match options.kind {
         Kind::Playing => 0,
         Kind::Listening => 2,
         Kind::Watching => 3,
         Kind::Competing => 5,
      },
      details: line(&options.details),
      state: line(&options.state),
      timestamps: timestamps(options),
      assets,
      buttons: (!buttons.is_empty()).then_some(buttons),
      instance: false,
   }
}

fn tell(problem: Option<String>) {
   let new = TOLD.with_borrow_mut(|told| {
      let new = *told != problem;
      told.clone_from(&problem);
      new
   });
   if new && let Some(problem) = problem {
      write(Level::Warn, &problem);
      toast(&format!("Custom RPC: {problem}"));
   }
}

/// Shows the activity the settings describe, or takes it down without an
/// application. False when Discord didn't take it.
async fn show() -> bool {
   let options = Options::load();
   let app = options.app.trim();
   let id = app.parse::<u64>().ok().filter(|&id| id > 0);
   if id.is_none() && !app.is_empty() {
      tell(Some(format!(
         "{app} is not an application ID. Copy one from discord.com/developers/applications"
      )));
   }
   if let Some(shown) = SHOWN.get()
      && Some(shown) != id
   {
      if let Err(err) = set_activity(shown, None).await {
         tell(Some(format!("Discord kept the old activity: {err}")));
         return false;
      }
      SHOWN.set(None);
   }
   let Some(id) = id else {
      return true;
   };
   match set_activity(id, Some(activity(&options).to_json())).await {
      Ok(()) => {
         SHOWN.set(Some(id));
         tell(None);
         true
      },
      Err(err) => {
         tell(Some(format!("Discord didn't take the activity: {err}")));
         false
      },
   }
}

struct CustomRpc;

#[sunbird_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [discord_write],
   description: "Shows a rich presence of your own making on your profile",
   version: "1.0.1",
   author: "Lumince",
   enabled: false,
)]
impl Plugin for CustomRpc {
   async fn init() -> Result<(), String> {
      OPENED.set(now());
      defer(0, CHANGE.get());
      Ok(())
   }

   async fn deferred(_tag: u32, change: u64) {
      if change > 0 {
         sleep(SETTLE_MS).await;
      }
      // Discord's local server can come up after the plugin.
      while change == CHANGE.get() && !show().await {
         sleep(RETRY_MS).await;
      }
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      let change = CHANGE.get() + 1;
      CHANGE.set(change);
      defer(0, change);
   }
}
