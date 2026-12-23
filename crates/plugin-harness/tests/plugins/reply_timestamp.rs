use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Message,
   scenario,
};

const DISCORD_EPOCH: u64 = 1_420_070_400;
const DAY: u64 = 86_400;

/// A message sent `secs` after 1970 began.
const fn at(secs: u64) -> u64 {
   ((secs - DISCORD_EPOCH) * 1000) << 22
}

/// 2026-03-10, 12:00 UTC, which is the same day from UTC-11 to UTC+11.
const NOON: u64 = 1_773_144_000;

/// What the header says after the arrow.
fn shown(app: &App, message: &Message, id: u64) -> Option<String> {
   app.draw_message(message);
   let header = app.decorations(Decoration::MessageHeader, id);
   (header.len() == 2).then(|| header[1].text())
}

scenario!(a_reply_tells_when_its_message_was_sent, |app| {
   let reply = at(NOON);
   let on = |replied| shown(app, &Message::new(reply).replying_to(replied), reply).unwrap();

   let same_day = on(at(NOON - 60));
   assert!(same_day.ends_with("M") && same_day.contains(':'), "{same_day}");
   let last_week = on(at(NOON - 7 * DAY));
   assert!(last_week.starts_with("Mar 3, "), "{last_week}");
   let last_year = on(at(NOON - 365 * DAY));
   assert!(last_year.starts_with("Mar 10, 2025, "), "{last_year}");
});

scenario!(a_message_that_is_no_reply_shows_nothing, |app| {
   let id = at(NOON);
   assert_eq!(shown(app, &Message::new(id), id), None);
});

scenario!(shows_24_hour_time, |app| {
   app.setting("hours24").switch(true);
   let reply = at(NOON);
   let text = shown(app, &Message::new(reply).replying_to(at(NOON - 60)), reply).unwrap();
   assert!(text.len() == 5 && !text.contains('M'), "{text}");
});
