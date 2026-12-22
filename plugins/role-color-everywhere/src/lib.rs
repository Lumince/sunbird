//! Sunbird colors native desktop labels while their switches are on.
//! Message text uses the portable decorator, including the solid mobile tint.

use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use sunbird::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      running_on,
      sleep,
   },
   json::Value,
   settings,
   stores::{
      Cell,
      find_message,
      sql,
   },
   types::Platform,
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
   },
};
use sunbird_sdk::{
   Decoration,
   Event,
};

#[derive(sunbird_sdk::Settings)]
#[expect(dead_code, reason = "the host reads the five role color switches")]
struct Options {
   #[setting(
      key = "colorChatMessages",
      title = "Color chat messages",
      description = "Tint message text with the author's highest colored role",
      default = true
   )]
   enabled:     bool,
   #[setting(
      key = "messageSaturation",
      title = "Message saturation",
      description = "Share of the role color, from 0 to 100",
      min = 0.0,
      max = 100.0,
      step = 1.0,
      default = 30.0
   )]
   saturation:  f64,
   #[setting(
      key = "chatMentions",
      title = "Chat mentions",
      description = "Color user mentions in chat and supported message boxes",
      default = true,
      tweak = RoleColorMentions
   )]
   mentions:    bool,
   #[setting(
      key = "memberList",
      title = "Member list",
      description = "Color role headers in the member list",
      default = true,
      tweak = RoleColorMemberList
   )]
   member_list: bool,
   #[setting(
      key = "voiceUsers",
      title = "Voice users",
      description = "Color names in voice channels",
      default = true,
      tweak = RoleColorVoiceUsers
   )]
   voice_users: bool,
   #[setting(
      key = "reactorsList",
      title = "Reactors list",
      description = "Color names in the list of people who reacted",
      default = true,
      tweak = RoleColorReactors
   )]
   reactors:    bool,
   #[setting(
      key = "pollResults",
      title = "Poll results",
      description = "Color voters' names in poll results",
      default = true,
      tweak = RoleColorPollVoters
   )]
   voters:      bool,
}

#[derive(Clone, Copy, sunbird_sdk::Tag)]
enum Hook {
   Tint,
   Lookup,
   Refresh,
}

#[derive(Clone, Copy, Default)]
struct RoleColor {
   primary: u32,
   stops:   [Option<u32>; 2],
}

#[derive(Default)]
struct Cache {
   channels: HashMap<u64, u64>,
   members:  HashMap<(u64, u64), RoleColor>,
   colors:   HashMap<u64, HashMap<u64, (i64, RoleColor)>>,
}

