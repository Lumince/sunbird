//! Shows Discord's notifications in VR through XSOverlay, a port of XSOverlay
//! for Vencord.
//!
//! Discord decides which messages alert, so its notification settings, mutes
//! and status hold here too.

use std::{
   cell::RefCell,
   collections::HashSet,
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
      sleep,
   },
   http::{
      Method,
      OverlayNotice,
      Request,
      fetch,
      notify_overlay,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   settings::{
      Field,
      FieldKind,
      Kind,
      define_page,
   },
   stores::{
      Cell,
      message_alerted,
      sql,
   },
   ui::toast,
};
use sunbird_sdk::Event;

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Choice)]
enum Sound {
   #[choice(value = "default", label = "Default")]
   Default,
   #[choice(value = "warning", label = "Warning")]
   Warning,
   #[choice(value = "error", label = "Error")]
   Error,
   #[choice(value = "none", label = "None")]
   Silent,
}

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(key = "dms", title = "Direct messages", default = true)]
   dms:     bool,
   #[setting(key = "groups", title = "Group DMs", default = true)]
   groups:  bool,
   #[setting(key = "servers", title = "Servers", default = true)]
   servers: bool,
   #[setting(key = "calls", title = "Incoming calls", default = true)]
   calls:   bool,
   #[setting(key = "bots", title = "Messages from bots", default = false)]
   bots:    bool,
   #[setting(
      key = "seconds",
      title = "Seconds shown",
      default = 3.0,
      min = 1.0,
      max = 20.0,
      step = 1.0
   )]
   seconds: f64,
   #[setting(
      key = "longer",
      title = "Show long messages longer",
      description = "Up to 3 seconds more",
      default = true
   )]
   longer:  bool,
   #[setting(key = "sound", title = "Sound", default = Sound::Default)]
   sound:   Sound,
   #[setting(
      key = "volume",
      title = "Volume",
      description = "In percent",
      default = 20.0,
      min = 0.0,
      max = 100.0,
      step = 5.0
   )]
   volume:  f64,
   #[setting(
      key = "opacity",
      title = "Opacity",
      description = "In percent",
      default = 100.0,
      min = 10.0,
      max = 100.0,
      step = 5.0
   )]
   opacity: f64,
   #[setting(
      key = "udp",
      title = "Use UDP",
      description = "For XSOverlay versions from before its WebSocket, and other overlays that \
                     take its notifications, like OVR Toolkit",
      default = false
   )]
   udp:     bool,
}

#[derive(Clone, Copy, sunbird_sdk::Tag)]
enum Hook {
   Message,
   Call,
   CallEnd,
}

/// The SDK names no `CALL_UPDATE`, which carries a ring into a call already
/// going.
const CALL_UPDATE: &str = "CALL_UPDATE";
const TEST: &str = "test";
const DM: u64 = 1;
const GROUP_DM: u64 = 3;
/// Discord decides whether a message alerts while it handles the event.
const DECIDED_MS: u32 = 400;
/// The longest content sent, in characters. XSOverlay cuts off what doesn't
/// fit.
const LONGEST: usize = 600;
const MENTION: &str = "7289da";
const CHANNEL: &str = "8a2be2";
const PICTURES_KEPT: usize = 24;

thread_local! {
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   /// The calls ringing now, each shown once.
   static RINGING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
   static PICTURES: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
}

fn text(value: &Value, key: &str) -> Option<String> {
   value.get(key)?.text().filter(|text| !text.is_empty())
}

fn is(value: &Value, key: &str) -> bool {
   value.get(key).and_then(|value| value.boolean()) == Some(true)
}

fn items(value: &Value, key: &str) -> Vec<Value> {
   value.get(key).map(|list| list.items()).unwrap_or_default()
}

fn name(person: &Value) -> String {
   text(person, "global_name")
      .or_else(|| text(person, "username"))
      .unwrap_or_else(|| "Someone".to_owned())
}

/// `text` with nothing in it that the overlay takes for markup.
fn plain(text: &str) -> String {
   text.replace('<', "<\u{200B}")
}

fn colored(color: &str, text: &str) -> String {
   format!("<color=#{color}><b>{}</b></color>", plain(text))
}

/// The first text `query` answers with.
async fn read(query: String) -> Option<String> {
   let rows = sql(query, Vec::new()).await.ok()?;
   match rows.rows.into_iter().next()?.into_iter().next()? {
      Cell::Text(text) if !text.is_empty() => Some(text),
      _ => None,
   }
}

/// A channel's name, or for a group DM without one its other members' names.
async fn channel_name(id: u64) -> Option<String> {
   read(format!(
      "SELECT coalesce(nullif(json_extract(CAST(c.v AS TEXT), '$.name'), ''), (SELECT \
       group_concat(coalesce(json_extract(CAST(u.v AS TEXT), '$.global_name'), \
       json_extract(CAST(u.v AS TEXT), '$.username')), ', ') FROM json_each(CAST(c.v AS TEXT), \
       '$.recipient_ids') AS other JOIN users u ON u.k = printf('%020d', other.value))) FROM \
       channels c WHERE c.k LIKE '%{id:020}'"
   ))
   .await
}

