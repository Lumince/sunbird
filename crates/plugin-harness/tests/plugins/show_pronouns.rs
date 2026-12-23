use phoenix_runtime::Decoration;
use plugin_harness::{
   Api,
   App,
   scenario,
};
use serde_json::json;

const SOMEONE: u64 = 700;

fn shown(app: &App) -> Option<String> {
   app.decorations(Decoration::AuthorName, SOMEONE)
      .first()
      .map(phoenix_runtime::Rendered::text)
}

fn profile(app: &App, status: u16) {
   let body = json!({ "user_profile": { "pronouns": "they/them" } });
   app.reply_with(Api::Profile { user: SOMEONE }, status, &body);
}

scenario!(loads_the_pronouns_of_someone_in_chat, |app| {
   profile(app, 200);
   app.wait_until("the pronouns", |app| shown(app).as_deref() == Some("• they/them"));
   for _ in 0..3 {
      let _ = shown(app);
   }
   assert_eq!(app.requests(), [Api::Profile { user: SOMEONE }]);
});

scenario!(asks_once_about_a_profile_it_may_not_see, |app| {
   profile(app, 403);
   app.wait_until("the request", |app| {
      assert_eq!(shown(app), None);
      !app.requests().is_empty()
   });
   assert_eq!(shown(app), None);
   assert_eq!(app.requests().len(), 1);
});

scenario!(asks_nothing_when_turned_off, |app| {
   app.setting("loadProfiles").switch(false);
   profile(app, 200);
   assert_eq!(shown(app), None);
   assert_eq!(app.requests(), []);
});