#[derive(Default)]
struct State {
   decorator:     Option<Decorator>,
   subscriptions: Vec<Subscription>,
   share:         u32,
   messages:      HashMap<u64, RoleColor>,
   pending:       HashSet<u64>,
   working:       bool,
   refreshing:    bool,
   generation:    u64,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

// Android's SQLite may lack the JSON functions. Only read the selected rows.
async fn row(query: &str, key: String) -> Option<String> {
   let rows = sql(query.to_owned(), vec![key]).await.ok()?;
   match rows.rows.into_iter().next()?.into_iter().next()? {
      Cell::Text(value) => Some(value),
      _ => None,
   }
}

async fn roles(query: &str, key: String) -> Option<Value> {
   Value::parse(&row(query, key).await?)?.get("roles")
}

fn color(role: &Value, desktop: bool) -> Option<RoleColor> {
   let rgb = |value: Value| {
      u32::try_from(value.unsigned()?)
         .ok()
         .filter(|&n| n <= 0xFF_FFFF)
   };
   let colors = role.get("colors");
   let stop = |key| colors.as_ref()?.get(key).and_then(rgb);
   let primary = stop("primary_color")
      .filter(|&n| n != 0)
      .or_else(|| role.get("color").and_then(rgb).filter(|&n| n != 0))?;
   Some(RoleColor {
      primary,
      stops: ["secondary_color", "tertiary_color"].map(|key| desktop.then(|| stop(key)).flatten()),
   })
}

impl Cache {
   async fn lookup(&mut self, id: u64) -> Option<RoleColor> {
      let message = find_message(id).await?;
      if mobile()
         && message
            .content()
            .is_some_and(|s| s.contains("||") || s.contains("<@"))
      {
         // A phone tint would replace the colors of these spans, too.
         return Some(RoleColor::default());
      }
      let author = message.author()?.id()?;
      let guild = if let Some(guild) = message.guild() {
         guild
      } else {
         let channel = message.channel()?;
         if let Some(&guild) = self.channels.get(&channel) {
            guild
         } else {
            let key = row(
               "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
               format!("%:{channel:020}"),
            )
            .await?;
            let guild = key.split_once(':')?.0.parse().ok()?;
            self.channels.insert(channel, guild);
            guild
         }
      };
      if guild == 0 {
         return Some(RoleColor::default());
      }
      if let Some(&color) = self.members.get(&(guild, author)) {
         return Some(color);
      }
      let member = roles(
         "SELECT CAST(v AS TEXT) FROM members WHERE k = ?",
         format!("{guild:020}:{author:020}"),
      )
      .await
      .or_else(|| message.json().get("member")?.get("roles"))?;
      if let std::collections::hash_map::Entry::Vacant(slot) = self.colors.entry(guild) {
         let roles = roles(
            "SELECT CAST(v AS TEXT) FROM guilds WHERE k = ?",
            format!("{guild:020}"),
         )
         .await?;
         let mut items = roles.items();
         if items.is_empty() {
            items.extend(roles.entries().into_iter().map(|(_, role)| role));
         }
         let desktop = !mobile();
         slot.insert(
            items
               .iter()
               .filter_map(|role| {
                  Some((
                     role.get("id")?.unsigned()?,
                     (role.get("position")?.integer()?, color(role, desktop)?),
                  ))
               })
               .collect(),
         );
      }
      let colors = self.colors.get(&guild)?;
      let top = member
         .items()
         .iter()
         .filter_map(|id| {
            let id = id.unsigned()?;
            let &(position, rgb) = colors.get(&id)?;
            Some((position, std::cmp::Reverse(id), rgb))
         })
         .max_by_key(|&(position, id, _)| (position, id))
         .map_or_else(RoleColor::default, |(_, _, color)| color);
      self.members.insert((guild, author), top);
      Some(top)
   }
}

fn mobile() -> bool {
   matches!(running_on(), Platform::Android | Platform::Ios)
}

fn share(options: &Options) -> u32 {
   if !options.enabled {
      0
   } else if mobile() {
      255
   } else {
      (options.saturation.clamp(0.0, 100.0) * 255.0 / 100.0).round() as u32
   }
}

fn reset() {
   STATE.with_borrow_mut(|state| {
      state.generation = state.generation.wrapping_add(1);
      state.messages.clear();
      state.pending.clear();
      state.working = false;
      state.refreshing = false;
      if let Some(decorator) = &state.decorator {
         decorator.invalidate(None);
      }
   });
}

// Resolve a screen together. Role and member rows only live for this batch.
async fn resolve(generation: u64) {
   sleep(25).await;
   let mut cache = Cache::default();
   let mut retry = Vec::new();
   for pass in 0..2 {
      let batch = if pass == 0 {
         STATE.with_borrow_mut(|state| {
            if state.generation != generation {
               return Vec::new();
            }
            state.working = false;
            state.pending.drain().collect()
         })
      } else {
         if retry.is_empty() {
            break;
         }
         // Phoenix writes new messages and their members to disk later.
         sleep(6000).await;
         cache = Cache::default();
         std::mem::take(&mut retry)
      };
      for id in batch {
         if STATE.with_borrow(|state| state.generation != generation) {
            return;
         }
         let color = cache.lookup(id).await;
         if color.is_none() && pass == 0 {
            retry.push(id);
            continue;
         }
         STATE.with_borrow_mut(|state| {
            if state.generation != generation {
               return;
            }
            let color = color.unwrap_or_default();
            if state.messages.len() >= 2048 {
               state.messages.clear();
            }
            state.messages.insert(id, color);
            if color.primary != 0
               && let Some(decorator) = &state.decorator
            {
               decorator.invalidate(Some(id));
            }
         });
      }
   }
}

struct RoleColorEverywhere;

#[sunbird_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway],
   description: "Colors mentions, role headers, voice users, reactions, poll voters and message text",
   version: "0.3.0",
   author: "403Denied, nrmu, KingFish, lewisakura, AutumnVN, Kyuuhachi, jamesbt365 (Vencord)",
   min_sunbird: "2026.12.22.1445",
)]
impl Plugin for RoleColorEverywhere {
   async fn init() -> Result<(), String> {
      let place = if mobile() {
         settings::define(&[settings::Spec {
            key:         "colorChatMessages".to_owned(),
            title:       "Color chat messages".to_owned(),
            description: Some(
               "Use a solid role color for author and text. Skip spoilers and mentions.".to_owned(),
            ),
            kind:        settings::Kind::Switch(settings::SwitchSpec {
               default: true,
               holds:   None,
            }),
         }]);
         Decoration::MessageContent
      } else {
         if running_on() == Platform::Macos {
            settings::define_page(&Options::specs()[..2]);
         }
         Decoration::MessageText
      };
      let decorator = decorate(Hook::Tint.into(), place.name(), -100)?;
      let all = Filter {
         author:  None,
         channel: None,
         guild:   None,
      };
      let subscriptions = [
         Event::GuildMemberUpdate.name(),
         "GUILD_ROLE_CREATE",
         "GUILD_ROLE_UPDATE",
         "GUILD_ROLE_DELETE",
      ]
      .into_iter()
      .filter_map(|event| subscribe(Hook::Refresh.into(), event, all).ok())
      .collect();
      STATE.with_borrow_mut(|state| {
         state.share = share(&Options::load());
         state.decorator = Some(decorator);
         state.subscriptions = subscriptions;
      });
      Ok(())
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      if !matches!(key, OptionsKey::Enabled | OptionsKey::Saturation) {
         return;
      }
      STATE.with_borrow_mut(|state| state.share = share(&options));
      reset();
   }

