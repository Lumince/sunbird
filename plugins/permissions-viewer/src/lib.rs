use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::sunbird::plugin::ui_handler::Event;
use sunbird::plugin::{
   host::{
      Platform,
      defer,
      now,
      running_on,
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
      Button,
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      Image,
      MenuSide,
      MenuTarget,
      MessageAction,
      Mounted,
      Node,
      Piece,
      Rendered,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      add_menu_action,
      add_profile_section,
      copy,
      current_place,
      discord_texts,
      open_dialog,
      open_image,
      toast,
   },
};
use sunbird_sdk::MenuRow;

const PAGE_TAG: u32 = 0;
const SECTION_TAG: u32 = 2;
/// The list's rows are tagged `ENTRY + ` their index.
const ENTRY: u32 = 16;
/// Info buttons are tagged `INFO + ` their permission's index.
const INFO: u32 = 1 << 16;
/// Rows of an entry's menu are tagged `MENU + ` four times its index, plus a
/// `MenuItem`.
const MENU: u32 = 1 << 20;
// Discord's own permission editor marks in the box Vencord's viewer draws, a
// 1px border in Discord's `background-mod-strong` around the 24px mark.
// Desktop tints an SVG with its fill, and phones show it as an image.
const ALLOWED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="26" height="26" viewBox="0 0 26 26"><rect fill="none" stroke="#97979f" stroke-opacity=".2" x=".5" y=".5" width="25" height="25"/><path transform="translate(1 1)" fill="#23a55a" d="M8.99991 16.17L4.82991 12L3.40991 13.41L8.99991 19L20.9999 7.00003L19.5899 5.59003L8.99991 16.17Z"/></svg>"##;
const DENIED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="26" height="26" viewBox="0 0 26 26"><rect fill="none" stroke="#97979f" stroke-opacity=".2" x=".5" y=".5" width="25" height="25"/><path transform="translate(1 1)" fill="#f23f43" d="M18.4 4L12 10.4L5.6 4L4 5.6L10.4 12L4 18.4L5.6 20L12 13.6L18.4 20L20 18.4L13.6 12L20 5.6L18.4 4Z"/></svg>"##;

const EVERYONE: &str = "@everyone";
const ADMINISTRATOR: u32 = 3;
const VIEW_CHANNEL: u32 = 10;
const READ_MESSAGE_HISTORY: u32 = 16;
const THREADS: [u32; 3] = [10, 11, 12];
/// How tall Vencord's lists are at most, and how wide the one on the left.
const HEIGHT: u32 = 760;
const LIST_WIDTH: u32 = 200;
/// How many of a role's members its menu names.
const NAMED: usize = 8;

