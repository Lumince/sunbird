//! Sunbird port of DevilBro's ServerDetails plugin for BetterDiscord.

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::sunbird::plugin::ui_handler::Event;
use sunbird::plugin::{
   discord::get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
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
      Rows,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Align,
      Badge,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      Image,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Piece,
      Rendered,
      Scroll,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      add_menu_action,
      decorate,
      open_dialog,
      open_url,
      toast,
   },
};
use sunbird_sdk::Decoration;

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "showOnHover",
      title = "Show server details on hover",
      description = "Add the extra details to server tooltips. Server Info is always in the \
                     right-click menu.",
      default = false
   )]
   show_on_hover: bool,
}

/// How long a failed load is left alone before the tooltip asks again.
const RETRY_MS: u64 = 30_000;
/// Discord's epoch, which every snowflake's timestamp counts from.
const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;

const LABEL: u32 = 0xFFB5_BAC1;
/// Discord's online and member counts' dots, as on an invite.
const ONLINE_DOT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><circle cx="15" cy="10" r="4" fill="#23a55a"/></svg>"##;
const MEMBERS_DOT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><path fill="#80848e" fill-rule="evenodd" d="M15 6a4 4 0 1 1 0 8a4 4 0 1 1 0-8zm0 1.8a2.2 2.2 0 1 0 0 4.4a2.2 2.2 0 1 0 0-4.4z"/></svg>"##;
const VALUE: u32 = 0xFFFF_FFFF;

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Tag)]
enum Hook {
   Menu,
   Presence,
   Supplemental,
   Dialog,
   Info,
   Friends,
   Blocked,
   Ignored,
   Owner,
   Created,
   Joined,
   Members,
   Boosts,
   Channels,
   Roles,
   Language,
}

impl Hook {
   const ALL: [Self; 8] = [
      Self::Owner,
      Self::Created,
      Self::Joined,
      Self::Members,
      Self::Boosts,
      Self::Channels,
      Self::Roles,
      Self::Language,
   ];
}

#[derive(Clone, Default)]
struct Entry {
   guild:        u64,
   name:         String,
   description:  Option<String>,
   icon:         Option<String>,
   vanity:       Option<String>,
   verification: Option<u64>,
   tier:         Option<u64>,
   owner:        Option<String>,
   owner_id:     Option<u64>,
   created:      Option<u64>,
   joined:       Option<u64>,
   members:      Option<u64>,
   online:       Option<u64>,
   boosts:       Option<u64>,
   channels:     Option<u64>,
   roles:        Option<u64>,
   locale:       Option<String>,
   loaded:       bool,
   failed_at:    u64,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static ENTRIES: RefCell<HashMap<u64, Entry>> = RefCell::new(HashMap::new());
   /// Servers being loaded, so a tooltip opening again does not load twice.
   static LOADING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
   static ROWS: RefCell<Vec<Decorator>> = const { RefCell::new(Vec::new()) };
}

fn pad(id: u64) -> String {
   format!("{id:020}")
}

fn id_of(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn parse_cell_text(rows: &Rows, column: &str) -> Option<String> {
   let index = rows.columns.iter().position(|name| name == column)?;
   let cell = rows.rows.first()?.get(index)?;
   match cell {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(value) => Some(value.to_string()),
      Cell::Real(value) => Some(value.to_string()),
      _ => None,
   }
}

async fn row_text(query: &str, args: Vec<String>) -> Option<String> {
   let rows = sql(query.to_owned(), args).await.ok()?;
   parse_cell_text(&rows, "v")
}

async fn count_channels(guild: u64) -> Option<u64> {
   // Exclude threads. Bound arguments are text, but json_extract returns
   // numbers.
   row_text(
      "SELECT COUNT(*) AS v FROM channels WHERE k LIKE ? AND COALESCE(json_extract(CAST(v AS \
       TEXT), '$.type'), 0) NOT IN (10, 11, 12)",
      vec![format!("{}:%", pad(guild))],
   )
   .await?
   .parse()
   .ok()
}

async fn user_name(key: &str) -> Option<String> {
   let rows = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name') AS g, json_extract(CAST(v AS TEXT), \
       '$.username') AS u FROM users WHERE k = ? LIMIT 1"
         .to_owned(),
      vec![key.to_owned()],
   )
   .await
   .ok()?;
   parse_cell_text(&rows, "g")
      .filter(|name| !name.is_empty())
      .or_else(|| parse_cell_text(&rows, "u"))
}