   async fn account_switched(_user: u64) {
      reset();
   }

   async fn gateway_event(_tag: Hook, _payload: &Payload) {
      STATE.with_borrow_mut(|state| {
         if !state.refreshing && !state.messages.is_empty() {
            state.refreshing = true;
            defer(Hook::Refresh.into(), state.generation);
         }
      });
   }

   async fn deferred(tag: Hook, generation: u64) {
      match tag {
         Hook::Lookup => resolve(generation).await,
         Hook::Refresh => {
            sleep(6000).await;
            if STATE.with_borrow(|state| state.generation == generation) {
               reset();
            }
         },
         Hook::Tint => {},
      }
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      STATE.with_borrow_mut(|state| {
         if state.share == 0 {
            return None;
         }
         if let Some(&color) = state.messages.get(&id) {
            if color.primary == 0 {
               return None;
            }
            let tint = |rgb| Some((state.share << 24) | rgb);
            let mut pieces = Vec::new();
            for stop in color.stops {
               let Some(rgb) = stop else { break };
               pieces.push(Piece {
                  text:  String::new(),
                  color: tint(rgb),
                  icons: Vec::new(),
               });
            }
            return Some(Rendered {
               pieces,
               tint: tint(color.primary),
            });
         }
         if state.pending.len() < 2048 && state.pending.insert(id) && !state.working {
            state.working = true;
            defer(Hook::Lookup.into(), state.generation);
         }
         None
      })
   }
}
