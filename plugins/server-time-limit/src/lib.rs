//! Daily time limits for servers, a port of Lumince's ServerTimeLimit for
//! Vencord. Time counts while a limited server is open. Once its time is used
//! up the server is blocked until local midnight: opening it goes to Direct
//! Messages instead, with a notice. Limits can be added or tightened from the server's menu, and
//! raising or removing them, extra time and the rest go through the options,
//! which access control can guard with a passcode or a math problem.

mod clock;
mod sha256;

use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::BTreeMap,
};

use exports::sunbird::plugin::{
   gateway_send_handler::Verdict as SendVerdict,
   ui_handler::Event,
};
use sunbird::plugin::{
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   gateway_send::{
      SendHook,
      intercept,
   },
   host::{
      defer,
      local_offset,
      now,
      running_on,
      sleep,
   },
   json::Value as Json,
   log::{
      Level,
      write,
   },
   settings::{
      self,
      Kind,
      Spec,
      SwitchSpec,
      Value,
   },
   storage,
   stores::{
      self,
      sql,
   },
   types::{
      Icon,
      Place,
      Platform,
   },
   ui::{
      Action,
      Align,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      Input,
      InputStyle,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Select,
      SelectEntry,
      Space,
      Stack,
      Text,
      TextStyle,
      Toggle,
      UiError,
      add_menu_action,
      choose,
      current_place,
      mount,
      open_dialog,
      open_url,
      toast,
   },
};
use sunbird_sdk::{
   SendOp,
   Slot,
};

use crate::clock::DAY_MS;

const CONFIG: &str = "config";
const USAGE: &str = "usage";

/// Settings page keys.
const SHOW_TIMER: &str = "show_timer";
const PAUSE_AWAY: &str = "pause_away";
const OPTIONS: &str = "options";

/// Limits the server menu offers, in minutes a day.
const PRESETS: [u64; 4] = [15, 30, 60, 120];
/// The minutes a day a server just added starts with.
const NEW_LIMIT: u64 = 30;
/// Seconds counted between saves.
const SAVE_EVERY: u32 = 15;
/// The red cross beside a server that takes it off the list.
const CROSS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#f23f42" d="M17.3 5.3a1 1 0 1 1 1.4 1.4L13.42 12l5.3 5.3a1 1 0 0 1-1.42 1.4L12 13.42l-5.3 5.3a1 1 0 0 1-1.4-1.42L10.58 12l-5.3-5.3a1 1 0 0 1 1.42-1.4L12 10.58l5.3-5.3Z"/></svg>"##;
/// How long a dismissed block notice stays away while the server is still
/// open, so there is time to leave it.
const GRACE_MS: u64 = 5000;
/// How long Discord gets to leave a blocked server before it's asked again.
const LEAVE_MS: u64 = 3000;
/// How often the open server is looked at while one is blocked, so opening it
/// goes back out right away. Phones take longer to look, so they keep to once a
/// second.
const WATCH_MS: u64 = 200;
/// A gap between ticks longer than this is sleep or a stall, and isn't counted.
const LONGEST_TICK_MS: u64 = 5000;

/// Node tags. Each server row of the settings takes `ROWS + 4 * id` and the
/// three after it, and each server to add takes `FOUND + index`.
mod tag {
   pub const TIMER: u32 = 1;
   pub const MENU: u32 = 2;
   pub const LOOP: u32 = 3;
   pub const NOTICE: u32 = 4;
   pub const GATE: u32 = 10;
   pub const GATE_INPUT: u32 = 11;
   pub const GATE_CANCEL: u32 = 12;
   pub const GATE_OK: u32 = 13;
   pub const OPTIONS: u32 = 20;
   pub const CANCEL: u32 = 21;
   pub const SAVE: u32 = 22;
   pub const MESSAGE: u32 = 23;
   pub const MUTE: u32 = 24;
   pub const LOCK: u32 = 25;
   pub const ACCESS: u32 = 26;
   pub const DIFFICULTY: u32 = 27;
   pub const PASSCODE: u32 = 28;
   pub const CONFIRM: u32 = 29;
   pub const ADD_SERVER: u32 = 30;
   pub const BACK: u32 = 31;
   pub const FIND_SERVER: u32 = 32;
   pub const ROWS: u32 = 100;
   pub const FOUND: u32 = 100_000;
}

#[derive(Clone, Default, sunbird_sdk::FromJson, sunbird_sdk::ToJson)]
struct Config {
   /// Server id to minutes a day.
   #[json(default)]
   limits:     BTreeMap<String, u64>,
   /// `none`, `passcode` or `math`. Empty is `math`, as Vencord's default.
   #[json(default)]
   access:     String,
   /// `easy`, `medium` or `hard`. Empty is `medium`.
   #[json(default)]
   difficulty: String,
   /// SHA-256 of the passcode, hex.
   #[json(default)]
   passcode:   String,
   /// A note to yourself on the block notice.
   #[json(default)]
   message:    String,
   /// Mute blocked servers with Discord's own mute until midnight.
   #[json(default)]
   mute:       bool,
   /// Keep the options shut while any server is blocked.
   #[json(default)]
   lock:       bool,
}

impl Config {
   fn access(&self) -> &'static str {
      match self.access.as_str() {
         "none" => "none",
         // A passcode mode with no passcode set guards nothing.
         "passcode" if self.passcode.is_empty() => "none",
         "passcode" => "passcode",
         _ => "math",
      }
   }

   fn difficulty(&self) -> &'static str {
      match self.difficulty.as_str() {
         "easy" => "easy",
         "hard" => "hard",
         _ => "medium",
      }
   }

   fn limit(&self, guild: u64) -> Option<u64> {
      self.limits.get(&guild.to_string()).copied()
   }
}

#[derive(Clone, Default, sunbird_sdk::FromJson, sunbird_sdk::ToJson)]
struct Usage {
   /// The local day this counts, `YYYY-MM-DD`.
   day:   String,
   /// Server id to seconds spent today.
   #[json(default)]
   used:  BTreeMap<String, u64>,
   /// Server id to extra seconds granted today.
   #[json(default)]
   bonus: BTreeMap<String, u64>,
   /// Servers this plugin muted until midnight today.
   #[json(default)]
   muted: Vec<String>,
}

/// The access check before the options.
struct Gate {
   _dialog: Mounted,
   problem: Option<Node>,
   input:   Node,
   error:   Node,
   typed:   String,
   answer:  i64,
}

/// One server in the settings.
struct Row {
   /// Its tags start at `ROWS + 4 * id`.
   id:    u32,
   guild: u64,
   card:  Node,
   /// The limit it was listed with, which the server's menu may tighten while
   /// the settings are open.
   saved: Option<u64>,
   limit: String,
   extra: String,
}