/// Every permission by its bit, in Discord's order, with the name Discord gives
/// it, and the key and English of Discord's own description.
const PERMISSIONS: [(u32, &str, &str, &str); 52] = [
   (
      0,
      "Create invite",
      "ROLE_PERMISSIONS_CREATE_INSTANT_INVITE_DESCRIPTION",
      "Allows members to invite new people to this server.",
   ),
   (
      1,
      "Kick, approve, and reject members",
      "ROLE_PERMISSIONS_KICK_MEMBERS_AND_REVIEW_APPLICATION_DESCRIPTION",
      "Kick will remove other members from this server. Kicked members will be able to rejoin if \
       they have another invite. If the server enables Member Requirements, this permission \
       enables the ability to approve or reject members who request to join.",
   ),
   (
      2,
      "Ban members",
      "ROLE_PERMISSIONS_BAN_MEMBERS_DESCRIPTION",
      "Allows members to permanently ban and delete the message history of other members from \
       this server.",
   ),
   (
      3,
      "Administrator",
      "ROLE_PERMISSIONS_ADMINISTRATOR_DESCRIPTION",
      "Members with this permission will have every permission and will also bypass all channel \
       specific permissions or restrictions (for example, these members would get access to all \
       private channels). **This is a dangerous permission to grant**.",
   ),
   (
      4,
      "Manage channels",
      "ROLE_PERMISSIONS_MANAGE_CHANNELS_DESCRIPTION",
      "Allows members to create, edit, or delete channels.",
   ),
   (
      5,
      "Manage server",
      "ROLE_PERMISSIONS_MANAGE_SERVER_DESCRIPTION",
      "Allow members to change this server's name, switch regions, view all invites, add apps to \
       this server and create and update AutoMod rules.",
   ),
   (
      26,
      "Change nickname",
      "ROLE_PERMISSIONS_CHANGE_NICKNAME_DESCRIPTION",
      "Allows members to change their own nickname, a custom name for just this server.",
   ),
   (
      27,
      "Manage nicknames",
      "ROLE_PERMISSIONS_MANAGE_NICKNAMES_DESCRIPTION",
      "Allows members to change the nicknames of other members.",
   ),
   (
      28,
      "Manage roles",
      "ROLE_PERMISSIONS_MANAGE_ROLES_DESCRIPTION",
      "Allows members to create new roles and edit or delete roles lower than their highest role. \
       Also allows members to change permissions of individual channels that they have access to.",
   ),
   (
      29,
      "Manage webhooks",
      "ROLE_PERMISSIONS_MANAGE_WEBHOOKS_DESCRIPTION",
      "Allows members to create, edit, or delete webhooks, which can post messages from other \
       apps or sites into this server.",
   ),
   (
      30,
      "Manage expressions",
      "ROLE_PERMISSIONS_MANAGE_EXPRESSIONS_DESCRIPTION",
      "Allows members to edit or remove custom emoji, stickers, and sounds in this server.",
   ),
   (
      43,
      "Create expressions",
      "ROLE_PERMISSIONS_CREATE_EXPRESSIONS_DESCRIPTION",
      "Allows members to add custom emoji, stickers, and sounds in this server.",
   ),
   (
      7,
      "View audit log",
      "ROLE_PERMISSIONS_VIEW_AUDIT_LOG_DESCRIPTION",
      "Allows members to view a record of who made which changes in this server.",
   ),
   (
      10,
      "View channels",
      "ROLE_PERMISSIONS_VIEW_CHANNEL_DESCRIPTION",
      "Allows members to view channels by default (excluding private channels).",
   ),
   (
      19,
      "View server insights",
      "ROLE_PERMISSIONS_VIEW_GUILD_ANALYTICS_DESCRIPTION",
      "Allows members to view Server Insights, which shows data on community growth, engagement, \
       and more. This will allow them to see certain data about channel activity, even for \
       channels they cannot access.",
   ),
   (
      41,
      "View server subscription insights",
      "ROLE_PERMISSIONS_VIEW_CREATOR_MONETIZATION_ANALYTICS_DESCRIPTION",
      "Allows members to view Server Subscription Insights, which shows data on revenue, \
       subscribers, and free trials.",
   ),
   (
      40,
      "Timeout members",
      "ROLE_PERMISSIONS_MODERATE_MEMBER_DESCRIPTION",
      "When you put a user in timeout they will not be able to send messages in chat, reply \
       within threads, react to messages, or speak in voice or Stage channels.",
   ),
   (
      11,
      "Send messages",
      "ROLE_PERMISSIONS_SEND_MESSAGES_WITH_FORUMS_DESCRIPTION",
      "Allow members to send messages in text channels and create posts in forum channels.",
   ),
   (
      12,
      "Send text-to-speech messages",
      "ROLE_PERMISSIONS_SEND_TTS_MESSAGES_DESCRIPTION",
      "Allows members to send text-to-speech messages by starting a message with /tts. These \
       messages can be heard by anyone focused on the channel.",
   ),
   (
      13,
      "Manage messages",
      "ROLE_PERMISSIONS_MANAGE_MESSAGES_DESCRIPTION",
      "Allows members to delete or remove embeds from messages by other members.",
   ),
   (
      51,
      "Pin messages",
      "ROLE_PERMISSIONS_PIN_MESSAGES_DESCRIPTION",
      "Allows members to pin or unpin any message.",
   ),
   (
      14,
      "Embed links",
      "ROLE_PERMISSIONS_EMBED_LINKS_DESCRIPTION",
      "Allows links that members share to show embedded content in text channels.",
   ),
   (
      15,
      "Attach files",
      "ROLE_PERMISSIONS_ATTACH_FILES_DESCRIPTION",
      "Allows members to upload files or media in text channels.",
   ),
   (
      16,
      "Read message history",
      "ROLE_PERMISSIONS_READ_MESSAGE_HISTORY_DESCRIPTION",
      "Allows members to read previous messages sent in channels. If this permission is disabled, \
       members only see messages sent when they are online. This does not fully apply to threads \
       and forum posts.",
   ),
   (
      17,
      "Mention @everyone, @here, and all roles",
      "ROLE_PERMISSIONS_MENTION_EVERYONE_DESCRIPTION",
      "Allows members to use @everyone (everyone in the server) or @here (only online members in \
       that channel). They can also @mention all roles, even if the role’s “Allow anyone to \
       mention this role” permission is disabled.",
   ),
   (
      18,
      "Use external emojis",
      "ROLE_PERMISSIONS_USE_EXTERNAL_EMOJIS_DESCRIPTION",
      "Allows members to use emoji from other servers, if they’re a Discord Nitro member.",
   ),
   (
      6,
      "Add reactions",
      "ROLE_PERMISSIONS_ADD_REACTIONS_DESCRIPTION",
      "Allows members to add new emoji reactions to a message. If this permission is disabled, \
       members can still react using any existing reactions on a message.",
   ),
   (
      31,
      "Use application commands",
      "ROLE_PERMISSIONS_USE_APPLICATION_COMMANDS_GUILD_DESCRIPTION",
      "Allows members to use commands from applications, including slash commands and context \
       menu commands.",
   ),
   (
      34,
      "Manage threads",
      "ROLE_PERMISSIONS_MANAGE_THREADS_AND_FORUMS_DESCRIPTION",
      "Allows members to rename, delete, close, and turn on slow mode for threads and posts. They \
       can also view private threads.",
   ),
   (
      35,
      "Create public threads",
      "ROLE_PERMISSIONS_CREATE_PUBLIC_THREADS_DESCRIPTION",
      "Allow members to create threads that everyone in a channel can view.",
   ),
   (
      36,
      "Create private threads",
      "ROLE_PERMISSIONS_CREATE_PRIVATE_THREADS_DESCRIPTION",
      "Allow members to create invite-only threads.",
   ),
   (
      37,
      "Use external stickers",
      "ROLE_PERMISSIONS_USE_EXTERNAL_STICKERS_DESCRIPTION",
      "Allows members to use stickers from other servers, if they’re a Discord Nitro member.",
   ),
   (
      38,
      "Send messages in threads",
      "ROLE_PERMISSIONS_SEND_MESSAGES_IN_THREADS_AND_FORUM_POSTS_DESCRIPTION",
      "Allow members to send messages in threads and in posts on forum channels.",
   ),
   (
      46,
      "Send voice messages",
      "ROLE_PERMISSIONS_SEND_VOICE_MESSAGE_GUILD_DESCRIPTION",
      "Allows members to send voice messages.",
   ),
   (
      49,
      "Create polls",
      "ROLE_PERMISSIONS_SEND_POLLS_DESCRIPTION_GUILD",
      "Allows members to create polls.",
   ),
   (
      52,
      "Bypass slowmode",
      "ROLE_PERMISSIONS_BYPASS_SLOWMODE_DESCRIPTION",
      "Allows members to send messages without being affected by slowmode.",
   ),
   (
      50,
      "Use external apps",
      "ROLE_PERMISSIONS_USE_EXTERNAL_APPS_GUILD_DESCRIPTION",
      "Allows apps that members have added to their account to post messages. When disabled, the \
       messages will be private.",
   ),
   (
      20,
      "Connect",
      "ROLE_PERMISSIONS_CONNECT_DESCRIPTION",
      "Allows members to join voice channels and hear others.",
   ),
   (
      21,
      "Speak",
      "ROLE_PERMISSIONS_SPEAK_DESCRIPTION",
      "Allows members to talk in voice channels. If this permission is disabled, members are \
       default muted until somebody with the “Mute Members” permission un-mutes them.",
   ),
   (
      22,
      "Mute members",
      "ROLE_PERMISSIONS_MUTE_MEMBERS_DESCRIPTION",
      "Allows members to mute other members in voice channels for everyone.",
   ),
   (
      23,
      "Deafen members",
      "ROLE_PERMISSIONS_DEAFEN_MEMBERS_DESCRIPTION",
      "Allows members to deafen other members in voice channels, which means they won’t be able \
       to speak or hear others.",
   ),
   (
      24,
      "Move members",
      "ROLE_PERMISSIONS_MOVE_MEMBERS_DESCRIPTION",
      "Allows members to disconnect or move other members between voice channels that the member \
       with this permission has access to.",
   ),
   (
      25,
      "Use voice activity",
      "ROLE_PERMISSIONS_USE_VAD_DESCRIPTION",
      "Allows members to speak in voice channels by simply talking. If this permission is \
       disabled, members are required to use Push-to-talk. Good for controlling background noise \
       or noisy members.",
   ),
   (
      8,
      "Priority speaker",
      "ROLE_PERMISSIONS_PRIORITY_SPEAKER_DESCRIPTION",
      "Allows members to be more easily heard in voice channels. When activated, the volume of \
       others without this permission will be automatically lowered.",
   ),
   (
      9,
      "Video",
      "ROLE_PERMISSIONS_STREAM_DESCRIPTION",
      "Allows members to share their video, screen share, or stream a game in this server.",
   ),
   (
      39,
      "Use activities",
      "ROLE_PERMISSIONS_USE_EMBEDDED_ACTIVITIES_DESCRIPTION",
      "Allows members to use Activities.",
   ),
   (
      42,
      "Use soundboard",
      "ROLE_PERMISSIONS_USE_SOUNDBOARD_DESCRIPTION",
      "Allows members to send sounds from server soundboard.",
   ),
   (
      45,
      "Use external sounds",
      "ROLE_PERMISSIONS_USE_EXTERNAL_SOUNDS_DESCRIPTION",
      "Allows members to use sounds from other servers, if they're a Discord Nitro member.",
   ),
   (
      48,
      "Set voice channel status",
      "VOICE_CHANNEL_STATUS_PERMISSION_DESCRIPTION",
      "Allows members to create and edit voice channel status.",
   ),
   (
      32,
      "Request to speak",
      "ROLE_PERMISSIONS_REQUEST_TO_SPEAK_DESCRIPTION",
      "Allow requests to speak in Stage channels. Stage moderators manually approve or deny each \
       request.",
   ),
   (
      33,
      "Manage events",
      "ROLE_PERMISSIONS_MANAGE_EVENTS_DESCRIPTION",
      "Allows members to edit and cancel events.",
   ),
   (
      44,
      "Create events",
      "ROLE_PERMISSIONS_CREATE_EVENTS_DESCRIPTION",
      "Allows members to create events.",
   ),
];

