//! When you became friends with someone, a port of FriendsSince for Vencord.
//! Phones show it as a section on the person's profile, and Desktop as a row
//! in the menu on them, which opens to the date.

use std::{
   cell::RefCell,
   collections::HashMap,
};

use sunbird::plugin::{
   discord::get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::local_offset,
   json::Value,
   log::{
      Level,
      write,
   },
   ui::{
      Action,
      Choice,
      Decorator,
      MenuAction,
      MenuTarget,
      Piece,
      Rendered,
      UiError,
      add_menu_action,
      add_profile_section,
      toast,
   },
};
use sunbird_sdk::Event;

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Tag)]
enum Hook {
   Gateway,
   Profile,
   Menu,
}

/// Relationship type 1 is a friend.
const FRIEND: u64 = 1;
const DAY_MS: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
   "January",
   "February",
   "March",
   "April",
   "May",
   "June",
   "July",
   "August",
   "September",
   "October",
   "November",
   "December",
];

#[derive(Default)]
struct State {
   /// When each friend became one, in ms since the Unix epoch.
   since:   HashMap<u64, i64>,
   hooks:   Vec<Subscription>,
   menu:    Option<Action>,
   profile: Option<Decorator>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

/// Days since 1970-01-01 of a civil date, by Howard Hinnant's
/// `days_from_civil`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
   let year = if month <= 2 { year - 1 } else { year };
   let era = year.div_euclid(400);
   let yoe = year.rem_euclid(400);
   let mp = (month + 9) % 12;
   let doy = (153 * mp + 2) / 5 + day - 1;
   let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
   era * 146_097 + doe - 719_468
}