/// The joined date the cache keeps on the account's own member row, which the
/// API does not send.
async fn joined_from_members(guild: u64) -> Option<u64> {
   let me = row_text(
      "SELECT CAST(v AS TEXT) AS v FROM meta WHERE k = 'me' LIMIT 1",
      vec![],
   )
   .await?;
   let id = Value::parse(&me)
      .and_then(|me| me.get("id"))
      .and_then(|id| id_of(&id))
      .or_else(|| me.trim().trim_matches('"').parse().ok())?;
   let joined = row_text(
      "SELECT json_extract(CAST(v AS TEXT), '$.joined_at') AS v FROM members WHERE k = ? LIMIT 1",
      vec![format!("{}:{}", pad(guild), pad(id))],
   )
   .await?;
   iso_millis(&joined)
}

async fn guild_data(guild: u64) -> Result<Value, String> {
   if let Some(text) = row_text("SELECT CAST(v AS TEXT) AS v FROM guilds WHERE k = ?", vec![
      pad(guild),
   ])
   .await
      && let Some(value) = Value::parse(&text)
      && value.get("properties").is_some()
   {
      return Ok(value);
   }
   with_counts(guild).await
}

/// The server as Discord's API sends it, with its member and online counts,
/// which the cache doesn't keep.
async fn with_counts(guild: u64) -> Result<Value, String> {
   let res = get(format!("/guilds/{guild}?with_counts=true"))
      .await
      .map_err(|err| err.name().to_owned())?;
   if res.status != 200 {
      return Err(format!("HTTP {}", res.status));
   }
   Value::parse(&res.body).ok_or_else(|| "Invalid server profile".to_owned())
}

async fn load(guild: u64) -> Result<Entry, String> {
   let data = guild_data(guild).await?;
   // Cached guilds nest the server properties that Discord's GET returns at the
   // top level.
   let properties = data.get("properties");
   let props = properties.as_ref().unwrap_or(&data);
   let text = |key: &str| props.get(key)?.text().filter(|s| !s.is_empty());
   let number = |key: &str| props.get(key)?.unsigned();
   let owner_id = props.get("owner_id").and_then(|v| id_of(&v));
   let owner = match owner_id {
      Some(id) => user_name(&pad(id)).await.or_else(|| Some(id.to_string())),
      None => None,
   };
   let joined = match data
      .get("joined_at_ms")
      .and_then(|v| v.unsigned())
      .filter(|ms| *ms > 0)
   {
      Some(ms) => Some(ms),
      None => joined_from_members(guild).await,
   };
   Ok(Entry {
      guild,
      name: text("name").unwrap_or_else(|| "Server".to_owned()),
      description: text("description").filter(|s| !s.trim().is_empty()),
      icon: text("icon")
         .map(|hash| format!("https://cdn.discordapp.com/icons/{guild}/{hash}.png?size=64")),
      vanity: text("vanity_url_code").map(|code| format!("discord.gg/{code}")),
      verification: number("verification_level"),
      tier: number("premium_tier"),
      owner,
      owner_id,
      joined,
      created: Some((guild >> 22) + DISCORD_EPOCH_MS),
      members: data
         .get("member_count")
         .or_else(|| data.get("approximate_member_count"))
         .and_then(|v| v.unsigned()),
      online: data.get("approximate_presence_count").and_then(|v| v.unsigned()),
      boosts: number("premium_subscription_count"),
      channels: count_channels(guild).await,
      roles: data
         .get("roles")
         .filter(|roles| roles.kind() == Kind::Array)
         .map(|roles| roles.items().len().saturating_sub(1) as u64),
      locale: text("preferred_locale"),
      loaded: true,
      failed_at: 0,
   })
}