/// The settings while they are open, with what has been typed so far.
struct Edit {
   _dialog:    Mounted,
   footer:     Footer,
   error:      Node,
   /// What the dialog shows: `main`, or the picker while a server is picked.
   root:       Node,
   main:       Node,
   /// The servers' cards, and what stands in for them when there are none.
   cards:      Node,
   empty:      Node,
   rows:       Vec<Row>,
   next_row:   u32,
   /// Servers taken off the list, whose limits go when it's saved.
   removed:    Vec<u64>,
   picker:     Picker,
   guard:      Guard,
   message:    String,
   mute:       bool,
   lock:       bool,
   access:     String,
   difficulty: String,
   passcode:   String,
   confirm:    String,
}

/// The dialog's buttons. Enter presses the primary one, so Save goes away
/// while a server is picked.
struct Footer {
   row:    Node,
   cancel: Node,
   save:   Node,
   back:   Node,
}

/// What access control asks for: only the chosen kind's fields show.
struct Guard {
   holder:   Node,
   math:     Node,
   passcode: Node,
}

impl Guard {
   fn show(&self, access: &str) {
      self.holder.remove(&self.math);
      self.holder.remove(&self.passcode);
      match access {
         "math" => {
            self.holder.insert(&self.math, None);
         },
         "passcode" => {
            self.holder.insert(&self.passcode, None);
         },
         _ => {},
      }
   }
}

impl Edit {
   /// Lists `guild` with `limit`, or a new one, and what it used today.
   fn add_row(
      &mut self,
      guild: u64,
      name: &str,
      limit: Option<u64>,
      status: String,
   ) -> Result<(), UiError> {
      let id = self.next_row;
      let base = tag::ROWS + 4 * id;
      let card = Node::create(base + 3, &column())?;
      let title = Node::create(base + 3, &row())?;
      // Phones have no server icon to draw.
      if let Ok(icon) = Node::create_server_icon(base + 3, guild, 24) {
         title.insert(&icon, None);
      }
      title.insert(
         &Node::create(base + 3, &text(name.to_owned(), TextStyle::Heading))?,
         None,
      );
      title.insert(
         &Node::create(
            base + 2,
            &Component::Button(Button {
               label:    "Remove".to_owned(),
               icon:     Some(Icon::Svg(CROSS.to_owned())),
               style:    ButtonStyle::Icon,
               active:   false,
               disabled: false,
            }),
         )?,
         None,
      );
      card.insert(&title, None);
      card.insert(
         &Node::create(base + 3, &text(status, TextStyle::Muted))?,
         None,
      );
      let initial = limit.unwrap_or(NEW_LIMIT).to_string();
      card.insert(
         &labeled(
            "Minutes a day",
            &Node::create(base, &input(&initial, "Minutes"))?,
         )?,
         None,
      );
      if limit.is_some() {
         card.insert(
            &labeled(
               "Add today (minutes)",
               &Node::create(base + 1, &input("", "0"))?,
            )?,
            None,
         );
      }
      if self.rows.is_empty() {
         self.cards.remove(&self.empty);
      }
      self.cards.insert(&card, None);
      self.next_row += 1;
      self.rows.push(Row {
         id,
         guild,
         card,
         saved: limit,
         limit: initial,
         extra: String::new(),
      });
      Ok(())
   }

   fn remove_row(&mut self, id: u32) {
      let Some(at) = self.rows.iter().position(|row| row.id == id) else {
         return;
      };
      let row = self.rows.remove(at);
      self.cards.remove(&row.card);
      self.removed.push(row.guild);
      if self.rows.is_empty() {
         self.cards.insert(&self.empty, None);
      }
   }

   /// Shows the servers to pick from in place of the settings.
   fn open_picker(&mut self) {
      let taken: Vec<u64> = self.rows.iter().map(|row| row.guild).collect();
      self.picker.search.set_input("");
      self.picker.taken = taken;
      self.picker.find("");
      self.root.remove(&self.main);
      self.root.insert(&self.picker.page, None);
      self.footer.row.remove(&self.footer.cancel);
      self.footer.row.remove(&self.footer.save);
      self.footer.row.insert(&self.footer.back, None);
   }

   fn close_picker(&self) {
      self.root.remove(&self.picker.page);
      self.root.insert(&self.main, None);
      self.footer.row.remove(&self.footer.back);
      self.footer.row.insert(&self.footer.cancel, None);
      self.footer.row.insert(&self.footer.save, None);
   }

   /// Lists the server at `index` of the picker.
   fn pick(&mut self, index: usize) {
      let Some(found) = self.picker.guilds.get(index) else {
         return;
      };
      let (guild, name) = (found.guild, found.name.clone());
      self.close_picker();
      if self.rows.iter().any(|row| row.guild == guild) {
         return;
      }
      let status = "New limit".to_owned();
      if let Err(err) = self.add_row(guild, &name, None, status) {
         write(Level::Warn, &format!("adding a server: {}", err.name()));
      }
   }
}

/// A search box over the servers a limit can be added to.
struct Picker {
   page:   Node,
   search: Node,
   list:   Node,
   /// What the list says when the search finds nothing.
   none:   Node,
   guilds: Vec<Found>,
   /// Servers already in the settings, which it leaves out.
   taken:  Vec<u64>,
}

struct Found {
   guild: u64,
   name:  String,
   line:  Node,
   shown: bool,
}

impl Picker {
   fn new(guilds: Vec<(u64, String)>) -> Result<Self, UiError> {
      let guilds = guilds
         .into_iter()
         .zip(tag::FOUND..)
         .map(|((guild, name), tag)| {
            let line = Node::create(
               tag::OPTIONS,
               &Component::Row(Stack {
                  gap:   Space::Xs,
                  align: Align::Center,
                  wrap:  false,
               }),
            )?;
            if let Ok(icon) = Node::create_server_icon(tag::OPTIONS, guild, 24) {
               line.insert(&icon, None);
            }
            line.insert(&Node::create(tag, &button(&name, ButtonStyle::Ghost))?, None);
            Ok(Found {
               guild,
               name,
               line,
               shown: false,
            })
         })
         .collect::<Result<_, UiError>>()?;
      let picker = Self {
         page: Node::create(tag::OPTIONS, &column())?,
         search: Node::create(
            tag::FIND_SERVER,
            &Component::Input(Input {
               initial:     String::new(),
               placeholder: "Search servers".to_owned(),
               style:       InputStyle::Search,
               multiline:   false,
            }),
         )?,
         list: Node::create(tag::OPTIONS, &column())?,
         none: Node::create(
            tag::OPTIONS,
            &text("No servers found".to_owned(), TextStyle::Muted),
         )?,
         guilds,
         taken: Vec::new(),
      };
      picker.page.insert(&picker.search, None);
      picker.page.insert(&picker.list, None);
      Ok(picker)
   }

   /// Lists the servers whose name has `search` in it, in any case.
   fn find(&mut self, search: &str) {
      let search = search.trim().to_lowercase();
      self.list.remove(&self.none);
      for found in &mut self.guilds {
         if std::mem::take(&mut found.shown) {
            self.list.remove(&found.line);
         }
      }
      for found in &mut self.guilds {
         if !self.taken.contains(&found.guild) && named(&found.name, &search) {
            found.shown = true;
            self.list.insert(&found.line, None);
         }
      }
      if !self.guilds.iter().any(|found| found.shown) {
         self.list.insert(&self.none, None);
      }
   }
}

