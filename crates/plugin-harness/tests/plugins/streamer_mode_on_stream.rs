use phoenix_runtime::Tweak;
use plugin_harness::{
   App,
   Event,
   scenario,
};

fn stream(app: &App, event: Event, user: u64) {
   app.gateway_json(
      event,
      &format!(r#"{{"stream_key":"guild:10:20:{user}","region":"us-east"}}"#),
   );
}

scenario!(is_on_for_as_long_as_you_stream, |app| {
   let me = app.me();
   assert_eq!(app.tweaks(), []);

   stream(app, Event::StreamCreate, me);
   assert_eq!(app.tweaks(), [Tweak::StreamerMode]);

   stream(app, Event::StreamDelete, me);
   assert_eq!(app.tweaks(), []);
});

scenario!(stays_off_while_you_watch_someone, |app| {
   let friend = app.user().id();
   stream(app, Event::StreamCreate, friend);
   assert_eq!(app.tweaks(), []);
});

scenario!(someone_elses_stream_ending_leaves_yours_on, |app| {
   let (me, friend) = (app.me(), app.user().id());
   stream(app, Event::StreamCreate, me);
   stream(app, Event::StreamCreate, friend);
   stream(app, Event::StreamDelete, friend);
   assert_eq!(app.tweaks(), [Tweak::StreamerMode]);
});