/// Year, month (1 to 12) and day of `days` since 1970-01-01, by Howard
/// Hinnant's `civil_from_days`.
fn civil(days: i64) -> (i64, i64, i64) {
   let z = days + 719_468;
   let era = z.div_euclid(146_097);
   let doe = z.rem_euclid(146_097);
   let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
   let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
   let mp = (5 * doy + 2) / 153;
   let day = doy - (153 * mp + 2) / 5 + 1;
   let month = if mp < 10 { mp + 3 } else { mp - 9 };
   (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// `2021-03-04T12:34:56.789000+00:00` as ms since the Unix epoch. Discord
/// always writes these in UTC, and anything after the seconds is dropped.
fn parse_iso(text: &str) -> Option<i64> {
   let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
   let year = number(0..4)?;
   let month = number(5..7)?;
   let day = number(8..10)?;
   let hour = number(11..13)?;
   let minute = number(14..16)?;
   let second = number(17..19)?;
   if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
      return None;
   }
   let days = days_from_civil(year, month, day);
   Some(days * DAY_MS + ((hour * 60 + minute) * 60 + second) * 1000)
}

/// `at` as a local date, like `March 4, 2021`.
fn local_date(at: i64) -> String {
   let offset = u64::try_from(at)
      .ok()
      .and_then(local_offset)
      .map_or(0, |seconds| i64::from(seconds) * 1000);
   let (year, month, day) = civil((at + offset).div_euclid(DAY_MS));
   let name = usize::try_from(month - 1)
      .ok()
      .and_then(|index| MONTHS.get(index))
      .unwrap_or(&"");
   format!("{name} {day}, {year}")
}

fn since_of(user: u64) -> Option<i64> {
   STATE.with_borrow(|state| state.since.get(&user).copied())
}

/// The friend `entry` names and when they became one, if it is a friend.
fn friend(entry: &Value) -> Option<(u64, i64)> {
   if entry.get("type").and_then(|kind| kind.unsigned()) != Some(FRIEND) {
      return None;
   }
   let id = entry.get("id")?.text()?.parse().ok()?;
   let since = parse_iso(&entry.get("since")?.text()?)?;
   Some((id, since))
}

fn redraw(user: Option<u64>) {
   STATE.with_borrow(|state| {
      if let Some(profile) = &state.profile {
         profile.invalidate(user);
      }
   });
}

/// Every friend and when they became one, from Discord.
async fn load() {
   let res = match get("/users/@me/relationships".to_owned()).await {
      Ok(res) if res.status == 200 => res,
      Ok(res) => {
         write(Level::Warn, &format!("relationships: HTTP {}", res.status));
         return;
      },
      Err(err) => {
         write(Level::Warn, &format!("relationships: {}", err.name()));
         return;
      },
   };
   let Some(list) = Value::parse(&res.body) else {
      return;
   };
   let since = list.items().iter().filter_map(friend).collect();
   STATE.with_borrow_mut(|state| state.since = since);
   redraw(None);
}

struct FriendsSince;

#[sunbird_sdk::plugin(
   grants: [discord_read, gateway],
   description: "Shows when you became friends with someone, in their profile on phones and in the menu on them on Desktop",
   version: "1.0.0",
   author: "Lumince",
   tags: Hook,
)]
impl Plugin for FriendsSince {
   async fn init() -> Result<(), String> {
      let all = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let hooks = vec![
         subscribe(u32::from(Hook::Gateway), Event::Ready.name(), all())?,
         subscribe(
            u32::from(Hook::Gateway),
            Event::RelationshipAdd.name(),
            all(),
         )?,
         subscribe(
            u32::from(Hook::Gateway),
            Event::RelationshipUpdate.name(),
            all(),
         )?,
         subscribe(
            u32::from(Hook::Gateway),
            Event::RelationshipRemove.name(),
            all(),
         )?,
      ];
      // Desktop draws no profile sections, and phones have no menu on a
      // person, so each platform keeps the one it has.
      let profile = add_profile_section(u32::from(Hook::Profile), "Friends Since", 0).ok();
      let row = MenuAction {
         row:         Choice {
            label:  "Friends since".to_owned(),
            icon:   None,
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    vec![Choice {
            label:  String::new(),
            icon:   None,
            danger: false,
         }],
      };
      let menu = match add_menu_action(u32::from(Hook::Menu), MenuTarget::User, &row) {
         Ok(action) => Some(action),
         Err(UiError::NotOnThisPlatform) => None,
         Err(err) => return Err(err.name().into()),
      };
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.profile = profile;
         state.menu = menu;
      });
      load().await;
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let event = payload.event();
      if event == Event::Ready.name() {
         load().await;
         return;
      }
      let json = payload.json();
      let Some(id) = json
         .get("id")
         .and_then(|id| id.text())
         .and_then(|id| id.parse::<u64>().ok())
      else {
         return;
      };
      let friend = if event == Event::RelationshipRemove.name() {
         None
      } else {
         friend(&json)
      };
      STATE.with_borrow_mut(|state| {
         match friend {
            Some((_, since)) => state.since.insert(id, since),
            None => state.since.remove(&id),
         };
      });
      redraw(Some(id));
   }

   fn render(_tag: Hook, id: u64) -> Option<Rendered> {
      let since = since_of(id)?;
      Some(Rendered {
         pieces: vec![Piece {
            text:  local_date(since),
            color: None,
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   fn menu_action_visible(_tag: Hook, target: MenuTarget, id: u64) -> bool {
      matches!(target, MenuTarget::User) && since_of(id).is_some()
   }

   fn menu_children(_tag: Hook, _target: MenuTarget, id: u64) -> Vec<Choice> {
      since_of(id)
         .map(|since| {
            vec![Choice {
               label:  local_date(since),
               icon:   None,
               danger: false,
            }]
         })
         .unwrap_or_default()
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if let Some(since) = since_of(id) {
         toast(&format!("Friends since {}", local_date(since)));
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_discords_timestamps() {
      let at = parse_iso("2021-03-04T12:34:56.789000+00:00").unwrap();
      assert_eq!(at, 1_614_861_296_000);
      assert_eq!(civil(at.div_euclid(DAY_MS)), (2021, 3, 4));
      assert_eq!(parse_iso("2021-13-04T00:00:00"), None);
      assert_eq!(days_from_civil(1970, 1, 1), 0);
      assert_eq!(civil(days_from_civil(2000, 2, 29)), (2000, 2, 29));
   }
}