/// Whether `name` has the lowercase `search` in it, in any case.
fn named(name: &str, search: &str) -> bool {
   name.to_lowercase().contains(search)
}

#[derive(Default)]
struct State {
   config:    Config,
   usage:     Usage,
   /// Discord last told the gateway you were away.
   away:      bool,
   /// When the last tick ran, and the milliseconds counted toward the next
   /// second.
   last:      u64,
   carry:     u64,
   unsaved:   u32,
   /// The time left button and the server it shows.
   timer:     Option<(Node, Mounted)>,
   /// The server list refused the button, so it isn't asked again.
   no_timer:  bool,
   menu:      Option<Action>,
   hook:      Option<SendHook>,
   /// The server open at the last tick.
   inside:    Option<u64>,
   /// When the plugin last left a blocked server.
   left:      u64,
   /// A block notice is up, or was closed at this time.
   noticing:  bool,
   dismissed: u64,
   gate:      Option<Gate>,
   edit:      Option<Edit>,
   /// Seeds the math problems.
   seed:      u64,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static STARTED: Cell<bool> = const { Cell::new(false) };
   /// The settings are being put together, so a second press opens no others.
   static OPENING: Cell<bool> = const { Cell::new(false) };
}

// Day and usage.

/// The local day `at` falls in, as days since 1970-01-01.
fn local_day(at: u64) -> i64 {
   let offset = i64::from(local_offset(at).unwrap_or(0)) * 1000;
   (i64::try_from(at).unwrap_or(0) + offset).div_euclid(DAY_MS)
}

/// The next local midnight after `at`, in milliseconds since the epoch.
fn next_midnight(at: u64) -> i64 {
   let tomorrow = (local_day(at) + 1) * DAY_MS;
   // The offset at midnight itself, which differs on a daylight saving day.
   let guess = tomorrow - i64::from(local_offset(at).unwrap_or(0)) * 1000;
   let offset = local_offset(u64::try_from(guess).unwrap_or(at)).unwrap_or(0);
   tomorrow - i64::from(offset) * 1000
}

fn today() -> String {
   clock::date(local_day(now()))
}

fn remaining(state: &State, guild: u64) -> Option<u64> {
   let limit = state.config.limit(guild)?;
   let key = guild.to_string();
   let allowed = limit * 60 + state.usage.bonus.get(&key).copied().unwrap_or(0);
   let used = state.usage.used.get(&key).copied().unwrap_or(0);
   Some(allowed.saturating_sub(used))
}

fn blocked(state: &State, guild: u64) -> bool {
   remaining(state, guild) == Some(0)
}

fn any_blocked(state: &State) -> bool {
   state
      .config
      .limits
      .keys()
      .filter_map(|key| key.parse().ok())
      .any(|guild| blocked(state, guild))
}

/// Starts a fresh day's usage once the date changes. True when it did.
fn roll_day(state: &mut State) -> bool {
   let day = today();
   if state.usage.day == day {
      return false;
   }
   state.usage = Usage {
      day,
      ..Usage::default()
   };
   // Yesterday's last second isn't today's.
   state.last = now();
   state.carry = 0;
   true
}

/// Whether the host took `json`. An error can also be about an earlier write
/// that failed, and then the new value is kept and written with it.
fn store(key: &str, json: &str) -> bool {
   storage::set(key, json)
      .inspect_err(|err| write(Level::Warn, &format!("saving the {key}: {}", err.name())))
      .is_ok()
      || storage::get(key).as_deref() == Some(json)
}

fn save_config(config: &Config) -> bool {
   store(CONFIG, &config.to_json())
}

fn save_usage(usage: &Usage) -> bool {
   store(USAGE, &usage.to_json())
}

fn switch(key: &str, default: bool) -> bool {
   match settings::get(key) {
      Value::Switch(on) => on,
      _ => default,
   }
}

// Discord's cache.

/// A cache key as Discord spells an id.
fn key(id: u64) -> String {
   format!("{id:020}")
}

async fn first_cell(query: &str, args: Vec<String>) -> Option<stores::Cell> {
   let rows = sql(query.to_owned(), args)
      .await
      .inspect_err(|err| write(Level::Debug, &format!("reading the cache: {err}")))
      .ok()?;
   rows.rows.into_iter().next()?.into_iter().next()
}

/// Every server in Discord's cache, by name, for the options' server picker.
async fn all_guilds() -> Vec<(u64, String)> {
   const ALL: &str = "SELECT k, coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), \
                      json_extract(CAST(v AS TEXT), '$.name')) FROM guilds";
   let rows = match sql(ALL.to_owned(), Vec::new()).await {
      Ok(rows) => rows,
      Err(err) => {
         write(Level::Debug, &format!("listing servers: {err}"));
         return Vec::new();
      },
   };
   let mut guilds: Vec<(u64, String)> = rows
      .rows
      .into_iter()
      .filter_map(|row| {
         let mut cells = row.into_iter();
         let id = match cells.next()? {
            stores::Cell::Text(key) => key.trim_start_matches('0').parse().ok()?,
            stores::Cell::Integer(id) => u64::try_from(id).ok()?,
            _ => return None,
         };
         let name = match cells.next() {
            Some(stores::Cell::Text(name)) if !name.is_empty() => name,
            _ => return None,
         };
         Some((id, name))
      })
      .collect();
   guilds.sort_by_key(|(_, name)| name.to_lowercase());
   guilds
}

async fn guild_name(guild: u64) -> String {
   const NAME: &str = "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), \
                       json_extract(CAST(v AS TEXT), '$.name')) FROM guilds WHERE k = ?";
   match first_cell(NAME, vec![key(guild)]).await {
      Some(stores::Cell::Text(name)) if !name.is_empty() => name,
      _ => "This server".to_owned(),
   }
}

/// Whether you muted `guild` yourself, so the plugin leaves its mute alone.
async fn muted_by_you(guild: u64) -> bool {
   const MUTED: &str = "SELECT 1 FROM user_guild_settings WHERE k = ? AND json_extract(CAST(v AS \
                        TEXT), '$.muted') = 1 AND coalesce(json_extract(CAST(v AS TEXT), \
                        '$.mute_config.end_time'), '9') > strftime('%Y-%m-%dT%H:%M:%S', 'now')";
   first_cell(MUTED, vec![key(guild)]).await.is_some()
}

// Muting.

async fn patch_mute(guild: u64, body: String) -> bool {
   let request = Write {
      method: WriteMethod::Patch,
      path:   format!("/users/@me/guilds/{guild}/settings"),
      body:   Some(body),
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => true,
      Ok(response) => {
         write(
            Level::Warn,
            &format!("muting a server: HTTP {}", response.status),
         );
         false
      },
      Err(err) => {
         write(Level::Warn, &format!("muting a server: {}", err.name()));
         false
      },
   }
}

