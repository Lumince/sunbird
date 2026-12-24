use std::time::Duration;

use phoenix_runtime::gateway::observe_send;
use plugin_harness::{
   App,
   scenario,
};

/// Discord sends the account's presence with `game` in it and `status`, or
/// the one in its settings.
fn presence(app: &App, game: Option<&str>, status: Option<&str>) {
   let activities = game.map(|name| serde_json::json!({ "type": 0, "name": name }));
   let frame = serde_json::json!({
      "op": 3,
      "d": {
         "since": 0,
         "status": status.map_or_else(|| app.status(), str::to_owned),
         "afk": false,
         "activities": Vec::from_iter(activities),
      },
   });
   let _ = observe_send(&frame.to_string());
   app.elapse(Duration::from_secs(1));
}

scenario!(sets_do_not_disturb_for_a_game_and_goes_back, |app| {
   presence(app, None, None);
   assert_eq!(app.status(), "online");

   presence(app, Some("Celeste"), None);
   assert_eq!(app.status(), "dnd");
   presence(app, Some("Celeste"), None);

   presence(app, None, None);
   assert_eq!(app.status(), "online");
});

scenario!(keeps_a_status_picked_during_the_game, |app| {
   presence(app, Some("Celeste"), None);
   assert_eq!(app.status(), "dnd");

   presence(app, None, Some("idle"));
   assert_eq!(app.status(), "dnd");
});

scenario!(leaves_the_invisible_alone, |app| {
   presence(app, Some("Celeste"), Some("invisible"));
   assert_eq!(app.status(), "online");

   presence(app, None, None);
   app.setting("keep-invisible").switch(false);
   presence(app, Some("Celeste"), Some("invisible"));
   assert_eq!(app.status(), "dnd");
});

scenario!(skips_games_on_the_list, |app| {
   app.setting("ignored").text("my rpc\n");
   presence(app, Some("My RPC"), None);
   assert_eq!(app.status(), "online");

   presence(app, Some("Celeste"), None);
   assert_eq!(app.status(), "dnd");
});

scenario!(goes_back_after_discord_closed_during_a_game, |app| {
   presence(app, Some("Celeste"), None);
   assert_eq!(app.status(), "dnd");

   app.restart();
   presence(app, None, Some("dnd"));
   assert_eq!(app.status(), "online");
});