async fn guild_name(id: u64) -> Option<String> {
   read(format!(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name') FROM guilds WHERE k LIKE \
       '%{id:020}'"
   ))
   .await
}

/// `content` with its mentions, channels and emoji as Discord shows them.
async fn readable(content: &str, message: &Value) -> String {
   let mut shown = String::new();
   let mut rest = content;
   while let Some(at) = rest.find('<') {
      shown.push_str(&rest[..at]);
      rest = &rest[at..];
      let Some(end) = rest.find('>') else {
         break;
      };
      let inside = &rest[1..end];
      if let Some(marked) = marked(inside, message).await {
         shown.push_str(&marked);
         rest = &rest[end + 1..];
      } else {
         shown.push_str("<\u{200B}");
         rest = &rest[1..];
      }
   }
   shown.push_str(&plain(rest));
   shown
}

/// What the `inside` of one `<…>` stands for.
async fn marked(inside: &str, message: &Value) -> Option<String> {
   let id = |text: &str| text.parse::<u64>().ok();
   if inside.strip_prefix("@&").and_then(id).is_some() {
      return Some(colored(MENTION, "@role"));
   }
   if let Some(user) = inside
      .strip_prefix("@!")
      .or_else(|| inside.strip_prefix('@'))
      .and_then(id)
   {
      let user = user.to_string();
      let known = items(message, "mentions")
         .iter()
         .find(|person| text(person, "id").as_ref() == Some(&user))
         .map(name);
      return Some(colored(
         MENTION,
         &format!("@{}", known.unwrap_or_else(|| "someone".to_owned())),
      ));
   }
   if let Some(channel) = inside.strip_prefix('#').and_then(id) {
      let name = channel_name(channel).await;
      return Some(colored(
         CHANNEL,
         &format!("#{}", name.unwrap_or_else(|| "channel".to_owned())),
      ));
   }
   let mut emoji = inside.strip_prefix('a').unwrap_or(inside).split(':');
   match (emoji.next(), emoji.next(), emoji.next().and_then(id), emoji.next()) {
      (Some(""), Some(name), Some(_), None) => Some(format!(":{name}:")),
      _ => None,
   }
}

async fn content(message: &Value) -> String {
   let written = text(message, "content").unwrap_or_default();
   let mut parts = Vec::new();
   if !written.is_empty() {
      parts.push(readable(&written, message).await);
   }
   for sticker in items(message, "sticker_items") {
      parts.push(format!(
         "[sticker: {}]",
         plain(&text(&sticker, "name").unwrap_or_default())
      ));
   }
   for file in items(message, "attachments") {
      let kind = text(&file, "content_type")
         .filter(|kind| kind.starts_with("image/"))
         .map_or("file", |_| "image");
      parts.push(format!(
         "[{kind}: {}]",
         plain(&text(&file, "filename").unwrap_or_default())
      ));
   }
   if written.is_empty() && !items(message, "embeds").is_empty() {
      parts.push("[embed]".to_owned());
   }
   if !items(message, "message_snapshots").is_empty() {
      parts.push("[forwarded message]".to_owned());
   }
   if parts.is_empty() {
      parts.push("[message]".to_owned());
   }
   parts.join(" ")
}

async fn picture(author: &Value) -> Option<Vec<u8>> {
   let id = text(author, "id")?.parse::<u64>().ok()?;
   let url = match text(author, "avatar") {
      Some(hash) => format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size=128"),
      None => {
         format!(
            "https://cdn.discordapp.com/embed/avatars/{}.png",
            (id >> 22) % 6
         )
      },
   };
   if let Some(kept) = PICTURES.with_borrow(|kept| {
      kept
         .iter()
         .find(|(from, _)| *from == url)
         .map(|(_, picture)| picture.clone())
   }) {
      return Some(kept);
   }
   let response = fetch(Request {
      method:  Method::Get,
      url:     url.clone(),
      headers: Vec::new(),
      body:    None,
   })
   .await
   .ok()
   .filter(|response| response.status == 200)?;
   PICTURES.with_borrow_mut(|kept| {
      if kept.len() == PICTURES_KEPT {
         kept.remove(0);
      }
      kept.push((url, response.body.clone()));
   });
   Some(response.body)
}

async fn show(
   options: &Options,
   title: String,
   content: String,
   picture: Option<Vec<u8>>,
) -> Result<(), String> {
   // Three steps, each a hundred characters.
   let steps = (content.chars().count().saturating_sub(1) / 100).min(3) as f32;
   let content = match content.char_indices().nth(LONGEST) {
      // A cut inside markup would show it.
      Some((cut, _)) => {
         let kept = &content[..cut];
         let kept = match (kept.rfind("<color="), kept.rfind("</color>")) {
            (Some(open), close) if close.is_none_or(|close| close < open) => &kept[..open],
            _ => kept,
         };
         format!("{kept}…")
      },
      None => content,
   };
   notify_overlay(
      OverlayNotice {
         title,
         content,
         picture,
         seconds: options.seconds as f32 + if options.longer { steps } else { 0.0 },
         height: 100.0 + 50.0 * steps,
         opacity: options.opacity as f32 / 100.0,
         volume: options.volume as f32 / 100.0,
         sound: match options.sound {
            Sound::Default => "default",
            Sound::Warning => "warning",
            Sound::Error => "error",
            Sound::Silent => "",
         }
         .to_owned(),
      },
      options.udp,
   )
   .await
}