fn known_bit(bit: u32) -> bool {
   PERMISSIONS.iter().any(|(known, ..)| *known == bit)
}

#[derive(Clone, Default)]
struct Role {
   id:          u64,
   name:        String,
   position:    u32,
   permissions: u64,
   /// 0xRRGGBB, unless the role keeps the default color.
   color:       Option<u32>,
   /// Its image, or an emoji.
   icon:        Option<RoleIcon>,
}

#[derive(Clone)]
enum RoleIcon {
   /// Its address, without a size.
   Image(String),
   Emoji(String),
}

#[derive(Default)]
struct Granted {
   value:  u64,
   source: HashMap<u32, String>,
   denied: HashMap<u32, String>,
}

#[derive(Default)]
struct Permissions {
   roles:     Vec<Role>,
   all:       Option<String>,
   server:    Granted,
   channel:   Option<Granted>,
   timed_out: bool,
}

#[derive(Default, sunbird_sdk::FromJson)]
struct Channel {
   r#type:    Option<u32>,
   parent_id: Option<u64>,
}

fn bits_of(value: u64) -> Vec<u32> {
   (0..64).filter(|bit| value & (1 << bit) != 0).collect()
}

fn known(value: u64) -> Vec<u32> {
   bits_of(value)
      .into_iter()
      .filter(|bit| known_bit(*bit))
      .collect()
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

async fn row_value(table: &str, key: &str) -> Result<Option<Value>, String> {
   let rows = sql(
      format!("SELECT CAST(v AS TEXT) AS v FROM {table} WHERE k = ? LIMIT 1"),
      vec![key.to_owned()],
   )
   .await?;
   let Some(text) = parse_cell_text(&rows, "v") else {
      return Ok(None);
   };
   Ok(Some(Value::parse(&text).ok_or("a store row is not JSON")?))
}

fn big(value: &Value) -> u64 {
   value.unsigned().unwrap_or(0)
}

fn big_optional(value: Option<Value>) -> u64 {
   value.as_ref().map(big).unwrap_or(0)
}

fn unpad(key: &str) -> u64 {
   key.trim_start_matches('0').parse().unwrap_or(0)
}

fn pad(id: u64) -> String {
   format!("{id:020}")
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
   let millis = text.get(19..).and_then(|rest| rest.strip_prefix('.')).map_or(0, |fraction| {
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
      day + (153 * months + 2) / 5 + 365 * years + years / 4 - years / 100 + years / 400 - 32045;
   Some(julian - 2_440_588)
}

/// The server's roles, highest first, with @everyone last.
fn guild_roles(guild: &Value) -> Vec<Role> {
   let list = match guild.get("roles") {
      Some(value) if value.kind() == Kind::Array => value.items(),
      Some(value) if value.kind() == Kind::Object => {
         value
            .entries()
            .into_iter()
            .map(|(_, value)| value)
            .collect()
      },
      _ => Vec::new(),
   };
   let mut roles = list
      .iter()
      .filter_map(|item| {
         let id = big(&item.get("id")?);
         let text = |key: &str| {
            item
               .get(key)
               .and_then(|value| value.text())
               .filter(|text| !text.is_empty())
         };
         let number = |key: &str| {
            item
               .get(key)
               .and_then(|value| value.unsigned())
               .and_then(|value| u32::try_from(value).ok())
               .unwrap_or(0)
         };
         let image = |hash| format!("https://cdn.discordapp.com/role-icons/{id}/{hash}.png");
         Some(Role {
            id,
            name: text("name").unwrap_or_default(),
            position: number("position"),
            permissions: big(&item.get("permissions")?),
            color: Some(number("color")).filter(|color| *color != 0),
            icon: text("icon")
               .map(|hash| RoleIcon::Image(image(hash)))
               .or_else(|| text("unicode_emoji").map(RoleIcon::Emoji)),
         })
      })
      .collect::<Vec<_>>();
   // Roles in the same place go by age, as Discord lists them.
   roles.sort_by_key(|role| (std::cmp::Reverse(role.position), role.id));
   roles
}

fn owner_of(guild: &Value) -> Option<u64> {
   guild
      .get("properties")
      .and_then(|properties| properties.get("owner_id"))
      .or_else(|| guild.get("owner_id"))
      .map(|owner| big(&owner))
      .filter(|owner| *owner != 0)
}

fn compute(
   guild_id: u64,
   user_id: u64,
   guild: &Value,
   member: &Value,
   overwrites: Option<&[Value]>,
   now_ms: u64,
) -> Permissions {
   let all_roles = guild_roles(guild);
   let everyone = all_roles.iter().find(|role| role.id == guild_id).cloned();

   let member_role_ids: HashSet<u64> = member
      .get("roles")
      .filter(|roles| roles.kind() == Kind::Array)
      .map(|roles| roles.items().iter().map(big).collect())
      .unwrap_or_default();

   let mut roles: Vec<Role> = member_role_ids
      .into_iter()
      .filter(|id| *id != guild_id)
      .filter_map(|id| all_roles.iter().find(|role| role.id == id).cloned())
      .collect();
   roles.sort_by_key(|role| std::cmp::Reverse(role.position));

   let mut server = Granted::default();
   if let Some(everyone) = &everyone {
      for bit in bits_of(everyone.permissions & !server.value) {
         server.source.insert(bit, EVERYONE.to_owned());
      }
      server.value |= everyone.permissions;
   }
   for role in &roles {
      for bit in bits_of(role.permissions & !server.value) {
         server.source.insert(bit, role.name.clone());
      }
      server.value |= role.permissions;
   }

   let mut all = None;
   if owner_of(guild) == Some(user_id) {
      all = Some("Server owner".to_owned());
   } else if server.value & (1 << ADMINISTRATOR) != 0 {
      let source = server
         .source
         .get(&ADMINISTRATOR)
         .cloned()
         .unwrap_or_else(|| EVERYONE.to_owned());
      all = Some(format!("Administrator (via {source})"));
   }

   let timed_out = member
      .get("communication_disabled_until")
      .and_then(|until| until.text())
      .and_then(|until| iso_millis(&until))
      .is_some_and(|until| until > now_ms);

   if let Some(all) = all {
      return Permissions {
         roles,
         all: Some(all),
         server,
         channel: None,
         timed_out: false,
      };
   }

   let mut channel = overwrites.map(|overwrites| {
      let mut out = Granted {
         value:  server.value,
         source: server.source.clone(),
         denied: HashMap::new(),
      };
      let step = |out: &mut Granted, allow: u64, deny: u64, label: &dyn Fn(u32) -> String| {
         let before = out.value;
         let after = (before & !deny) | allow;
         for bit in bits_of(before & !after) {
            out.denied.insert(bit, label(bit));
            out.source.remove(&bit);
         }
         for bit in bits_of(after & !before) {
            out.source.insert(bit, label(bit));
            out.denied.remove(&bit);
         }
         out.value = after;
      };

      if let Some(everyone) = overwrites
         .iter()
         .find(|o| big_optional(o.get("id")) == guild_id)
      {
         let allow = big_optional(everyone.get("allow"));
         let deny = big_optional(everyone.get("deny"));
         step(&mut out, allow, deny, &|_| {
            format!("overwrite for {EVERYONE}")
         });
      }

      let mut allow = 0;
      let mut deny = 0;
      let mut allowed_by = HashMap::new();
      let mut denied_by = HashMap::new();
      for role in &roles {
         if let Some(o) = overwrites.iter().find(|o| {
            o.get("type").and_then(|ty| ty.unsigned()) == Some(0)
               && big_optional(o.get("id")) == role.id
         }) {
            let role_allow = big_optional(o.get("allow"));
            let role_deny = big_optional(o.get("deny"));
            for bit in bits_of(role_allow) {
               allowed_by.entry(bit).or_insert_with(|| role.name.clone());
            }
            for bit in bits_of(role_deny) {
               denied_by.entry(bit).or_insert_with(|| role.name.clone());
            }
            allow |= role_allow;
            deny |= role_deny;
         }
      }
      step(&mut out, allow, deny, &|bit| {
         format!(
            "overwrite for {}",
            allowed_by
               .get(&bit)
               .cloned()
               .or_else(|| denied_by.get(&bit).cloned())
               .unwrap_or_else(|| EVERYONE.to_owned())
         )
      });

      if let Some(member_overwrite) = overwrites.iter().find(|o| {
         o.get("type").and_then(|ty| ty.unsigned()) == Some(1)
            && big_optional(o.get("id")) == user_id
      }) {
         step(
            &mut out,
            big_optional(member_overwrite.get("allow")),
            big_optional(member_overwrite.get("deny")),
            &|_| "overwrite for this member".to_owned(),
         );
      }

      if out.value & (1 << VIEW_CHANNEL) == 0 {
         return Granted {
            value:  0,
            source: HashMap::new(),
            denied: HashMap::from([(
               VIEW_CHANNEL,
               out.denied
                  .get(&VIEW_CHANNEL)
                  .cloned()
                  .unwrap_or_else(|| "not granted".to_owned()),
            )]),
         };
      }
      out
   });

   if timed_out {
      timeout(&mut server);
      if let Some(channel) = channel.as_mut() {
         timeout(channel);
      }
   }
   Permissions {
      roles,
      all,
      server,
      channel,
      timed_out,
   }
}

fn timeout(granted: &mut Granted) {
   granted.value &= (1 << VIEW_CHANNEL) | (1 << READ_MESSAGE_HISTORY);
   granted
      .source
      .retain(|bit, _| granted.value & (1 << bit) != 0);
}

/// What an entry of the list on the left allows.
enum Rule {
   /// What the role grants by itself.
   Grants(u64),
   /// What a channel's overwrite changes, leaving out the rest.
   Overwrite { allow: u64, deny: u64 },
   /// Everything a member ends up with, and why.
   Total(Box<Permissions>),
}

enum Who {
   Role(Role),
   Member {
      id:     u64,
      name:   String,
      avatar: String,
   },
   Owner,
   Total,
}

struct Entry {
   who:  Who,
   rule: Rule,
}

impl Entry {
   fn role(role: Role) -> Self {
      Self {
         rule: Rule::Grants(role.permissions),
         who:  Who::Role(role),
      }
   }

   fn name(&self) -> &str {
      match &self.who {
         Who::Role(role) => &role.name,
         Who::Member { name, .. } => name,
         Who::Owner => "@owner",
         Who::Total => "All permissions",
      }
   }

   const fn id(&self) -> Option<u64> {
      match &self.who {
         Who::Role(role) => Some(role.id),
         Who::Member { id, .. } => Some(*id),
         Who::Owner | Who::Total => None,
      }
   }

   /// The entry's row in the list: a dot in the role's color or the member's
   /// avatar, the role's icon, then the name.
   fn row(&self) -> Result<Node, UiError> {
      /// The gray of a role with no color.
      const PLAIN: u32 = 0x99_AA_B5;
      let row = Node::create(0, &Component::Row(stack(Space::Sm, Align::Center)))?;
      let phone = matches!(running_on(), Platform::Android | Platform::Ios);
      let dot = |color: u32| {
         // Phones draw every icon 20px wide.
         let (size, at) = if phone { (20, -4) } else { (12, 0) };
         let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="{at} {at} {size} {size}"><circle fill="#{color:06x}" cx="6" cy="6" r="6"/></svg>"##
         );
         Node::create(0, &Component::Icon(Icon::Svg(svg)))
      };
      match &self.who {
         Who::Role(role) => {
            row.insert(&dot(role.color.unwrap_or(PLAIN))?, None);
            if let Some(icon) = role_icon(role)? {
               row.insert(&icon, None);
            }
         },
         Who::Member { avatar, .. } => row.insert(&image(avatar)?, None),
         Who::Owner => row.insert(&dot(PLAIN)?, None),
         Who::Total => {},
      }
      let mut name = self.name().to_owned();
      // Phones keep the list as wide as its longest name, and Vencord cuts
      // the ones that don't fit too.
      if phone && let Some((cut, _)) = name.char_indices().nth(14) {
         name.truncate(cut);
         name.push('…');
      }
      row.insert(&text(&name, TextStyle::Body)?, None);
      if matches!(self.who, Who::Owner) {
         let crown = Node::create(0, &Component::Icon(Icon::Mana("Crown".to_owned())))?;
         row.insert(&crown, None);
      }
      Ok(row)
   }

   /// The permissions the right side lists.
   fn lines(&self) -> Vec<Line> {
      PERMISSIONS
         .iter()
         .filter_map(|&(bit, name, _, about)| {
            let has = |value: u64| value & (1 << bit) != 0;
            let (on, why) = match &self.rule {
               Rule::Grants(value) => (has(*value), None),
               Rule::Overwrite { allow, .. } if has(*allow) => (true, None),
               Rule::Overwrite { deny, .. } if has(*deny) => (false, None),
               Rule::Overwrite { .. } => return None,
               Rule::Total(total) => total.line(bit),
            };
            // A tooltip is plain text, which Discord's markdown has no place
            // in.
            let about = DESCRIPTIONS
               .with_borrow(|known| known.get(&bit).cloned())
               .unwrap_or_else(|| about.to_owned())
               .replace("**", "");
            Some(Line {
               name,
               on,
               about: why.map_or_else(|| about.clone(), |why| format!("{about} {why}.")),
            })
         })
         .collect()
   }
}

impl Permissions {
   /// Whether the member has permission `bit`, and what decided it.
   fn line(&self, bit: u32) -> (bool, Option<String>) {
      if let Some(all) = &self.all {
         return (true, Some(all.clone()));
      }
      let granted = self.channel.as_ref().unwrap_or(&self.server);
      if granted.value & (1 << bit) == 0 {
         let why = granted
            .denied
            .get(&bit)
            .map(|why| format!("Denied by {why}"));
         let why = why.or_else(|| self.timed_out.then(|| "They are timed out".to_owned()));
         return (false, why);
      }
      (
         true,
         granted
            .source
            .get(&bit)
            .map(|source| format!("From {source}")),
      )
   }
}

/// One permission on the page.
struct Line {
   name:  &'static str,
   on:    bool,
   about: String,
}

/// What a right click on an entry offers, as Vencord's role menu does.
#[derive(Clone, Copy)]
enum MenuItem {
   Color,
   Id,
   Icon,
   Members,
}

impl Entry {
   fn menu(&self) -> &'static [(MenuItem, &'static str, &'static str)] {
      const COLOR: (MenuItem, &str, &str) = (MenuItem::Color, "Copy Role Color", "PaintPalette");
      const ID: (MenuItem, &str, &str) = (MenuItem::Id, "Copy Role ID", "Id");
      const ICON: (MenuItem, &str, &str) = (MenuItem::Icon, "View Role Icon", "Image");
      match &self.who {
         Who::Role(role) => {
            match (role.color, &role.icon) {
               (Some(_), Some(RoleIcon::Image(_))) => &[COLOR, ID, ICON],
               (Some(_), _) => &[COLOR, ID],
               (None, Some(RoleIcon::Image(_))) => &[ID, ICON],
               (None, _) => &[ID],
            }
         },
         Who::Member { .. } => &[(MenuItem::Id, "Copy User ID", "Id")],
         Who::Owner | Who::Total => &[],
      }
   }

   fn run(&self, item: u32) {
      let role = match &self.who {
         Who::Role(role) => Some(role),
         _ => None,
      };
      if item == MenuItem::Color as u32 {
         if let Some(color) = role.and_then(|role| role.color) {
            copy(&format!("#{color:06x}"));
         }
      } else if item == MenuItem::Id as u32 {
         if let Some(id) = self.id() {
            copy(&id.to_string());
         }
      } else if item == MenuItem::Icon as u32
         && let Some(RoleIcon::Image(url)) = role.and_then(|role| role.icon.as_ref())
         && let Err(err) = open_image(url)
      {
         toast(&format!("Could not open the icon: {}", err.name()));
      }
   }
}

/// A row of an entry's menu.
fn menu_button(entry: u32, item: MenuItem, label: &str, icon: &str) -> Result<Node, UiError> {
   Node::create(
      MENU + entry * 4 + item as u32,
      &Component::Button(Button {
         label:    label.to_owned(),
         icon:     Some(Icon::Mana(icon.to_owned())),
         style:    ButtonStyle::Ghost,
         active:   false,
         disabled: false,
      }),
   )
}

/// A role's image or emoji, as its rows show it.
fn role_icon(role: &Role) -> Result<Option<Node>, UiError> {
   match &role.icon {
      Some(RoleIcon::Image(url)) => image(&format!("{url}?size=40")).map(Some),
      Some(RoleIcon::Emoji(emoji)) => text(emoji, TextStyle::Body).map(Some),
      None => Ok(None),
   }
}

fn image(url: &str) -> Result<Node, UiError> {
   Node::create(
      0,
      &Component::Image(Image {
         url:    url.to_owned(),
         width:  20,
         height: 20,
      }),
   )
}

/// A row of the list on the left, Discord's sidebar style.
fn list_row(entry: &Entry, active: bool) -> Component {
   Component::Button(Button {
      label: entry.name().to_owned(),
      icon: None,
      style: ButtonStyle::Ghost,
      active,
      disabled: false,
   })
}

fn text(value: &str, style: TextStyle) -> Result<Node, UiError> {
   Node::create(
      0,
      &Component::Text(Text {
         value: value.to_owned(),
         style,
         color: None,
      }),
   )
}

/// The permissions as drawn on the right.
#[derive(Default)]
struct Lines {
   list:  Vec<Node>,
   /// What holds each permission on phones, where its description opens.
   cells: Vec<Node>,
   /// The permission whose description is open.
   about: Option<(usize, Node)>,
}

/// What `entry` allows: a row per permission with a green check or red cross
/// and an info button (tagged `INFO + n`) saying what it is. On phones the
/// whole row is that button, with a line between rows as the panes draw one,
/// under the entry's full name, which the list may have cut.
fn permission_rows(entry: &Entry, phone: bool) -> Result<Lines, UiError> {
   let mut list = Vec::new();
   let mut cells = Vec::new();
   if phone {
      list.push(text(entry.name(), TextStyle::Heading)?);
   }
   for (tag, line) in (INFO..).zip(entry.lines()) {
      let info = |style, icon| {
         Component::Button(Button {
            label: line.about.clone(),
            icon,
            style,
            active: false,
            disabled: false,
         })
      };
      let icon = Icon::Mana("CircleInformation".to_owned());
      let row = Node::create(0, &Component::Row(stack(Space::Sm, Align::Center)))?;
      let mark = if line.on { ALLOWED } else { DENIED };
      row.insert(
         &Node::create(0, &Component::Icon(Icon::Svg(mark.to_owned())))?,
         None,
      );
      // A column takes the row's width left over by its siblings.
      let name = Node::create(0, &Component::Column(stack(Space::None, Align::Start)))?;
      name.insert(&text(line.name, TextStyle::Body)?, None);
      row.insert(&name, None);
      if !phone {
         let info = Node::create(tag, &info(ButtonStyle::Icon, Some(icon)))?;
         row.insert(&info, None);
         list.push(row);
         continue;
      }
      row.insert(&Node::create(0, &Component::Icon(icon))?, None);
      let cell = Node::create(0, &Component::Column(stack(Space::Xs, Align::Stretch)))?;
      cell.insert(&row, None);
      let button = Node::create(tag, &info(ButtonStyle::Ghost, None))?;
      button.insert(&cell, None);
      list.extend([Node::create(0, &Component::Divider)?, button]);
      cells.push(cell);
   }
   Ok(Lines {
      list,
      cells,
      about: None,
   })
}

struct Page {
   _mounted: Mounted,
   entries:  Vec<Entry>,
   rows:     Vec<Node>,
   /// Each entry's menu, where the client has them.
   menus:    Vec<Option<Node>>,
   /// What holds the permissions on the right.
   right:    Node,
   lines:    Lines,
   /// Whether the rows are a phone's.
   phone:    bool,
   picked:   usize,
   /// Tells the page from one opened after it.
   serial:   u64,
}

impl Page {
   fn pick(&mut self, pick: usize) -> Result<(), UiError> {
      let Some(entry) = self.entries.get(pick).filter(|_| pick != self.picked) else {
         return Ok(());
      };
      let lines = permission_rows(entry, self.phone)?;
      for at in [self.picked, pick] {
         self.rows[at].update(&list_row(&self.entries[at], at == pick))?;
      }
      for old in std::mem::replace(&mut self.lines, lines).list {
         self.right.remove(&old);
      }
      for line in &self.lines.list {
         self.right.insert(line, None);
      }
      self.picked = pick;
      Ok(())
   }

   /// Opens what permission `at` does under it, or closes it again.
   fn explain(&mut self, at: usize) -> Result<(), UiError> {
      let open = self.lines.about.take();
      if let Some((was, about)) = &open {
         self.lines.cells[*was].remove(about);
      }
      if open.is_some_and(|(was, _)| was == at) {
         return Ok(());
      }
      let line = self
         .entry()
         .and_then(|entry| entry.lines().into_iter().nth(at));
      let (Some(line), Some(cell)) = (line, self.lines.cells.get(at)) else {
         return Ok(());
      };
      let about = text(&line.about, TextStyle::Muted)?;
      cell.insert(&about, None);
      self.lines.about = Some((at, about));
      Ok(())
   }

   fn entry(&self) -> Option<&Entry> {
      self.entries.get(self.picked)
   }
}

const SUMMARY_TTL_MS: u64 = 30_000;
const SUMMARY_LIMIT: usize = 256;

thread_local! {
   static MENUS: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static SERIAL: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
   /// Discord's own descriptions by bit, as it last gave them.
   static DESCRIPTIONS: RefCell<HashMap<u32, String>> = RefCell::new(HashMap::new());
   static SECTION: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static SUMMARY: RefCell<HashMap<(u64, u64), (String, u64)>> = RefCell::new(HashMap::new());
   static PENDING: RefCell<HashSet<(u64, u64)>> = RefCell::new(HashSet::new());
}

fn stack(gap: Space, align: Align) -> Stack {
   Stack {
      gap,
      align,
      wrap: false,
   }
}

/// Opens Discord's dialog on `entries`, listed on the left with what the one
/// picked allows on the right.
fn open(header: &str, entries: Vec<Entry>) -> Result<(), UiError> {
   let title = format!("{header} Permissions");
   if entries.is_empty() {
      return open_message(&title, "No permissions to display!");
   }
   let side = Node::create(0, &Component::Column(stack(Space::None, Align::Stretch)))?;
   let mut rows = Vec::new();
   let mut menus = Vec::new();
   for (at, entry) in (0u32..).zip(&entries) {
      let button = Node::create(ENTRY + at, &list_row(entry, at == 0))?;
      button.insert(&entry.row()?, None);
      let items = entry.menu();
      let menu = if items.is_empty() {
         None
      } else {
         Node::create_context_menu(0).ok()
      };
      if let Some(menu) = &menu {
         menu.insert(&button, None);
         for &(item, label, icon) in items {
            menu.insert(&menu_button(at, item, label, icon)?, None);
         }
      }
      side.insert(menu.as_ref().unwrap_or(&button), None);
      rows.push(button);
      menus.push(menu);
   }
   // The panes are the page and hold the permissions themselves.
   let (right, root, phone) = match Node::create_panes(PAGE_TAG, LIST_WIDTH, HEIGHT) {
      Ok(panes) => {
         panes.insert(&side, None);
         (panes, None, false)
      },
      Err(_) => {
         // Phones put the two side by side in the page, which scrolls, where a
         // row keeps the list as wide as its longest name.
         let root = Node::create(PAGE_TAG, &Component::Row(stack(Space::Sm, Align::Stretch)))?;
         let left = Node::create(0, &Component::Row(stack(Space::None, Align::Start)))?;
         let right = Node::create(0, &Component::Column(stack(Space::Sm, Align::Stretch)))?;
         left.insert(&side, None);
         root.insert(&left, None);
         root.insert(&Node::create(0, &Component::Divider)?, None);
         root.insert(&right, None);
         (right, Some(root), true)
      },
   };
   let lines = permission_rows(&entries[0], phone)?;
   for line in &lines.list {
      right.insert(line, None);
   }
   let mounted = dialog(&title, root.as_ref().unwrap_or(&right), DialogSize::Large)?;
   SERIAL.set(SERIAL.get() + 1);
   PAGE.set(Some(Page {
      _mounted: mounted,
      entries,
      rows,
      menus,
      right,
      lines,
      phone,
      picked: 0,
      serial: SERIAL.get(),
   }));
   Ok(())
}

/// `root` in Discord's dialog, which closes from its X like Vencord's.
fn dialog(title: &str, root: &Node, size: DialogSize) -> Result<Mounted, UiError> {
   let no_buttons = Node::create(0, &Component::Row(stack(Space::None, Align::Center)))?;
   open_dialog(
      &Dialog {
         title: title.to_owned(),
         subtitle: None,
         size,
      },
      root,
      Some(&no_buttons),
   )
}

/// Opens a dialog that only says `message`.
fn open_message(title: &str, message: &str) -> Result<(), UiError> {
   let root = Node::create(
      PAGE_TAG,
      &Component::Column(stack(Space::Md, Align::Center)),
   )?;
   root.insert(&text(message, TextStyle::Body)?, None);
   let mounted = dialog(title, &root, DialogSize::Medium)?;
   SERIAL.set(SERIAL.get() + 1);
   PAGE.set(Some(Page {
      _mounted: mounted,
      entries:  Vec::new(),
      rows:     Vec::new(),
      menus:    Vec::new(),
      right:    root,
      lines:    Lines::default(),
      phone:    false,
      picked:   0,
      serial:   SERIAL.get(),
   }));
   Ok(())
}

/// Shows what was read in `guild`, or why it couldn't be, then adds who holds
/// each role to its menu.
async fn show(guild: Option<u64>, read: Result<(String, Vec<Entry>), String>) {
   learn_descriptions();
   let shown = match read {
      Ok((header, entries)) => open(&header, entries),
      Err(reason) => open_message("Permissions", &reason),
   };
   if let Err(err) = shown {
      warn("the dialog did not open", &err);
      return;
   }
   let serial = SERIAL.get();
   let roles = PAGE.with_borrow(|page| {
      let page = page.as_ref()?;
      let roles = page
         .entries
         .iter()
         .zip(&page.menus)
         .filter_map(|(entry, menu)| {
            match &entry.who {
               Who::Role(role) if menu.is_some() && Some(role.id) != guild => Some(role.id),
               _ => None,
            }
         });
      Some(roles.collect::<HashSet<_>>())
   });
   let (Some(guild), Some(roles)) = (guild, roles.filter(|roles| !roles.is_empty())) else {
      return;
   };
   let Ok(held) = role_members(guild, &roles).await else {
      return;
   };
   let added = PAGE.with_borrow(|page| {
      page
         .as_ref()
         .filter(|page| page.serial == serial)
         .map_or(Ok(()), |page| page.add_members(&held))
   });
   if let Err(err) = added {
      warn("no role members", &err);
   }
}

/// Discord's own description of each permission, in the language it shows,
/// as Vencord's viewer shows them.
fn learn_descriptions() {
   let asked = PERMISSIONS
      .iter()
      .map(|&(_, _, key, english)| (key.to_owned(), english.to_owned()))
      .collect::<Vec<_>>();
   let texts = discord_texts(&asked);
   DESCRIPTIONS.with_borrow_mut(|known| {
      for ((bit, ..), text) in PERMISSIONS.iter().zip(texts) {
         known.insert(*bit, text);
      }
   });
}

fn warn(what: &str, err: &UiError) {
   write(
      Level::Warn,
      &format!("permissions-viewer: {what}: {}", err.name()),
   );
}

/// Who holds a role, of the members Discord has loaded.
#[derive(Default)]
struct Held {
   count: usize,
   /// The first [`NAMED`] of them: their ID, then their name and avatar once
   /// those are read.
   named: Vec<(u64, String, String)>,
}

impl Page {
   /// A card beside each role's "View Role Members" naming who holds it.
   fn add_members(&self, held: &HashMap<u64, Held>) -> Result<(), UiError> {
      for (at, (entry, menu)) in (0u32..).zip(self.entries.iter().zip(&self.menus)) {
         let (Who::Role(role), Some(menu)) = (&entry.who, menu) else {
            continue;
         };
         let Some(held) = held.get(&role.id) else {
            continue;
         };
         let button = menu_button(at, MenuItem::Members, "View Role Members", "User")?;
         let line = |value: String, style| text(&value, style);
         // The role's icon and its name in its color, as Discord's own role
         // members popout heads its list.
         let head = Node::create(0, &Component::Row(stack(Space::Xs, Align::Center)))?;
         if let Some(icon) = role_icon(role)? {
            head.insert(&icon, None);
         }
         head.insert(
            &Node::create(
               0,
               &Component::Text(Text {
                  value: format!("{} — {}", role.name, held.count),
                  style: TextStyle::Label,
                  color: role.color,
               }),
            )?,
            None,
         );
         button.insert(&head, None);
         for (_, name, avatar) in &held.named {
            let row = Node::create(0, &Component::Row(stack(Space::Sm, Align::Center)))?;
            row.insert(&image(avatar)?, None);
            row.insert(&text(name, TextStyle::Body)?, None);
            button.insert(&row, None);
         }
         if let Some(more) = held
            .count
            .checked_sub(held.named.len())
            .filter(|more| *more > 0)
         {
            button.insert(&line(format!("and {more} more"), TextStyle::Muted)?, None);
         }
         menu.insert(&button, None);
      }
      Ok(())
   }
}

/// Count cached members of each role, keeping only the first few names.
async fn role_members(guild: u64, roles: &HashSet<u64>) -> Result<HashMap<u64, Held>, String> {
   let words = |cell: Option<&Cell>| {
      match cell {
         Some(Cell::Text(text)) => text.clone(),
         _ => String::new(),
      }
   };
   let mut held = HashMap::<u64, Held>::new();
   let prefix = format!("{}:", pad(guild));
   // Padded user ids contain only digits, which sort before the colon.
   let end = format!("{prefix}:");
   let mut cursor = prefix.clone();
   loop {
      let rows = sql(
         "SELECT k, json_extract(CAST(v AS TEXT), '$.roles') AS r, \
          json_extract(CAST(v AS TEXT), '$.nick') AS n FROM members \
          WHERE k > ? AND k < ? ORDER BY k LIMIT 1000"
            .to_owned(),
         vec![cursor.clone(), end.clone()],
      )
      .await?;
      for row in &rows.rows {
         let Some(Cell::Text(key)) = row.first() else {
            return Err("Invalid cached member key".to_owned());
         };
         cursor.clone_from(key);
         let user = unpad(key.strip_prefix(&prefix).unwrap_or_default());
         let has = Value::parse(&words(row.get(1)));
         for role in has.map(|has| has.items()).unwrap_or_default() {
            let role = big(&role);
            if roles.contains(&role) {
               let held = held.entry(role).or_default();
               held.count += 1;
               if held.named.len() < NAMED {
                  held.named.push((user, words(row.get(2)), String::new()));
               }
            }
         }
      }
      if rows.rows.len() < 1000 {
         break;
      }
   }
   let wanted = held
      .values()
      .flat_map(|held| held.named.iter().map(|(user, ..)| *user))
      .collect::<HashSet<_>>();
   let mut people = HashMap::new();
   for user in wanted {
      people.insert(user, person(user).await);
   }
   for (user, name, avatar) in held.values_mut().flat_map(|held| &mut held.named) {
      if let Some((username, picture)) = people.get(user) {
         if name.is_empty() {
            name.clone_from(username);
         }
         avatar.clone_from(picture);
      }
   }
   Ok(held)
}

async fn guild_row(guild: u64) -> Result<Value, String> {
   row_value("guilds", &pad(guild))
      .await?
      .ok_or_else(|| "This server is not in Discord's cache.".to_owned())
}

/// Someone's roles in `guild`, highest first, as Vencord's viewer lists them,
/// then what they add up to in `channel`.
async fn member_entries(
   guild: u64,
   channel: Option<u64>,
   user: u64,
) -> Result<(String, Vec<Entry>), String> {
   let row = guild_row(guild).await?;
   let (member, total) = match channel {
      Some(channel) => {
         let loaded = load(channel, user, now()).await?;
         (loaded.member, loaded.permissions)
      },
      None => {
         let member = member_row(guild, user).await?;
         let total = compute(guild, user, &row, &member, None, now());
         (member, total)
      },
   };
   let held = member
      .get("roles")
      .filter(|roles| roles.kind() == Kind::Array)
      .map(|roles| roles.items().iter().map(big).collect::<HashSet<_>>())
      .unwrap_or_default();
   let mut entries = guild_roles(&row)
      .into_iter()
      .filter(|role| role.id == guild || held.contains(&role.id))
      .map(Entry::role)
      .collect::<Vec<_>>();
   if owner_of(&row) == Some(user) {
      entries.push(Entry {
         who:  Who::Owner,
         rule: Rule::Grants(u64::MAX),
      });
   }
   entries.push(Entry {
      who:  Who::Total,
      rule: Rule::Total(Box::new(total)),
   });
   let nick = member
      .get("nick")
      .and_then(|nick| nick.text())
      .filter(|nick| !nick.is_empty());
   let header = match nick {
      Some(header) => header,
      None => person(user).await.0,
   };
   Ok((header, entries))
}

/// The overwrites of `channel`: its roles, highest first, then its members.
async fn channel_entries(guild: u64, channel: u64) -> Result<(String, Vec<Entry>), String> {
   let roles = guild_roles(&guild_row(guild).await?);
   let key = format!("{}:{}", pad(guild), pad(channel));
   let row = row_value("channels", &key)
      .await?
      .ok_or("This channel is not in Discord's cache.")?;
   let overwrites = overwrites(Some(&row), &key).await;
   let rule = |item: &Value| {
      Rule::Overwrite {
         allow: big_optional(item.get("allow")),
         deny:  big_optional(item.get("deny")),
      }
   };
   let of = |kind: u64| {
      overwrites
         .iter()
         .filter(move |item| item.get("type").and_then(|kind| kind.unsigned()) == Some(kind))
         .map(|item| (big_optional(item.get("id")), item))
         .collect::<Vec<_>>()
   };
   let mut entries = Vec::new();
   let mut by_role = of(0);
   by_role.sort_by_key(|(id, _)| roles.iter().position(|role| role.id == *id));
   for (id, item) in by_role {
      let role = roles.iter().find(|role| role.id == id).cloned();
      entries.push(Entry {
         who:  Who::Role(role.unwrap_or_else(|| {
            Role {
               id,
               name: "Unknown Role".to_owned(),
               ..Role::default()
            }
         })),
         rule: rule(item),
      });
   }
   for (id, item) in of(1) {
      let (name, avatar) = person(id).await;
      entries.push(Entry {
         who:  Who::Member { id, name, avatar },
         rule: rule(item),
      });
   }
   let name = row.get("name").and_then(|name| name.text());
   Ok((name.unwrap_or_else(|| "Channel".to_owned()), entries))
}

async fn server_entries(guild: u64) -> Result<(String, Vec<Entry>), String> {
   let row = guild_row(guild).await?;
   let name = row
      .get("properties")
      .and_then(|properties| properties.get("name"))
      .and_then(|name| name.text());
   let entries = guild_roles(&row).into_iter().map(Entry::role).collect();
   Ok((name.unwrap_or_else(|| "Server".to_owned()), entries))
}

/// Someone's username and avatar.
async fn person(user: u64) -> (String, String) {
   let row = row_value("users", &pad(user)).await.ok().flatten();
   let field = |key: &str| {
      row.as_ref()?
         .get(key)?
         .text()
         .filter(|text| !text.is_empty())
   };
   let avatar = field("avatar").map_or_else(
      || {
         format!(
            "https://cdn.discordapp.com/embed/avatars/{}.png",
            (user >> 22) % 6
         )
      },
      |hash| format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=40"),
   );
   (
      field("username").unwrap_or_else(|| "Unknown User".to_owned()),
      avatar,
   )
}

async fn member_row(guild: u64, user: u64) -> Result<Value, String> {
   row_value("members", &format!("{}:{}", pad(guild), pad(user)))
      .await?
      .ok_or_else(|| {
         "Discord hasn't loaded this member yet. Open the member list or their profile first."
            .to_owned()
      })
}

/// The overwrites in channel `row`, kept under `key`. Caches from 2.0.101321
/// have no `channel_overwrites` table and keep them in the channel's row; the
/// table is for caches that still have one.
async fn overwrites(row: Option<&Value>, key: &str) -> Vec<Value> {
   let kept = match row.and_then(|row| row.get("permission_overwrites")) {
      Some(overwrites) => Some(overwrites),
      None => row_value("channel_overwrites", key).await.ok().flatten(),
   };
   kept
      .filter(|value| value.kind() == Kind::Array)
      .map(|value| value.items())
      .unwrap_or_default()
}

async fn load(channel_id: u64, user_id: u64, now_ms: u64) -> Result<Loaded, String> {
   let rows = sql(
      "SELECT k, CAST(v AS TEXT) AS v FROM channels WHERE k LIKE ? LIMIT 1".to_owned(),
      vec![format!("%:{}", pad(channel_id))],
   )
   .await?;
   let key = parse_cell_text(&rows, "k").ok_or("This channel is not in Phoenix's cache.")?;
   let guild_id = unpad(key.split(':').next().unwrap_or(""));
   if guild_id == 0 {
      return Err("Permissions only exist in servers.".to_owned());
   }
   let channel_raw = parse_cell_text(&rows, "v").unwrap_or_default();
   let parsed = Channel::parse(&channel_raw).ok_or("channel is not JSON")?;
   let channel_value = Channel {
      parent_id: parsed.parent_id.filter(|parent| *parent != 0),
      ..parsed
   };

   let guild = guild_row(guild_id).await?;
   let member = member_row(guild_id, user_id).await?;

   let source = if THREADS.contains(&channel_value.r#type.unwrap_or(0)) {
      channel_value.parent_id.unwrap_or(channel_id)
   } else {
      channel_id
   };

   let key = format!("{}:{}", pad(guild_id), pad(source));
   let row = if source == channel_id {
      Value::parse(&channel_raw)
   } else {
      row_value("channels", &key).await?
   };
   let overwrites = overwrites(row.as_ref(), &key).await;

   let permissions = compute(
      guild_id,
      user_id,
      &guild,
      &member,
      Some(&overwrites),
      now_ms,
   );

   Ok(Loaded {
      member,
      permissions,
   })
}

struct Loaded {
   member:      Value,
   permissions: Permissions,
}

fn profile_text(permissions: &Permissions) -> String {
   let names: Vec<&str> = permissions
      .roles
      .iter()
      .map(|role| role.name.as_str())
      .collect();
   let shown = if names.is_empty() {
      EVERYONE.to_owned()
   } else {
      let shown = names[..names.len().min(3)].join(" · ");
      if names.len() > 3 {
         format!("{shown} · +{}", names.len() - 3)
      } else {
         shown
      }
   };
   match &permissions.all {
      Some(all) => format!("{shown} · {all}"),
      None => {
         format!(
            "{shown} · {} permissions",
            known(permissions.server.value).len()
         )
      },
   }
}

struct PermissionsViewer;

#[sunbird_sdk::plugin(
   grants: [gateway],
   description: "View the permissions a user or channel has, and the roles of a server",
   version: "1.1.0",
   min_sunbird: "2026.12.20.1653",
   author: "yuax",
   enabled: false,
)]
impl Plugin for PermissionsViewer {
   async fn init() -> Result<(), String> {
      let row = |icon, conditional| {
         MessageAction {
            row: Choice {
               label: "View Permissions".to_owned(),
               icon,
               danger: false,
            },
            priority: 0,
            conditional,
            children: Vec::new(),
         }
      };
      let places = [
         (MenuTarget::User, MenuRow::Roles),
         (MenuTarget::Channel, MenuRow::Mute),
         (MenuTarget::Guild, MenuRow::Privacy),
      ];
      let phone = matches!(running_on(), Platform::Android | Platform::Ios);
      let mut menus = Vec::new();
      for (target, beside) in places {
         // Only in servers, which the open one tells for people and channels.
         let server = target == MenuTarget::Guild;
         // Drawn under the server's name and in a phone's channel menu, where
         // every row has an icon.
         let icon = (server || phone).then(|| Icon::Mana("Shield".to_owned()));
         let Ok(menu) = add_menu_action(PAGE_TAG, target, &row(icon, !server))
            .inspect_err(|err| {
               write(Level::Warn, &format!("permissions-viewer: {target:?} menu: {err:?}"));
            })
         else {
            continue;
         };
         if !phone && let Err(err) = menu.place(MenuSide::With, beside.name()) {
            write(
               Level::Warn,
               &format!(
                  "permissions-viewer: the menu row stays last: {}",
                  err.name()
               ),
            );
         }
         menus.push(menu);
      }
      MENUS.set(menus);
      let section = add_profile_section(SECTION_TAG, "Permissions", 0).map_err(|err| err.name())?;
      SECTION.set(Some(section));
      Ok(())
   }

