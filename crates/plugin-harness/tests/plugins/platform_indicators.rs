use plugin_harness::{
   App,
   scenario,
};

fn asked(app: &App) -> usize {
   phoenix_runtime::offer_pending_restart();
   app.elapse(std::time::Duration::from_millis(300));
   app.trace()
      .iter()
      .filter(|line| line.starts_with("choose Some(\"Restart Discord?\")"))
      .count()
}

// It is off by default, so the harness turned it on after Discord started.
scenario!(asks_for_a_restart_only_when_turned_on_later, |app| {
   assert_eq!(asked(app), 1);
   assert_eq!(asked(app), 1, "asked once");
   app.turn(false);
   assert_eq!(asked(app), 1, "off needs none");
   app.turn(true);
   app.turn(false);
   assert_eq!(asked(app), 1, "turned off again");
   app.turn(true);
   assert_eq!(asked(app), 2);
});

// A reload would lose who is on what, which Discord sends as it signs in.
scenario!(keeps_running_when_every_plugin_is_reloaded, |app| {
   assert_eq!(asked(app), 1);
   phoenix_runtime::reload_all();
   assert_eq!(asked(app), 1);
});
