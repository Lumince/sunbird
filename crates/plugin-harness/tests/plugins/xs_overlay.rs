use plugin_harness::{
   App,
   Event,
   Message,
   scenario,
};

fn shown(app: &App) -> Vec<(String, String)> {
   app.elapse(std::time::Duration::from_secs(1));
   app.overlaid()
}

fn someone(title: &str, content: &str) -> (String, String) {
   (title.to_owned(), content.to_owned())
}

scenario!(shows_a_dm_in_vr, |app| {
   app.gateway(Event::MessageCreate, &Message::new(900).saying("hi <a:wave:123> 1 < 2"));
   assert_eq!(shown(app), [someone("someone", "hi :wave: 1 <\u{200B} 2")]);
});

scenario!(leaves_out_what_discord_stays_quiet_about, |app| {
   app.quiet(900);
   app.gateway(Event::MessageCreate, &Message::new(900).saying("hi"));
   assert_eq!(shown(app), []);
});

scenario!(leaves_out_the_kinds_turned_off, |app| {
   app.setting("servers").switch(false);
   app.setting("dms").switch(false);
   let server = app.server();
   app.gateway(Event::MessageCreate, &Message::new(900).in_server(server));
   app.gateway(Event::MessageCreate, &Message::new(901));
   assert_eq!(shown(app), []);
   app.gateway(Event::MessageCreate, &Message::new(902).in_group_dm(2).file("a.png"));
   assert_eq!(shown(app), [someone("someone (group DM)", "[image: a.png]")]);
});

scenario!(shows_a_ringing_call_once, |app| {
   let friend = app.user();
   let dm = app.dm_with(friend);
   let _ = app.called(dm, friend);
   let _ = app.rung_again(dm);
   let shown = shown(app);
   assert_eq!(shown.len(), 1, "{shown:?}");
   assert_eq!(shown[0].0, "Incoming call");
});

scenario!(sends_a_test_notification, |app| {
   app.setting("test").press();
   assert_eq!(shown(app).len(), 1);
});
