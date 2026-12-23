//! Keeps a server's invites paused until you resume them, a port of
//! PauseInvitesForever for Vencord. Discord's own Pause Invites lasts a day at
//! most. Once it succeeds, this also turns on the server's `INVITES_DISABLED`
//! feature, which has no end, and turns it off again when the invites are
//! resumed there before that day is over. After it, Discord's own pause is
//! gone, and its reply looks the same for a resume as for a change to the
//! server's DMs, so the feature then stays until invites are enabled again in
//! the server's Invites settings.

use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use sunbird::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
      get,
      observe,
   },
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::Body,
   json::Value,
   host::now,
   log::{
      Level,
      write,
   },
   storage,
   ui::toast,
};

const FEATURE: &str = "INVITES_DISABLED";
/// Where [`Pauses`] is kept.
const PAUSES: &str = "pauses";
const DAY_MS: u64 = 86_400_000;

/// Discord's own pauses.
#[derive(Default, sunbird_sdk::FromJson, sunbird_sdk::ToJson)]
struct Pauses {
   /// Server id to when its pause ends, in ms since the Unix epoch.
   #[json(default)]
   until: BTreeMap<String, u64>,
}

/// What a reply about a server's incident actions means for its invites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
   /// Paused until this time.
   Paused(u64),
   Resumed,
   /// Something else changed, like the server's DMs.
   Neither,
}

/// Reads the end Discord's reply gives the pause, `known` being the end of
/// the last one. Without one, invites were resumed only if that pause was
/// still running.
fn change(until: Option<u64>, known: Option<u64>, now: u64) -> Change {
   match until {
      Some(until) if until > now => Change::Paused(until),
      _ if known.is_some_and(|known| known > now) => Change::Resumed,
      _ => Change::Neither,
   }
}

/// `2026-12-21T12:34:56.789000+00:00` as ms since the Unix epoch. Discord
/// always writes these in UTC, and anything after the seconds is dropped.
fn parse_iso(text: &str) -> Option<u64> {
   let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<u64>().ok();
   let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
   let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
   if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
      return None;
   }
   // Howard Hinnant's `days_from_civil`, for years past 1970.
   let year = if month <= 2 { year - 1 } else { year };
   let (era, yoe) = (year / 400, year % 400);
   let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
   let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
   Some(days * DAY_MS + ((hour * 60 + minute) * 60 + second) * 1000)
}

thread_local! {
   static HOOK: RefCell<Option<Interceptor>> = const { RefCell::new(None) };
}

/// The server id in `/guilds/{id}/incident-actions`.
fn guild_of(path: &str) -> Option<&str> {
   let rest = path.strip_prefix("/guilds/")?;
   let (id, tail) = rest.split_once('/')?;
   (tail.starts_with("incident-actions")
      && !id.is_empty()
      && id.bytes().all(|b| b.is_ascii_digit()))
   .then_some(id)
}

/// The server's features with `FEATURE` added or taken out, or none when it
/// already is as wanted.
fn features(guild: &Value, paused: bool) -> Option<Vec<String>> {
   let mut list = guild
      .get("features")?
      .items()
      .iter()
      .filter_map(Value::text)
      .collect::<Vec<_>>();
   let has = list.iter().any(|feature| feature == FEATURE);
   if has == paused {
      return None;
   }
   if paused {
      list.push(FEATURE.to_owned());
   } else {
      list.retain(|feature| feature != FEATURE);
   }
   Some(list)
}

fn json_list(list: &[String]) -> String {
   let items = list
      .iter()
      .map(|item| format!("\"{}\"", item.replace('\\', "\\\\").replace('"', "\\\"")))
      .collect::<Vec<_>>();
   format!("{{\"features\":[{}]}}", items.join(","))
}

/// What to tell the user when Discord turned the change down, with its own
/// reason when it gave one.
fn refused(status: u16, reason: Option<&str>) -> String {
   let reason = reason.map_or_else(String::new, |reason| format!("{reason}, "));
   format!(
      "Discord wouldn't keep the invites paused ({reason}HTTP {status}), so they resume when the \
       pause ends"
   )
}