/// Mutes `guild` with Discord's own mute until midnight, which also stops
/// phone notifications and ends by itself even with the plugin off.
async fn mute_until_midnight(guild: u64) {
   let wanted = STATE
      .with_borrow(|state| state.config.mute && !state.usage.muted.contains(&guild.to_string()));
   if !wanted || muted_by_you(guild).await {
      return;
   }
   let at = now();
   let end = next_midnight(at);
   let window = (end - i64::try_from(at).unwrap_or(end)).max(0) / 1000;
   let body = format!(
      "{{\"muted\":true,\"mute_config\":{{\"selected_time_window\":{window},\"end_time\":\"{}\"\
       }}}}",
      clock::iso(end)
   );
   if patch_mute(guild, body).await {
      STATE.with_borrow_mut(|state| {
         state.usage.muted.push(guild.to_string());
         save_usage(&state.usage);
      });
   }
}

/// Takes back the plugin's own mute, as when a server gets more time.
async fn unmute(guild: u64) {
   let ours = STATE.with_borrow(|state| state.usage.muted.contains(&guild.to_string()));
   if ours && patch_mute(guild, "{\"muted\":false}".to_owned()).await {
      STATE.with_borrow_mut(|state| {
         state.usage.muted.retain(|id| *id != guild.to_string());
         save_usage(&state.usage);
      });
   }
}

// The time left button.

/// Seconds left at which the button turns red, as the Vencord timer does.
const LAST_MINUTE: u64 = 60;

fn timer_button(label: String, left: u64) -> Component {
   Component::Button(Button {
      label,
      icon: None,
      style: if left <= LAST_MINUTE {
         ButtonStyle::Danger
      } else {
         ButtonStyle::Secondary
      },
      active: false,
      disabled: false,
   })
}

/// Shows the time left on `guild` beside its name, or takes the button down.
/// Clients that can't draw it there have it under Home.
fn show_timer(state: &mut State, guild: Option<u64>) {
   let left = guild
      .filter(|_| switch(SHOW_TIMER, true))
      .and_then(|guild| remaining(state, guild));
   let Some(left) = left else {
      state.timer = None;
      return;
   };
   let label = if left == 0 {
      "Blocked today".to_owned()
   } else {
      format!("{} left", clock::clock(left))
   };
   if let Some((node, _)) = &state.timer {
      let _ = node.update(&timer_button(label, left));
      return;
   }
   if state.no_timer {
      return;
   }
   let mounted = Node::create(tag::TIMER, &timer_button(label, left))
      .and_then(|node| {
         mount(Slot::ServerHeader.name(), &node)
            .or_else(|_| mount(Slot::ServerList.name(), &node))
            .map(|mounted| (node, mounted))
      });
   match mounted {
      Ok(timer) => state.timer = Some(timer),
      Err(err) => {
         // Phones have no server list button.
         state.no_timer = true;
         if !matches!(err, UiError::NotOnThisPlatform) {
            write(Level::Info, &format!("no time left button: {}", err.name()));
         }
      },
   }
}

// Counting.

/// What a tick found.
enum Tick {
   Nothing,
   Warn(&'static str),
   /// The open server just ran out, or is open while blocked.
   Block(u64),
}

fn tick(state: &mut State, place: &Place) -> Tick {
   let at = now();
   let mut elapsed = at.saturating_sub(state.last);
   state.last = at;
   if roll_day(state) {
      elapsed = 0;
      state.unsaved = 0;
      save_usage(&state.usage);
   }

   let guild = place.guild;
   if state.inside != guild {
      // Opened just now, so a blocked one is left without a wait.
      state.inside = guild;
      state.left = 0;
      // What the server before it was open for isn't this one's.
      state.carry = 0;
      elapsed = 0;
      if state.unsaved > 0 && save_usage(&state.usage) {
         state.unsaved = 0;
      }
   }
   show_timer(state, guild);
   let Some(guild) = guild.filter(|&guild| state.config.limit(guild).is_some()) else {
      state.carry = 0;
      return Tick::Nothing;
   };
   if blocked(state, guild) {
      return Tick::Block(guild);
   }
   if state.away && switch(PAUSE_AWAY, true) {
      state.carry = 0;
      return Tick::Nothing;
   }
   if elapsed > LONGEST_TICK_MS {
      return Tick::Nothing;
   }

   state.carry += elapsed;
   let seconds = state.carry / 1000;
   state.carry %= 1000;
   if seconds == 0 {
      return Tick::Nothing;
   }
   let before = remaining(state, guild).unwrap_or(0);
   *state.usage.used.entry(guild.to_string()).or_default() += seconds;
   let after = remaining(state, guild).unwrap_or(0);
   show_timer(state, Some(guild));

   state.unsaved += u32::try_from(seconds).unwrap_or(SAVE_EVERY);
   if (after == 0 || state.unsaved >= SAVE_EVERY) && save_usage(&state.usage) {
      state.unsaved = 0;
   }
   if after == 0 {
      Tick::Block(guild)
   } else if before > 60 && after <= 60 {
      Tick::Warn("1 minute left on this server today")
   } else if before > 300 && after <= 300 {
      Tick::Warn("5 minutes left on this server today")
   } else {
      Tick::Nothing
   }
}

/// Goes to Direct Messages, out of the server, unless it just did.
fn leave() {
   let due = STATE.with_borrow_mut(|state| {
      let due = now().saturating_sub(state.left) >= LEAVE_MS;
      if due {
         state.left = now();
      }
      due
   });
   if !due {
      return;
   }
   if let Err(err) = open_url("discord://-/channels/@me") {
      write(Level::Info, &format!("can't leave the server: {}", err.name()));
   }
}

/// The block notice, which comes back a few seconds after it is closed for as
/// long as the server stays open.
async fn notice(guild: u64) {
   let show = STATE.with_borrow_mut(|state| {
      let due = !state.noticing && now().saturating_sub(state.dismissed) >= GRACE_MS;
      state.noticing |= due;
      due
   });
   if !show {
      return;
   }
   mute_until_midnight(guild).await;

   let name = guild_name(guild).await;
   // Extra time may have been added meanwhile.
   let still = STATE.with_borrow_mut(|state| {
      state.noticing = blocked(state, guild);
      state.noticing
   });
   if !still {
      return;
   }
   let (limit, note) = STATE.with_borrow(|state| {
      (
         state.config.limit(guild).unwrap_or(0),
         state.config.message.trim().to_owned(),
      )
   });
   let unblocks = clock::weekday(local_day(now()) + 1);
   let mut text = format!(
      "You've used all {} of your daily limit for this server. It unblocks at midnight \
       ({unblocks}).",
      clock::minutes(limit)
   );
   if !note.is_empty() {
      text.push_str("\n\nA message from yourself:\n");
      text.push_str(&note);
   }
   let ok = Choice {
      label:  "OK".to_owned(),
      icon:   None,
      danger: false,
   };
   choose(
      Some(format!("{name} is blocked for today")),
      Some(text),
      vec![ok],
   )
   .await;

   STATE.with_borrow_mut(|state| {
      state.noticing = false;
      state.dismissed = now();
   });
}

async fn run() {
   // Servers blocked earlier today get their mute back after a restart.
   let blocked_now: Vec<u64> = STATE.with_borrow(|state| {
      state
         .config
         .limits
         .keys()
         .filter_map(|key| key.parse().ok())
         .filter(|&guild| blocked(state, guild))
         .collect()
   });
   for guild in blocked_now {
      mute_until_midnight(guild).await;
   }

   STATE.with_borrow_mut(|state| state.last = now());
   let phone = matches!(running_on(), Platform::Android | Platform::Ios);
   loop {
      let place = current_place();
      match STATE.with_borrow_mut(|state| tick(state, &place)) {
         Tick::Nothing => {},
         Tick::Warn(text) => toast(text),
         // On its own, so time on other servers counts while it is up.
         Tick::Block(guild) => {
            leave();
            if !STATE.with_borrow(|state| state.noticing) {
               defer(tag::NOTICE, guild);
            }
         },
      }
      let watching = !phone && STATE.with_borrow(any_blocked);
      let every = if watching { WATCH_MS } else { 1000 };
      let wait = every - now() % every;
      sleep(u32::try_from(wait).unwrap_or(1000).max(50)).await;
   }
}

// Access control.

fn next_random(state: &mut State) -> u64 {
   // xorshift64*, seeded from the clock. A guard against impulse, not a secret.
   if state.seed == 0 {
      state.seed = now() | 1;
   }
   state.seed ^= state.seed >> 12;
   state.seed ^= state.seed << 25;
   state.seed ^= state.seed >> 27;
   state.seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

fn random(state: &mut State, low: i64, high: i64) -> i64 {
   let span = u64::try_from(high - low + 1).unwrap_or(1);
   low + i64::try_from(next_random(state) % span).unwrap_or(0)
}

/// A problem and its answer, as the Vencord version made them.
fn problem(state: &mut State) -> (String, i64) {
   match state.config.difficulty() {
      "easy" => {
         let (a, b) = (random(state, 20, 99), random(state, 10, 99));
         if next_random(state) % 2 == 0 {
            (format!("{a} + {b}"), a + b)
         } else {
            (format!("{} − {}", a.max(b), a.min(b)), (a - b).abs())
         }
      },
      "hard" => {
         let (a, b) = (random(state, 12, 49), random(state, 12, 49));
         (format!("{a} × {b}"), a * b)
      },
      _ => {
         let (a, b, c) = (
            random(state, 12, 99),
            random(state, 3, 9),
            random(state, 10, 99),
         );
         (format!("{a} × {b} + {c}"), a * b + c)
      },
   }
}

fn text(value: String, style: TextStyle) -> Component {
   Component::Text(Text {
      value,
      style,
      color: None,
   })
}

fn column() -> Component {
   Component::Column(Stack {
      gap:   Space::Sm,
      align: Align::Stretch,
      wrap:  false,
   })
}

fn row() -> Component {
   Component::Row(Stack {
      gap:   Space::Sm,
      align: Align::Center,
      wrap:  true,
   })
}

fn button(label: &str, style: ButtonStyle) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   })
}