fn iso_millis(text: &str) -> Option<u64> {
   if text.len() < 19 {
      return None;
   }
   let year: i64 = text.get(0..4)?.parse().ok()?;
   let month: i64 = text.get(5..7)?.parse().ok()?;
   let day: i64 = text.get(8..10)?.parse().ok()?;
   let hour: i64 = text.get(11..13)?.parse().ok()?;
   let minute: i64 = text.get(14..16)?.parse().ok()?;
   let second: i64 = text.get(17..19)?.parse().ok()?;
   let millis = text
      .get(19..)
      .and_then(|rest| rest.strip_prefix('.'))
      .map_or(0, |fraction| {
         fraction
            .bytes()
            .take_while(u8::is_ascii_digit)
            .chain(std::iter::repeat(b'0'))
            .take(3)
            .fold(0, |value, digit| value * 10 + i64::from(digit - b'0'))
      });
   let offset: i64 = if matches!(text.chars().last(), Some('Z' | 'z')) {
      0
   } else if let Some(pos) = text.rfind(['+', '-']).filter(|pos| *pos > 10) {
      let sign: i64 = if text.as_bytes()[pos] == b'-' { -1 } else { 1 };
      let hours: i64 = text.get(pos + 1..pos + 3)?.parse().ok()?;
      let minutes: i64 = text.get(pos + 4..pos + 6)?.parse().ok()?;
      sign * (hours * 3600 + minutes * 60)
   } else {
      0
   };
   let days = unix_days(year, month, day)?;
   let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
   u64::try_from(seconds * 1000 + millis).ok()
}

fn unix_days(year: i64, month: i64, day: i64) -> Option<i64> {
   if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
      return None;
   }
   let shift = (14 - month) / 12;
   let years = year + 4800 - shift;
   let months = month + 12 * shift - 3;
   let julian =
      day + (153 * months + 2) / 5 + 365 * years + years / 4 - years / 100 + years / 400 - 32_045;
   Some(julian - 2_440_588)
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
   let z = days + 719_468;
   let era = z.div_euclid(146_097);
   let doe = z - era * 146_097;
   let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
   let year = yoe + era * 400;
   let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
   let mp = (5 * doy + 2) / 153;
   let day = doy - (153 * mp + 2) / 5 + 1;
   let month = if mp < 10 { mp + 3 } else { mp - 9 };
   let year = if month <= 2 { year + 1 } else { year };
   (year, month, day)
}

/// `dd/mm/yyyy`, in UTC like every timestamp the cache keeps.
fn when(ms: u64) -> String {
   let seconds = i64::try_from(ms / 1000).unwrap_or(i64::MAX);
   let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
   format!("{day:02}/{month:02}/{year:04}")
}

fn language(locale: &str) -> String {
   let name = match locale {
      "bg" => "Bulgarian",
      "cs" => "Czech",
      "da" => "Danish",
      "de" => "German",
      "el" => "Greek",
      "en-GB" => "English (UK)",
      "en-US" => "English (US)",
      "es-ES" => "Spanish (ES)",
      "es-419" => "Spanish (Latin America)",
      "fi" => "Finnish",
      "fr" => "French",
      "hi" => "Hindi",
      "hr" => "Croatian",
      "hu" => "Hungarian",
      "id" => "Indonesian",
      "it" => "Italian",
      "ja" => "Japanese",
      "ko" => "Korean",
      "lt" => "Lithuanian",
      "nl" => "Dutch",
      "no" => "Norwegian",
      "pl" => "Polish",
      "pt-BR" => "Portuguese (Brazil)",
      "ro" => "Romanian",
      "ru" => "Russian",
      "sv-SE" => "Swedish",
      "th" => "Thai",
      "tr" => "Turkish",
      "uk" => "Ukrainian",
      "vi" => "Vietnamese",
      "zh-CN" => "Chinese (Simplified)",
      "zh-TW" => "Chinese (Traditional)",
      _ => locale,
   };
   name.to_owned()
}