   fn menu_action_visible(_tag: u32, _target: MenuTarget, _id: u64) -> bool {
      current_place().guild.is_some()
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, target: MenuTarget, id: u64) {
      let here = current_place();
      let read = match (target, here.guild) {
         (MenuTarget::Guild, _) => server_entries(id).await,
         (_, None) => Err("Permissions only exist in servers.".to_owned()),
         (MenuTarget::User, Some(guild)) => member_entries(guild, here.channel, id).await,
         (MenuTarget::Channel, Some(guild)) => channel_entries(guild, id).await,
      };
      let guild = match target {
         MenuTarget::Guild => Some(id),
         _ => here.guild,
      };
      show(guild, read).await;
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_TAG, Event::Dismissed) => {
            PAGE.take();
         },
         (MENU.., Event::Press) => {
            PAGE.with_borrow(|page| {
               let at = usize::try_from((tag - MENU) / 4).unwrap_or(usize::MAX);
               if let Some(entry) = page.as_ref().and_then(|page| page.entries.get(at)) {
                  entry.run((tag - MENU) % 4);
               }
            });
         },
         // Desktop shows this on hover.
         (INFO.., Event::Press) => {
            PAGE.with_borrow_mut(|page| {
               let at = usize::try_from(tag - INFO).unwrap_or(usize::MAX);
               if let Some(page) = page.as_mut().filter(|page| page.phone)
                  && let Err(err) = page.explain(at)
               {
                  warn("the description did not open", &err);
               }
            });
         },
         (ENTRY.., Event::Press) => {
            PAGE.with_borrow_mut(|page| {
               let at = usize::try_from(tag - ENTRY).unwrap_or(usize::MAX);
               if let Some(page) = page
                  && let Err(err) = page.pick(at)
               {
                  warn("the list did not change", &err);
               }
            });
         },
         _ => {},
      }
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      let key = (current_place().channel?, id);
      let summary = SUMMARY.with_borrow(|summary| summary.get(&key).cloned());
      let stale = summary
         .as_ref()
         .is_none_or(|(_, at)| now().saturating_sub(*at) > SUMMARY_TTL_MS);
      if stale && PENDING.with_borrow_mut(|pending| pending.insert(key)) {
         defer(SECTION_TAG, id);
      }
      let (text, _) = summary?;
      if text.is_empty() {
         return None;
      }
      Some(Rendered {
         pieces: vec![Piece {
            text,
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let Some(channel_id) = current_place().channel else {
         return;
      };
      let key = (channel_id, id);
      let text = match load(channel_id, id, now()).await {
         Ok(loaded) => profile_text(&loaded.permissions),
         Err(err) => {
            write(Level::Warn, &format!("permissions-viewer: {err}"));
            SUMMARY
               .with_borrow(|summary| summary.get(&key).map(|(text, _)| text.clone()))
               .unwrap_or_default()
         },
      };
      SUMMARY.with_borrow_mut(|summary| {
         let oldest = summary
            .iter()
            .min_by_key(|(_, (_, at))| *at)
            .map(|(place, _)| *place);
         if summary.len() >= SUMMARY_LIMIT
            && !summary.contains_key(&key)
            && let Some(oldest) = oldest
         {
            summary.remove(&oldest);
         }
         summary.insert(key, (text, now()));
      });
      PENDING.with_borrow_mut(|pending| pending.remove(&key));
      SECTION.with_borrow(|section| {
         if let Some(section) = section.as_ref() {
            section.invalidate(Some(id));
         }
      });
   }
}