/// Matches the server's feature to whether its invites are paused now.
async fn follow(guild: &str, paused: bool) {
   let res = match get(format!("/guilds/{guild}")).await {
      Ok(res) if res.status == 200 => res,
      Ok(res) => {
         write(Level::Warn, &format!("server: HTTP {}", res.status));
         return;
      },
      Err(err) => {
         write(Level::Warn, &format!("server: {}", err.name()));
         return;
      },
   };
   let Some(list) = Value::parse(&res.body).and_then(|server| features(&server, paused)) else {
      return;
   };
   let sent = send(Write {
      method: WriteMethod::Patch,
      path:   format!("/guilds/{guild}"),
      body:   Some(json_list(&list)),
   })
   .await;
   match sent {
      Ok(res) if (200..300).contains(&res.status) => {
         if paused {
            toast("Invites stay paused until you resume them");
         }
      },
      Ok(res) => {
         write(Level::Warn, &format!("feature change: HTTP {}", res.status));
         if paused {
            let reason = Value::parse(&res.body).and_then(|reply| reply.get("message")?.text());
            toast(&refused(res.status, reason.as_deref()));
         }
      },
      Err(err) => write(Level::Warn, &format!("feature change: {}", err.name())),
   }
}

struct PauseInvitesForever;

#[sunbird_sdk::plugin(
   grants: [discord_read, discord_write],
   description: "Keeps a server's invites paused until you resume them, instead of for a day at most",
   version: "1.0.1",
   author: "Lumince",
)]
impl Plugin for PauseInvitesForever {
   async fn init() -> Result<(), String> {
      let hook = observe(0, &Route {
         method:   Some(Method::Put),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/guilds/".to_owned(),
            suffix: Some("/incident-actions".to_owned()),
         }),
      });
      HOOK.with_borrow_mut(|held| *held = Some(hook));
      Ok(())
   }

   async fn discord_response(_tag: u32, request: Request, status: u16, body: &Body) {
      if !(200..300).contains(&status) {
         return;
      }
      let Some(guild) = guild_of(&request.path).map(str::to_owned) else {
         return;
      };
      let Some(reply) = body.json() else {
         return;
      };
      let at = now();
      let until = reply
         .get("invites_disabled_until")
         .and_then(|until| until.text())
         .map(|until| parse_iso(&until).unwrap_or(at + DAY_MS));
      let mut pauses = storage::get(PAUSES)
         .and_then(|text| Pauses::parse(&text))
         .unwrap_or_default();
      let change = change(until, pauses.until.get(&guild).copied(), at);
      match change {
         Change::Paused(until) => {
            pauses.until.insert(guild.clone(), until);
         },
         Change::Resumed => {
            pauses.until.remove(&guild);
         },
         Change::Neither => return,
      }
      if let Err(err) = storage::set(PAUSES, &pauses.to_json()) {
         write(Level::Warn, &format!("saving the pause: {}", err.name()));
      }
      follow(&guild, change != Change::Resumed).await;
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const NOW: u64 = 1_000_000;

   #[test]
   fn pausing_and_resuming_are_followed() {
      assert_eq!(change(Some(NOW + 1), None, NOW), Change::Paused(NOW + 1));
      assert_eq!(change(None, Some(NOW + 1), NOW), Change::Resumed);
   }

   #[test]
   fn pausing_dms_later_leaves_the_invites_paused() {
      assert_eq!(change(None, Some(NOW - 1), NOW), Change::Neither);
      assert_eq!(change(Some(NOW - 1), Some(NOW - 1), NOW), Change::Neither);
      assert_eq!(change(None, None, NOW), Change::Neither);
   }

   #[test]
   fn a_refusal_says_why() {
      assert!(refused(403, Some("Missing Permissions")).contains("(Missing Permissions, HTTP 403)"));
      assert!(refused(500, None).contains("(HTTP 500)"));
   }

   #[test]
   fn reads_discords_timestamps() {
      assert_eq!(
         parse_iso("2021-03-04T12:34:56.789000+00:00"),
         Some(1_614_861_296_000)
      );
      assert_eq!(parse_iso("1970-01-01T00:00:00"), Some(0));
      assert_eq!(parse_iso("2021-13-04T00:00:00"), None);
   }
}