fn line(label: &str, value: &str) -> Rendered {
   Rendered {
      pieces: vec![
         Piece {
            text:  format!("{label}: "),
            color: Some(LABEL),
            icons: Vec::new(),
         },
         Piece {
            text:  value.to_owned(),
            color: Some(VALUE),
            icons: Vec::new(),
         },
      ],
      tint:   None,
   }
}

fn row(tag: Hook, entry: &Entry) -> Option<Rendered> {
   match tag {
      Hook::Owner => Some(line("Owner", entry.owner.as_deref()?)),
      Hook::Created => Some(line("Created", &when(entry.created?))),
      Hook::Joined => Some(line("Joined", &when(entry.joined?))),
      Hook::Members => Some(line("Members", &entry.members?.to_string())),
      Hook::Boosts => Some(line("Boosts", &entry.boosts?.to_string())),
      Hook::Channels => Some(line("Channels", &entry.channels?.to_string())),
      Hook::Roles => Some(line("Roles", &entry.roles?.to_string())),
      Hook::Language => Some(line("Language", &language(entry.locale.as_deref()?))),
      _ => None,
   }
}

fn sync_hover(enabled: bool) {
   if !enabled {
      ROWS.take();
      ENTRIES.with_borrow_mut(HashMap::clear);
   } else if ROWS.with_borrow(Vec::is_empty) {
      let rows: Result<Vec<_>, _> = Hook::ALL
         .into_iter()
         .enumerate()
         .map(|(i, hook)| decorate(hook.into(), Decoration::ServerTooltip.name(), i as i32))
         .collect();
      match rows {
         Ok(rows) => ROWS.set(rows),
         Err(_) => toast("Server tooltips are unavailable on this build."),
      }
   }
}

const TABS: [(Hook, &str); 4] = [
   (Hook::Info, "Server Info"),
   (Hook::Friends, "Friends"),
   (Hook::Blocked, "Blocked Users"),
   (Hook::Ignored, "Ignored Users"),
];

const PERSON: u32 = 1 << 16;

/// A Discord button, drawn as Primary while `active`, or a ghost list row.
fn button(label: String, style: ButtonStyle, active: bool) -> Component {
   Component::Button(Button {
      label,
      icon: None,
      style,
      active,
      disabled: false,
   })
}

#[derive(Clone)]
struct Person {
   id:     u64,
   name:   String,
   avatar: String,
}

type People = [Vec<Person>; 3];

struct Presence {
   color:    u32,
   activity: Option<String>,
}

thread_local! {
   static PRESENCES: RefCell<HashMap<u64, Presence>> = RefCell::new(HashMap::new());
   static SUBSCRIPTIONS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
}