/// Shows `title`, quietly skipping it while no overlay runs.
async fn forward(
   options: &Options,
   title: String,
   content: String,
   picture: Option<Vec<u8>>,
) {
   if let Err(err) = show(options, title, content, picture).await {
      write(Level::Debug, &format!("no overlay took a notification: {err}"));
   }
}

async fn message(payload: &Payload) {
   let (Some(id), Some(channel), me) = (payload.id(), payload.channel(), current_user()) else {
      return;
   };
   if me.is_some() && payload.author() == me {
      return;
   }
   let options = Options::load();
   let guild = payload.guild();
   let message = payload.json();
   let kind = message
      .get("channel_type")
      .and_then(|kind| kind.unsigned())
      .unwrap_or(DM);
   let wanted = match (guild, kind) {
      (Some(_), _) => options.servers,
      (None, GROUP_DM) => options.groups,
      (None, _) => options.dms,
   };
   let Some(author) = message.get("author") else {
      return;
   };
   if !wanted || (is(&author, "bot") && !options.bots) {
      return;
   }

   sleep(DECIDED_MS).await;
   if message_alerted(id) != Some(true) {
      return;
   }

   let mut title = name(&author);
   match (guild, kind) {
      (Some(guild), _) => {
         let channel = channel_name(channel).await;
         let guild = guild_name(guild).await;
         let place = [channel.map(|name| format!("#{name}")), guild]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
         if !place.is_empty() {
            title = format!("{title} ({place})");
         }
      },
      (None, GROUP_DM) => {
         let group = channel_name(channel).await;
         title = format!("{title} ({})", group.as_deref().unwrap_or("group DM"));
      },
      _ => {},
   }
   let content = content(&message).await;
   let picture = picture(&author).await;
   forward(&options, plain(&title), content, picture).await;
}

async fn call(payload: &Payload) {
   let json = payload.json();
   let Some(channel) = text(&json, "channel_id").and_then(|id| id.parse::<u64>().ok()) else {
      return;
   };
   let me = current_user().map(|me| me.to_string());
   let rings = me.is_some()
      && items(&json, "ringing")
         .iter()
         .any(|user| user.text().or_else(|| user.unsigned().map(|id| id.to_string())) == me);
   let started = RINGING.with_borrow_mut(|ringing| {
      if rings {
         ringing.insert(channel)
      } else {
         ringing.remove(&channel);
         false
      }
   });
   let options = Options::load();
   if !started || !options.calls {
      return;
   }
   let caller = channel_name(channel)
      .await
      .unwrap_or_else(|| "Someone".to_owned());
   forward(
      &options,
      "Incoming call".to_owned(),
      format!("{} is calling you", plain(&caller)),
      None,
   )
   .await;
}

struct XsOverlay;

#[sunbird_sdk::plugin(
   platform: ["windows-x86_64", "linux-x86_64"],
   settings: Options,
   grants: [gateway, discord_read, http],
   description: "Shows Discord's notifications in VR through XSOverlay",
   version: "1.0.0",
   min_sunbird: "2026.12.19.2012",
   author: "Lumince",
   tags: Hook,
   enabled: false,
)]
impl Plugin for XsOverlay {
   async fn init() -> Result<(), String> {
      let mut page = Options::specs().to_vec();
      page.push(Field {
         key:         TEST.to_owned(),
         title:       "Send a test notification".to_owned(),
         description: Some("Works while XSOverlay is running".to_owned()),
         kind:        FieldKind::Basic(Kind::Button(None)),
      });
      define_page(&page);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      HOOKS.set(vec![
         subscribe(Hook::Message.into(), Event::MessageCreate.name(), all)?,
         subscribe(Hook::Call.into(), Event::CallCreate.name(), all)?,
         subscribe(Hook::Call.into(), CALL_UPDATE, all)?,
         subscribe(Hook::CallEnd.into(), Event::CallDelete.name(), all)?,
      ]);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Message => message(payload).await,
         Hook::Call => call(payload).await,
         Hook::CallEnd => {
            if let Some(channel) =
               text(&payload.json(), "channel_id").and_then(|id| id.parse::<u64>().ok())
            {
               RINGING.with_borrow_mut(|ringing| ringing.remove(&channel));
            }
         },
      }
   }

   async fn setting_pressed(key: String) {
      if key != TEST {
         return;
      }
      let sent = show(
         &Options::load(),
         "Sunbird".to_owned(),
         "Discord's notifications show up here".to_owned(),
         None,
      )
      .await;
      match sent {
         Ok(()) => toast("Sent a test notification"),
         Err(err) => toast(&format!("XSOverlay didn't take it: {err}")),
      }
   }
}
