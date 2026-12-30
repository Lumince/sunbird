use std::time::Duration;

use phoenix_runtime::gateway::observe_send;
use plugin_harness::{
   App,
   scenario,
};

/// Discord sends the account's presence with `game` in it, `idle` when it
/// found the account idle by itself.
fn presence_idle(app: &App, game: Option<&str>, idle: bool) {
   let activities = game.map(|name| serde_json::json!({ "type": 0, "name": name }));
   let frame = serde_json::json!({
      "op": 3,
      "d": {
         "since": u64::from(idle) * 1_700_000_000_000,
         "status": if idle { "idle".to_owned() } else { app.status() },
         "afk": idle,
         "activities": Vec::from_iter(activities),
      },
   });
   let _ = observe_send(&frame.to_string());
   app.elapse(Duration::ZERO);
}

fn presence(app: &App, game: Option<&str>) {
   presence_idle(app, game, false);
}

scenario!(sets_do_not_disturb_for_a_game_and_goes_back, |app| {
   presence(app, None);
   assert_eq!(app.status(), "online");

   presence(app, Some("Celeste"));
   assert_eq!(app.status(), "dnd");
   presence(app, Some("Celeste"));

   presence(app, None);
   assert_eq!(app.status(), "online");
});

scenario!(keeps_a_status_picked_during_the_game, |app| {
   presence(app, Some("Celeste"));
   app.set_status("idle");
   presence(app, Some("Celeste"));
   assert_eq!(app.status(), "idle");

   presence(app, None);
   assert_eq!(app.status(), "idle");
});

scenario!(goes_back_when_the_setting_changed_during_the_game, |app| {
   presence(app, Some("Celeste"));
   app.setting("status").pick("idle");
   presence(app, None);
   assert_eq!(app.status(), "online");
});

scenario!(leaves_another_account_alone, |app| {
   let me = app.me();
   presence(app, Some("Celeste"));
   assert_eq!(app.status(), "dnd");

   app.accounts(me + 1, true);
   presence(app, None);
   assert_eq!(app.status(), "dnd");

   app.accounts(me, true);
   presence(app, None);
   assert_eq!(app.status(), "online");
});

scenario!(goes_back_when_turned_off_during_a_game, |app| {
   presence(app, Some("Celeste"));
   assert_eq!(app.status(), "dnd");
   app.turn(false);
   assert_eq!(app.status(), "online");
});

scenario!(waits_for_a_status_the_user_picked, |app| {
   presence_idle(app, Some("Celeste"), true);
   assert_eq!(app.status(), "online");
   presence(app, Some("Celeste"));
   assert_eq!(app.status(), "dnd");
});

scenario!(leaves_the_invisible_alone, |app| {
   app.set_status("invisible");
   presence(app, Some("Celeste"));
   assert_eq!(app.status(), "invisible");

   presence(app, None);
   app.setting("keep-invisible").switch(false);
   presence(app, Some("Celeste"));
   assert_eq!(app.status(), "dnd");
});

scenario!(skips_games_on_the_list, |app| {
   app.setting("ignored").text("my rpc\n");
   presence(app, Some("My RPC"));
   assert_eq!(app.status(), "online");

   presence(app, Some("Celeste"));
   assert_eq!(app.status(), "dnd");
});

// Discord closing doesn't stop the plugin, so what it kept is all that's left.
scenario!(
   goes_back_after_discord_closed_during_a_game,
   storage = Some(r#"{"before":{"before":"idle","set":"online"}}"#),
   |app| {
      presence(app, None);
      assert_eq!(app.status(), "idle");
   }
);