fn input(initial: &str, placeholder: &str) -> Component {
   Component::Input(Input {
      initial:     initial.to_owned(),
      placeholder: placeholder.to_owned(),
      style:       InputStyle::Plain,
      multiline:   false,
   })
}

/// Opens the options, through the access check unless there is none.
async fn open_options() {
   let (locked, access) = STATE.with_borrow(|state| {
      let open = state.gate.is_some() || state.edit.is_some();
      (
         (!open).then(|| state.config.lock && any_blocked(state)),
         state.config.access(),
      )
   });
   let Some(locked) = locked else {
      return;
   };
   if locked {
      let ok = Choice {
         label:  "OK".to_owned(),
         icon:   None,
         danger: false,
      };
      choose(
         Some("Server Time Limit settings".to_owned()),
         Some(
            "The settings are locked while a server is blocked. They unlock at midnight.".to_owned(),
         ),
         vec![ok],
      )
      .await;
      return;
   }
   if access == "none" {
      show_options().await;
      return;
   }
   if let Err(err) = open_gate(access) {
      write(
         Level::Warn,
         &format!("opening the access check: {}", err.name()),
      );
   }
}

fn open_gate(access: &str) -> Result<(), UiError> {
   let root = Node::create(tag::GATE, &column())?;
   let math = access == "math";
   let prompt = if math {
      "Solve this problem to open the settings."
   } else {
      "Enter your passcode to open the settings."
   };
   root.insert(
      &Node::create(tag::GATE, &text(prompt.to_owned(), TextStyle::Body))?,
      None,
   );
   let (shown, answer) = if math {
      STATE.with_borrow_mut(problem)
   } else {
      (String::new(), 0)
   };
   let problem = if math {
      let node = Node::create(tag::GATE, &text(format!("{shown} = ?"), TextStyle::Heading))?;
      root.insert(&node, None);
      Some(node)
   } else {
      None
   };
   let field = Node::create(
      tag::GATE_INPUT,
      &input("", if math { "Answer" } else { "Passcode" }),
   )?;
   root.insert(&field, None);
   let error = Node::create(tag::GATE, &text(String::new(), TextStyle::Muted))?;
   root.insert(&error, None);

   let footer = Node::create(tag::GATE, &row())?;
   footer.insert(
      &Node::create(tag::GATE_CANCEL, &button("Cancel", ButtonStyle::Secondary))?,
      None,
   );
   footer.insert(
      &Node::create(tag::GATE_OK, &button("OK", ButtonStyle::Primary))?,
      None,
   );
   let dialog = open_dialog(
      &Dialog {
         title:    "Server Time Limit settings".to_owned(),
         subtitle: None,
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   STATE.with_borrow_mut(|state| {
      state.gate = Some(Gate {
         _dialog: dialog,
         problem,
         input: field,
         error,
         typed: String::new(),
         answer,
      });
   });
   Ok(())
}

/// Checks what was typed. True when it passed and the gate is closed.
fn check_gate(state: &mut State) -> bool {
   let math = state.config.access() == "math";
   let Some(gate) = &state.gate else {
      return false;
   };
   let typed = gate.typed.trim().to_owned();
   let passed = if math {
      typed
         .parse::<i64>()
         .is_ok_and(|answer| answer == gate.answer)
   } else {
      sha256::hex(&typed) == state.config.passcode
   };
   if passed {
      state.gate = None;
      return true;
   }
   let message = if math {
      let was = gate.answer;
      let (shown, answer) = problem(state);
      let Some(gate) = &mut state.gate else {
         return false;
      };
      gate.answer = answer;
      if let Some(node) = &gate.problem {
         let _ = node.update(&text(format!("{shown} = ?"), TextStyle::Heading));
      }
      format!("Incorrect, the answer was {was}. Here's a new one.")
   } else {
      "Incorrect passcode.".to_owned()
   };
   if let Some(gate) = &mut state.gate {
      gate.typed.clear();
      gate.input.set_input("");
      let _ = gate.error.update(&text(message, TextStyle::Muted));
   }
   false
}

// The settings.

async fn show_options() {
   if OPENING.replace(true) {
      return;
   }
   load_options().await;
   OPENING.set(false);
}

async fn load_options() {
   let limits: Vec<(u64, u64)> = STATE.with_borrow(|state| {
      state
         .config
         .limits
         .iter()
         .filter_map(|(guild, &limit)| Some((guild.parse().ok()?, limit)))
         .collect()
   });
   let mut listed = Vec::with_capacity(limits.len());
   for (guild, limit) in limits {
      listed.push((guild, guild_name(guild).await, Some(limit)));
   }
   let guilds = all_guilds().await;
   // Without a list to pick from, the open server is the one to add.
   if guilds.is_empty()
      && let Some(open) = current_place().guild
      && !listed.iter().any(|&(guild, ..)| guild == open)
   {
      listed.push((open, guild_name(open).await, None));
   }
   if let Err(err) = build_options(listed, guilds) {
      write(Level::Warn, &format!("opening the settings: {}", err.name()));
   }
}

fn used_today(state: &State, guild: u64) -> String {
   let spent = state
      .usage
      .used
      .get(&guild.to_string())
      .copied()
      .unwrap_or(0);
   match remaining(state, guild) {
      Some(0) => format!("Used {} today, blocked", clock::short(spent)),
      Some(left) => {
         format!(
            "Used {} today, {} left",
            clock::short(spent),
            clock::short(left)
         )
      },
      None => "New limit".to_owned(),
   }
}

fn heading(root: &Node, title: &str) -> Result<(), UiError> {
   root.insert(
      &Node::create(tag::OPTIONS, &text(title.to_owned(), TextStyle::Label))?,
      None,
   );
   Ok(())
}

fn note(root: &Node, value: &str) -> Result<(), UiError> {
   root.insert(
      &Node::create(tag::OPTIONS, &text(value.to_owned(), TextStyle::Muted))?,
      None,
   );
   Ok(())
}

fn labeled(label: &str, field: &Node) -> Result<Node, UiError> {
   let line = Node::create(tag::OPTIONS, &row())?;
   line.insert(
      &Node::create(tag::OPTIONS, &text(label.to_owned(), TextStyle::Body))?,
      None,
   );
   line.insert(field, None);
   Ok(line)
}

fn pick(entries: &[(&str, &str)], selected: &str) -> Select {
   Select {
      entries:  entries
         .iter()
         .map(|&(value, label)| {
            SelectEntry {
               value: value.to_owned(),
               label: label.to_owned(),
            }
         })
         .collect(),
      selected: Some(selected.to_owned()),
   }
}

fn toggle(tag: u32, label: &str, on: bool) -> Result<Node, UiError> {
   Node::create(
      tag,
      &Component::Toggle(Toggle {
         label: label.to_owned(),
         on,
      }),
   )
}

fn build_guard(config: &Config) -> Result<Guard, UiError> {
   let math = labeled(
      "Math difficulty",
      &Node::create_select(
         tag::DIFFICULTY,
         &pick(
            &[
               ("easy", "Easy (a + b)"),
               ("medium", "Medium (a × b + c)"),
               ("hard", "Hard (2-digit × 2-digit)"),
            ],
            config.difficulty(),
         ),
      )?,
   )?;
   let passcode = Node::create(tag::OPTIONS, &column())?;
   let placeholder = if config.passcode.is_empty() {
      "New passcode"
   } else {
      "New passcode (empty keeps the current one)"
   };
   passcode.insert(&Node::create(tag::PASSCODE, &input("", placeholder))?, None);
   passcode.insert(
      &Node::create(tag::CONFIRM, &input("", "Confirm passcode"))?,
      None,
   );
   let guard = Guard {
      holder: Node::create(tag::OPTIONS, &column())?,
      math,
      passcode,
   };
   guard.show(config.access());
   Ok(guard)
}

/// Everything under the servers: the notice, notifications and access.
fn build_rest(main: &Node, config: &Config, guard: &Guard) -> Result<(), UiError> {
   heading(main, "Block notice")?;
   main.insert(
      &Node::create(
         tag::MESSAGE,
         &input(
            &config.message,
            "A message to yourself, shown when a server is blocked",
         ),
      )?,
      None,
   );

   heading(main, "Notifications")?;
   main.insert(
      &toggle(
         tag::MUTE,
         "Mute blocked servers until midnight",
         config.mute,
      )?,
      None,
   );
   note(
      main,
      "Uses Discord's own mute, so phone notifications stop too. It ends at midnight by itself, \
       and servers you muted yourself are left alone.",
   )?;

   heading(main, "Access control")?;
   main.insert(
      &Node::create_select(
         tag::ACCESS,
         &pick(
            &[
               ("none", "None"),
               ("passcode", "Passcode"),
               ("math", "Math problems"),
            ],
            config.access(),
         ),
      )?,
      None,
   );
   main.insert(&guard.holder, None);
   main.insert(
      &toggle(
         tag::LOCK,
         "Lock these settings while a server is blocked",
         config.lock,
      )?,
      None,
   );
   note(
      main,
      "Once a server is blocked, the settings can't be opened at all until midnight.",
   )
}

/// Opens the settings with `listed`'s servers, their names and limits, and
/// `guilds` to add from.
fn build_options(
   listed: Vec<(u64, String, Option<u64>)>,
   guilds: Vec<(u64, String)>,
) -> Result<(), UiError> {
   let config = STATE.with_borrow(|state| state.config.clone());
   let root = Node::create(tag::OPTIONS, &column())?;
   let main = Node::create(tag::OPTIONS, &column())?;
   root.insert(&main, None);

   heading(&main, "Server limits")?;
   let cards = Node::create(tag::OPTIONS, &column())?;
   main.insert(&cards, None);
   let empty = Node::create(
      tag::OPTIONS,
      &text("No limits yet.".to_owned(), TextStyle::Muted),
   )?;
   cards.insert(&empty, None);
   if !guilds.is_empty() {
      main.insert(
         &Node::create(
            tag::ADD_SERVER,
            &button("Add a server", ButtonStyle::Secondary),
         )?,
         None,
      );
   }
   let guard = build_guard(&config)?;
   build_rest(&main, &config, &guard)?;
   let error = Node::create(tag::OPTIONS, &text(String::new(), TextStyle::Muted))?;
   main.insert(&error, None);

   let footer = Footer {
      row:    Node::create(tag::OPTIONS, &row())?,
      cancel: Node::create(tag::CANCEL, &button("Cancel", ButtonStyle::Secondary))?,
      save:   Node::create(tag::SAVE, &button("Save", ButtonStyle::Primary))?,
      back:   Node::create(tag::BACK, &button("Back", ButtonStyle::Secondary))?,
   };
   footer.row.insert(&footer.cancel, None);
   footer.row.insert(&footer.save, None);
   let picker = Picker::new(guilds)?;
   let dialog = open_dialog(
      &Dialog {
         title:    "Server Time Limit settings".to_owned(),
         subtitle: Some("Limits reset at midnight".to_owned()),
         size:     DialogSize::Large,
      },
      &root,
      Some(&footer.row),
   )?;
   let mut edit = Edit {
      _dialog: dialog,
      footer,
      error,
      root,
      main,
      cards,
      empty,
      rows: Vec::new(),
      next_row: 0,
      removed: Vec::new(),
      picker,
      guard,
      access: config.access().to_owned(),
      difficulty: config.difficulty().to_owned(),
      message: config.message,
      mute: config.mute,
      lock: config.lock,
      passcode: String::new(),
      confirm: String::new(),
   };
   for (guild, name, limit) in listed {
      let status = STATE.with_borrow(|state| used_today(state, guild));
      edit.add_row(guild, &name, limit, status)?;
   }
   STATE.with_borrow_mut(|state| state.edit = Some(edit));
   Ok(())
}

fn validate(edit: &Edit, has_passcode: bool) -> Option<&'static str> {
   for row in &edit.rows {
      let limit = row.limit.trim();
      if limit.is_empty() {
         return Some("Type minutes a day for each server, or remove it with the red X.");
      }
      if !limit
         .parse::<u64>()
         .is_ok_and(|minutes| (1..=1440).contains(&minutes))
      {
         return Some("Daily limits must be between 1 and 1440 minutes.");
      }
      let extra = row.extra.trim();
      if !extra.is_empty()
         && !extra
            .parse::<u64>()
            .is_ok_and(|minutes| (1..=600).contains(&minutes))
      {
         return Some("Extra time must be between 1 and 600 minutes.");
      }
   }
   if edit.access != "passcode" {
      return None;
   }
   let passcode = edit.passcode.trim();
   if passcode != edit.confirm.trim() {
      return Some("Passcodes don't match.");
   }
   if !passcode.is_empty() && passcode.chars().count() < 4 {
      return Some("Passcodes must be at least 4 characters.");
   }
   if passcode.is_empty() && !has_passcode {
      return Some("Set a passcode first.");
   }
   None
}

/// Saves the settings. The servers whose state may have changed, or `None`
/// when they didn't save.
fn save_options(state: &mut State) -> Option<Vec<u64>> {
   let edit = state.edit.as_ref()?;
   if let Some(problem) = validate(edit, !state.config.passcode.is_empty()) {
      let _ = edit
         .error
         .update(&text(problem.to_owned(), TextStyle::Muted));
      toast(&format!("Not saved: {problem}"));
      return None;
   }
   let mut config = state.config.clone();
   let mut touched = Vec::new();
   for guild in &edit.removed {
      if config.limits.remove(&guild.to_string()).is_some() {
         touched.push(*guild);
      }
   }
   for row in &edit.rows {
      if let Ok(limit) = row.limit.trim().parse::<u64>()
         && row.saved != Some(limit)
      {
         config.limits.insert(row.guild.to_string(), limit);
      }
      touched.push(row.guild);
   }
   // Checking one trims it too.
   let passcode = edit.passcode.trim();
   if edit.access == "passcode" && !passcode.is_empty() {
      config.passcode = sha256::hex(passcode);
   }
   config.access.clone_from(&edit.access);
   config.difficulty.clone_from(&edit.difficulty);
   config.message.clone_from(&edit.message);
   config.mute = edit.mute;
   config.lock = edit.lock;
   let extras = edit
      .rows
      .iter()
      .filter_map(|row| Some((row.guild.to_string(), row.extra.trim().parse::<u64>().ok()?)))
      .collect::<Vec<_>>();
   // Midnight may have passed since the last tick, and extra time is today's.
   roll_day(state);
   let mut usage = state.usage.clone();
   for (key, extra) in extras {
      *usage.bonus.entry(key).or_default() += extra * 60;
   }
   // What wasn't saved stays typed in, and extra time counts only once it is.
   let saved = save_config(&config) && {
      state.config = config;
      save_usage(&usage)
   };
   if !saved {
      toast("The settings couldn't be saved");
      return None;
   }
   state.usage = usage;
   state.edit = None;
   // The plugin's own mutes are kept with today's usage, so they're checked
   // too.
   touched.extend(
      state
         .usage
         .muted
         .iter()
         .filter_map(|id| id.parse::<u64>().ok()),
   );
   touched.sort_unstable();
   touched.dedup();
   Some(touched)
}

/// After saving: servers that got more time or lost their limit are unmuted,
/// and ones still blocked are muted.
async fn settle_mutes(guilds: Vec<u64>) {
   for guild in guilds {
      let (mute, still) = STATE.with_borrow(|state| (state.config.mute, blocked(state, guild)));
      if mute && still {
         mute_until_midnight(guild).await;
      } else {
         unmute(guild).await;
      }
   }
}

/// The id of the settings row `tag` is in, and which of its fields it is.
fn row_field(tag: u32) -> Option<(u32, u32)> {
   let offset = tag.checked_sub(tag::ROWS)?;
   Some((offset / 4, offset % 4))
}

// The server menu.

fn preset_label(minutes: u64) -> String {
   format!("{} a day", clock::minutes(minutes))
}

fn menu_rows(limit: Option<u64>) -> Vec<Choice> {
   let mut rows: Vec<Choice> = PRESETS
      .iter()
      .map(|&minutes| {
         let label = match limit {
            Some(current) if current == minutes => format!("✓ {}", preset_label(minutes)),
            Some(current) if minutes > current => {
               format!("{} (raise in the settings)", preset_label(minutes))
            },
            _ => preset_label(minutes),
         };
         Choice {
            label,
            icon: None,
            danger: false,
         }
      })
      .collect();
   rows.push(Choice {
      label:  "Settings…".to_owned(),
      icon:   None,
      danger: false,
   });
   rows
}

struct ServerTimeLimit;

#[sunbird_sdk::plugin(
   grants: [gateway, discord_write, gateway_send],
   description: "Sets daily time limits for servers. Once a server's time is used up, it's blocked until midnight",
   version: "1.5.4",
   author: "Lumince",
)]
impl Plugin for ServerTimeLimit {
   async fn init() -> Result<(), String> {
      settings::define(&[
         Spec {
            key:         SHOW_TIMER.to_owned(),
            title:       "Time left button".to_owned(),
            description: Some(
               "Shows the time left beside the open server's name (Desktop)"
                  .to_owned(),
            ),
            kind:        Kind::Switch(SwitchSpec {
               default: true,
               holds:   None,
            }),
         },
         Spec {
            key:         PAUSE_AWAY.to_owned(),
            title:       "Pause while away".to_owned(),
            description: Some(
               "Stops counting once Discord marks you away after a while without input (Desktop)"
                  .to_owned(),
            ),
            kind:        Kind::Switch(SwitchSpec {
               default: true,
               holds:   None,
            }),
         },
         Spec {
            key:         OPTIONS.to_owned(),
            // A two-line description is a heading and its text, and leaves the
            // title for the button.
            title:       "Open".to_owned(),
            description: Some(
               "Settings\nChange limits, extra time, the block notice and access control"
                  .to_owned(),
            ),
            kind:        Kind::Button(None),
         },
      ]);

      let config = storage::get(CONFIG);
      // Nothing saved yet and a failed read look the same, but only after a
      // failed one is a write refused. Going on without the limits would save
      // over them later.
      if config.is_none() && !save_config(&Config::default()) {
         return Err("the saved limits couldn't be read".to_owned());
      }
      let config = config.and_then(|text| Config::parse(&text)).unwrap_or_default();
      let usage = storage::get(USAGE)
         .and_then(|text| Usage::parse(&text))
         .filter(|usage| usage.day == today())
         .unwrap_or_else(|| {
            Usage {
               day: today(),
               ..Usage::default()
            }
         });

      let menu = MenuAction {
         row:         Choice {
            label:  "Time limit".to_owned(),
            icon:   None,
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    menu_rows(None),
      };
      let menu = match add_menu_action(tag::MENU, MenuTarget::Guild, &menu) {
         Ok(action) => Some(action),
         // Phones have no server menu; the options add limits there.
         Err(UiError::NotOnThisPlatform) => None,
         Err(err) => {
            write(Level::Info, &format!("no server menu row: {}", err.name()));
            None
         },
      };
      // Discord tells the gateway when you go away, which pauses counting.
      let hook = intercept(tag::LOOP, SendOp::PresenceUpdate.op()).ok();

      STATE.with_borrow_mut(|state| {
         state.config = config;
         state.usage = usage;
         state.menu = menu;
         state.hook = hook;
      });
      if !STARTED.replace(true) {
         defer(tag::LOOP, 0);
      }
      Ok(())
   }

   async fn deferred(tag: u32, id: u64) {
      match tag {
         tag::LOOP => run().await,
         tag::NOTICE => notice(id).await,
         _ => {},
      }
   }

   fn gateway_send(_tag: u32, _op: u32, d: String) -> SendVerdict {
      // Only `afk` is read. The frame goes out as it came.
      if let Some(afk) = Json::parse(&d)
         .and_then(|json| json.get("afk"))
         .and_then(|afk| afk.boolean())
      {
         STATE.with_borrow_mut(|state| {
            // The second in which it changes counts for neither.
            if std::mem::replace(&mut state.away, afk) != afk {
               state.last = now();
               state.carry = 0;
            }
         });
      }
      SendVerdict::Keep
   }

   async fn setting_pressed(key: String) {
      if key == OPTIONS {
         open_options().await;
      }
   }

   fn menu_children(_tag: u32, _target: MenuTarget, id: u64) -> Vec<Choice> {
      menu_rows(STATE.with_borrow(|state| state.config.limit(id)))
   }

   async fn menu_action(_tag: u32, child: Option<u32>, _target: MenuTarget, id: u64) {
      let Some(child) = child.and_then(|child| usize::try_from(child).ok()) else {
         return;
      };
      let Some(&minutes) = PRESETS.get(child) else {
         open_options().await;
         return;
      };
      // Limits can be added or tightened here. Loosening them goes through the
      // options and their access check.
      let set = STATE.with_borrow_mut(|state| {
         if state
            .config
            .limit(id)
            .is_some_and(|current| minutes > current)
         {
            return None;
         }
         let mut config = state.config.clone();
         config.limits.insert(id.to_string(), minutes);
         let saved = save_config(&config);
         if saved {
            state.config = config;
         }
         Some(saved)
      });
      if set == Some(true) {
         toast(&format!("Limited to {}", preset_label(minutes)));
         if STATE.with_borrow(|state| blocked(state, id)) {
            mute_until_midnight(id).await;
         }
      } else if set == Some(false) {
         toast("The limit couldn't be saved");
      } else {
         toast("Raise or remove limits in the Server Time Limit settings");
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (tag::TIMER, Event::Press) => open_options().await,

         (tag::GATE_INPUT, Event::Input(typed)) => {
            STATE.with_borrow_mut(|state| {
               if let Some(gate) = &mut state.gate {
                  gate.typed = typed;
               }
            });
         },
         (tag::GATE_INPUT, Event::Submit(typed)) => {
            let passed = STATE.with_borrow_mut(|state| {
               if let Some(gate) = &mut state.gate {
                  gate.typed = typed;
               }
               check_gate(state)
            });
            if passed {
               show_options().await;
            }
         },
         (tag::GATE_OK, Event::Press) => {
            if STATE.with_borrow_mut(check_gate) {
               show_options().await;
            }
         },
         (tag::GATE_CANCEL, Event::Press) | (tag::GATE, Event::Dismissed) => {
            STATE.with_borrow_mut(|state| state.gate = None);
         },

         (tag::CANCEL, Event::Press) => {
            STATE.with_borrow_mut(|state| state.edit = None);
         },
         // Closing it any other way saves what was changed.
         (tag::OPTIONS, Event::Dismissed) => {
            let saved = STATE.with_borrow_mut(|state| {
               let before = (state.config.to_json(), state.usage.to_json());
               let touched = save_options(state);
               state.edit = None;
               touched.filter(|_| before != (state.config.to_json(), state.usage.to_json()))
            });
            if let Some(touched) = saved {
               toast("Settings saved");
               settle_mutes(touched).await;
            }
         },
         (tag::SAVE, Event::Press) => {
            if let Some(touched) = STATE.with_borrow_mut(save_options) {
               toast("Settings saved");
               settle_mutes(touched).await;
            }
         },

         (tag, event) => {
            STATE.with_borrow_mut(|state| {
               let Some(edit) = &mut state.edit else {
                  return;
               };
               match (tag, event) {
                  (tag::MESSAGE, Event::Input(text)) => edit.message = text,
                  (tag::MUTE, Event::Toggled(on)) => edit.mute = on,
                  (tag::LOCK, Event::Toggled(on)) => edit.lock = on,
                  (tag::ACCESS, Event::Input(value)) => {
                     edit.guard.show(&value);
                     edit.access = value;
                  },
                  (tag::DIFFICULTY, Event::Input(value)) => edit.difficulty = value,
                  (tag::PASSCODE, Event::Input(text)) => edit.passcode = text,
                  (tag::CONFIRM, Event::Input(text)) => edit.confirm = text,
                  (tag::ADD_SERVER, Event::Press) => edit.open_picker(),
                  (tag::BACK, Event::Press) => edit.close_picker(),
                  (tag::FIND_SERVER, Event::Input(text)) => edit.picker.find(&text),
                  (tag::FOUND.., Event::Press) => {
                     if let Ok(index) = usize::try_from(tag - tag::FOUND) {
                        edit.pick(index);
                     }
                  },
                  (tag, event) => {
                     let Some((id, field)) = row_field(tag) else {
                        return;
                     };
                     if matches!((field, &event), (2, Event::Press)) {
                        edit.remove_row(id);
                        return;
                     }
                     let Some(row) = edit.rows.iter_mut().find(|row| row.id == id) else {
                        return;
                     };
                     match (field, event) {
                        (0, Event::Input(text)) => row.limit = text,
                        (1, Event::Input(text)) => row.extra = text,
                        _ => {},
                     }
                  },
               }
            });
         },
      }
   }
}