fn activity(data: &Value) -> Option<String> {
   let activities = data.get("activities")?.items();
   let mut fallback = None;
   for item in activities {
      let kind = item.get("type").and_then(|v| v.unsigned());
      let field = |key: &str| item.get(key)?.text().filter(|s| !s.is_empty());
      if kind == Some(4) {
         let emoji = item
            .get("emoji")
            .filter(|e| e.get("id").and_then(|v| id_of(&v)).is_none())
            .and_then(|e| e.get("name"))
            .and_then(|v| v.text());
         let line = [emoji, field("state")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
         if !line.is_empty() {
            return Some(line);
         }
      } else if fallback.is_none() {
         fallback = field("name").map(|name| {
            match kind {
               Some(0) => format!("Playing {name}"),
               Some(2) => format!("♫ {}", field("details").unwrap_or(name)),
               _ => name,
            }
         });
      }
   }
   fallback
}

fn remember(data: &Value) {
   let Some(id) = data
      .get("user_id")
      .or_else(|| data.get("user")?.get("id"))
      .and_then(|v| id_of(&v))
   else {
      return;
   };
   let Some(status) = data.get("status").and_then(|v| v.text()) else {
      return;
   };
   PRESENCES.with_borrow_mut(|seen| {
      let color = match status.as_str() {
         "online" => 0x43A565,
         "idle" => 0xF0B232,
         "dnd" => 0xF23F43,
         _ => {
            seen.remove(&id);
            return;
         },
      };
      if seen.len() < 4096 || seen.contains_key(&id) {
         let activity = activity(data).map(|s| {
            let mut line = s.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some((idx, _)) = line.char_indices().nth(56) {
               line.truncate(idx);
               line.push('…');
            }
            line
         });
         seen.insert(id, Presence { color, activity });
      }
   });
}

// Only read people with a matching cached membership in this server.
async fn relationships(guild: u64) -> Option<People> {
   let rows = sql(
      "SELECT json_extract(CAST(r.v AS TEXT), '$.type') AS kind, COALESCE(json_extract(CAST(r.v \
       AS TEXT), '$.user_ignored'), 0) AS ignored, r.k, COALESCE(NULLIF(json_extract(CAST(u.v AS \
       TEXT), '$.global_name'), ''), json_extract(CAST(u.v AS TEXT), '$.username'), ltrim(r.k, \
       '0')) AS name, json_extract(CAST(u.v AS TEXT), '$.avatar'), json_extract(CAST(u.v AS \
       TEXT), '$.discriminator') FROM \
       relationships r JOIN members m ON m.k = ? || r.k LEFT JOIN users u ON u.k = r.k WHERE kind \
       IN (1, 2) OR ignored = 1 ORDER BY name COLLATE NOCASE"
         .to_owned(),
      vec![format!("{}:", pad(guild))],
   )
   .await
   .ok()?;
   let mut people = People::default();
   for row in rows.rows {
      let [
         kind,
         ignored,
         Cell::Text(key),
         Cell::Text(name),
         avatar,
         discriminator,
      ] = row.as_slice()
      else {
         continue;
      };
      let Ok(id) = key.parse::<u64>() else { continue };
      let path = match avatar {
         Cell::Text(hash) if !hash.is_empty() => format!("avatars/{id}/{hash}.png"),
         _ => {
            let legacy = match discriminator {
               Cell::Text(s) => s.parse::<u64>().unwrap_or_default(),
               Cell::Integer(n) => u64::try_from(*n).unwrap_or_default(),
               _ => 0,
            };
            let index = if legacy == 0 {
               (id >> 22) % 6
            } else {
               legacy % 5
            };
            format!("embed/avatars/{index}.png")
         },
      };
      let person = Person {
         id,
         name: name.clone(),
         avatar: format!("https://cdn.discordapp.com/{path}?size=64"),
      };
      if matches!(ignored, Cell::Integer(1)) {
         people[2].push(person.clone());
      }
      match kind {
         Cell::Integer(1) => people[0].push(person),
         Cell::Integer(2) => people[1].push(person),
         _ => {},
      }
   }
   Some(people)
}

fn picture(url: &str, size: u32) -> Result<Node, UiError> {
   node(Component::Image(Image {
      url:    url.to_owned(),
      width:  size,
      height: size,
   }))
}

fn person_row(person: &Person) -> Result<Node, UiError> {
   let row = node(Component::Row(stack(Space::Md, Align::Center)))?;
   let avatar = node(Component::Row(stack(Space::None, Align::Center)))?;
   let (color, activity) = PRESENCES.with_borrow(|seen| {
      seen
         .get(&person.id)
         .map_or((0x81858F, None), |p| (p.color, p.activity.clone()))
   });
   if let Ok(image) = picture(&person.avatar, 32) {
      avatar.insert(&image, None);
      if let Ok(dot) = Node::create_badge(Hook::Dialog.into(), &Badge {
         text:  String::new(),
         color: Some(color),
      }) {
         avatar.insert(&dot, None);
      }
      row.insert(&avatar, None);
   }
   let info = node(Component::Column(stack(Space::None, Align::Start)))?;
   info.insert(&text(&person.name, TextStyle::Heading)?, None);
   if let Some(line) = activity {
      info.insert(&text(&line, TextStyle::Label)?, None);
   }
   row.insert(&info, None);
   Ok(row)
}

fn tab(index: usize, people: Option<&People>, active: bool) -> Component {
   let mut label = TABS[index].1.to_owned();
   if index > 0
      && let Some(groups) = people
      && !groups[index - 1].is_empty()
   {
      label.push_str(&format!(" ({})", groups[index - 1].len()));
   }
   button(label, ButtonStyle::Secondary, active)
}

fn timestamp(ms: u64) -> String {
   format!(
      "{} {:02}:{:02} UTC",
      when(ms),
      ms / 3_600_000 % 24,
      ms / 60_000 % 60
   )
}

fn verification(level: u64) -> Option<String> {
   Some(
      match level {
         0 => "None",
         1 => "Low",
         2 => "Medium",
         3 => "High",
         4 => "Highest",
         _ => return None,
      }
      .to_owned(),
   )
}

fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

fn node(component: Component) -> Result<Node, UiError> {
   Node::create(Hook::Dialog.into(), &component)
}

fn text(value: &str, style: TextStyle) -> Result<Node, UiError> {
   node(Component::Text(Text {
      value: value.to_owned(),
      style,
      color: None,
   }))
}

fn scroll(columns: u8) -> Result<Node, UiError> {
   node(Component::Scroll(Scroll {
      max_height: Some(if columns == 1 { 600 } else { 320 }),
      columns,
   }))
}

/// `markup` drawn as Discord draws a message, or `plain` on a Sunbird that
/// can't.
fn value(plain: Option<String>, markup: Option<String>) -> Result<Node, UiError> {
   if let Some(markup) = markup
      && let Ok(node) = Node::create_markup(Hook::Dialog.into(), &markup)
   {
      return Ok(node);
   }
   text(plain.as_deref().unwrap_or("—"), TextStyle::Body)
}

fn details(entry: &Entry) -> Result<Node, UiError> {
   let grid = scroll(3)?;
   let boosts = entry.boosts.map(|count| {
      match entry.tier {
         Some(tier) => format!("{count} (Level {tier})"),
         None => count.to_string(),
      }
   });
   let time = |ms: Option<u64>| (ms.map(timestamp), ms.map(|ms| format!("<t:{}:f>", ms / 1000)));
   let same = |plain: Option<String>| (plain.clone(), plain);
   for (label, (plain, markup)) in [
      ("Server Owner", (entry.owner.clone(), entry.owner_id.map(|id| format!("<@{id}>")))),
      ("Created At", time(entry.created)),
      ("Joined At", time(entry.joined)),
      ("Vanity Link", same(entry.vanity.clone())),
      ("Preferred Locale", same(entry.locale.clone())),
      ("Verification Level", same(entry.verification.and_then(verification))),
      ("Server Boosts", same(boosts)),
      ("Channels", same(entry.channels.map(|n| n.to_string()))),
      ("Roles", same(entry.roles.map(|n| n.to_string()))),
   ] {
      let field = node(Component::Column(stack(Space::Xs, Align::Stretch)))?;
      field.insert(&text(label, TextStyle::Label)?, None);
      field.insert(&value(plain, markup)?, None);
      grid.insert(&field, None);
   }
   Ok(grid)
}

struct Page {
   _mounted: Mounted,
   root:     Node,
   body:     Node,
   buttons:  Vec<Node>,
   selected: usize,
   entry:    Entry,
   people:   Option<People>,
}

impl Page {
   fn open(entry: Entry, people: Option<People>) -> Result<Self, UiError> {
      let root = node(Component::Column(stack(Space::Md, Align::Stretch)))?;
      let header = node(Component::Row(stack(Space::Md, Align::Center)))?;
      // Discord's own icon, which draws the acronym of a server without one.
      if let Ok(icon) = Node::create_server_icon(Hook::Dialog.into(), entry.guild, 50)
         .or_else(|err| entry.icon.as_deref().map_or(Err(err), |url| picture(url, 48)))
      {
         header.insert(&icon, None);
      }
      let title = node(Component::Column(stack(Space::Xs, Align::Start)))?;
      title.insert(&text(&entry.name, TextStyle::Heading)?, None);
      let counts = node(Component::Row(stack(Space::Sm, Align::Center)))?;
      for (count, dot) in [(entry.online, ONLINE_DOT), (entry.members, MEMBERS_DOT)] {
         if let Some(count) = count {
            // The dot sits at its box's right edge, against its number.
            let pair = node(Component::Row(stack(Space::Xs, Align::Center)))?;
            pair.insert(&node(Component::Icon(Icon::Svg(dot.to_owned())))?, None);
            pair.insert(&text(&count.to_string(), TextStyle::Muted)?, None);
            counts.insert(&pair, None);
         }
      }
      title.insert(&counts, None);
      if let Some(description) = &entry.description {
         title.insert(&text(description, TextStyle::Body)?, None);
      }
      header.insert(&title, None);
      root.insert(&header, None);
      let nav = node(Component::Column(stack(Space::Sm, Align::Stretch)))?;
      let tabs = node(Component::Row(stack(Space::Sm, Align::Center)))?;
      let mut buttons = Vec::with_capacity(TABS.len());
      for (index, (tag, _)) in TABS.into_iter().enumerate() {
         let button = Node::create(tag.into(), &tab(index, people.as_ref(), index == 0))?;
         tabs.insert(&button, None);
         buttons.push(button);
      }
      nav.insert(&tabs, None);
      nav.insert(&node(Component::Divider)?, None);
      root.insert(&nav, None);
      let footer = node(Component::Row(stack(Space::None, Align::Center)))?;
      let body = details(&entry)?;
      root.insert(&body, None);
      let mounted = open_dialog(
         &Dialog {
            title:    "Server Info".to_owned(),
            subtitle: None,
            size:     DialogSize::Medium,
         },
         &root,
         Some(&footer),
      )?;
      Ok(Self {
         _mounted: mounted,
         root,
         body,
         buttons,
         selected: 0,
         entry,
         people,
      })
   }

   fn select(&mut self, tag: Hook) -> Result<(), UiError> {
      let Some(index) = TABS.iter().position(|(key, _)| *key == tag) else {
         return Ok(());
      };
      if index == self.selected {
         return Ok(());
      }
      let body = if index == 0 {
         details(&self.entry)?
      } else if let Some(people) = &self.people {
         let members = &people[index - 1];
         let list = scroll(1)?;
         if members.is_empty() {
            let category = TABS[index].1.to_lowercase();
            let empty = format!("No {category} found among cached server members.");
            list.insert(&text(&empty, TextStyle::Muted)?, None);
         }
         for (i, person) in members.iter().enumerate() {
            let button = Node::create(PERSON + i as u32, &button(person.name.clone(), ButtonStyle::Ghost, false))?;
            button.insert(&person_row(person)?, None);
            list.insert(&button, None);
         }
         list
      } else {
         text("Couldn't read cached server members.", TextStyle::Muted)?
      };
      for i in [self.selected, index] {
         self.buttons[i].update(&tab(i, self.people.as_ref(), i == index))?;
      }
      self.selected = index;
      self.root.remove(&self.body);
      self.root.insert(&body, None);
      self.body = body;
      Ok(())
   }
}

struct ServerDetails;

#[sunbird_sdk::plugin(
   platform: "desktop",
   grants: [gateway, discord_read],
   settings: Options,
   description: "Right-click a server for Server Info, friends, blocked and ignored users. Optionally show details on hover.",
   version: "1.0.8",
   author: "TheKingOppaiDragon",
   enabled: false,
   // The SDK this plugin pins is newer than the workspace's: its markup and
   // server icon nodes load only on Sunbird built from that commit on.
   min_sunbird: "2026.12.17.1452",
)]
impl Plugin for ServerDetails {
   async fn init() -> Result<(), String> {
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::Guild, &MenuAction {
         row:         Choice {
            label:  "Server Info".to_owned(),
            icon:   Some(Icon::Mana("CircleInformation".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(menu));
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [
         (Hook::Supplemental, sunbird_sdk::Event::ReadySupplemental),
         (Hook::Presence, sunbird_sdk::Event::PresenceUpdate),
      ]
      .into_iter()
      .filter_map(|(tag, event)| subscribe(tag.into(), event.name(), all).ok())
      .collect();
      SUBSCRIPTIONS.set(hooks);
      sync_hover(Options::load().show_on_hover);
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let data = payload.json();
      if tag == u32::from(Hook::Supplemental) {
         PRESENCES.with_borrow_mut(HashMap::clear);
         if let Some(friends) = data.get("merged_presences").and_then(|v| v.get("friends")) {
            for friend in friends.items() {
               remember(&friend);
            }
         }
      } else {
         remember(&data);
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      sync_hover(options.show_on_hover);
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, guild: u64) {
      let Ok(mut entry) = load(guild).await else {
         toast("Couldn't load this server's details.");
         return;
      };
      if entry.online.is_none()
         && let Ok(counts) = with_counts(guild).await
      {
         let count = |key: &str| counts.get(key).and_then(|v| v.unsigned());
         entry.online = count("approximate_presence_count");
         entry.members = entry.members.or_else(|| count("approximate_member_count"));
      }
      let people = relationships(guild).await;
      match Page::open(entry, people) {
         Ok(page) => PAGE.set(Some(page)),
         Err(error) => toast(&format!("Couldn't open Server Info ({})", error.name())),
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (Hook::try_from(tag), event) {
         (Ok(Hook::Dialog), Event::Dismissed) => {
            PAGE.take();
         },
         (Ok(tab), Event::Press) => {
            PAGE.with_borrow_mut(|page| {
               if let Some(page) = page
                  && page.select(tab).is_err()
               {
                  toast("Couldn't display this tab.");
               }
            })
         },
         (Err(PERSON..), Event::Press) => {
            let id = PAGE.with_borrow(|page| {
               let page = page.as_ref()?;
               let group = page.people.as_ref()?.get(page.selected.checked_sub(1)?)?;
               Some(group.get((tag - PERSON) as usize)?.id)
            });
            if let Some(id) = id
               && open_url(&format!("discord://-/users/{id}")).is_err()
            {
               toast("Couldn't open this profile.");
            }
         },
         _ => {},
      }
   }

   fn render(tag: u32, guild: u64) -> Option<Rendered> {
      let tag = Hook::try_from(tag).ok()?;
      let (entry, stale) = ENTRIES.with_borrow(|entries| {
         let entry = entries.get(&guild).cloned().unwrap_or_default();
         let stale = !entry.loaded && now().saturating_sub(entry.failed_at) > RETRY_MS;
         (entry, stale)
      });
      if stale && LOADING.with_borrow_mut(|loading| loading.insert(guild)) {
         defer(Hook::Owner.into(), guild);
      }
      if !entry.loaded {
         return None;
      }
      row(tag, &entry)
   }

   async fn deferred(_tag: u32, guild: u64) {
      let result = load(guild).await;
      LOADING.with_borrow_mut(|loading| loading.remove(&guild));
      if ROWS.with_borrow(Vec::is_empty) {
         return;
      }
      if let Err(err) = &result {
         write(Level::Warn, &format!("server-details: {err}"));
      }
      ENTRIES.with_borrow_mut(|entries| {
         let entry = entries.entry(guild).or_default();
         match result {
            Ok(loaded) => *entry = loaded,
            Err(_) => entry.failed_at = now(),
         }
      });
      ROWS.with_borrow(|rows| {
         for decorator in rows {
            decorator.invalidate(Some(guild));
         }
      });
   }
}
