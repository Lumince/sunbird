use plugin_harness::{
   App,
   scenario,
};
use serde_json::{
   Value,
   json,
};

const APP: &str = "123456789012345678";

fn shown(app: &App, wanted: impl Fn(&Value) -> bool) -> Value {
   app.wait_for_activity(|activities| {
      activities
         .last()
         .and_then(Option::as_ref)
         .is_some_and(&wanted)
   });
   app.activities().pop().flatten().expect("an activity is up")
}

scenario!(shows_what_the_settings_say, |app| {
   app.setting("appName").text("A Game");
   app.setting("details").text("Level 3");
   app.setting("type").pick("3");
   app.setting("timestampMode").pick("custom");
   app.setting("startTime").text("1700000000");
   app.setting("imageBig").text("cover");
   app.setting("imageSmallTooltip").text("no image to hover");
   app.setting("buttonOneText").text("Site");
   app.setting("buttonOneURL").text("https://example.com");
   app.setting("buttonTwoText").text("Bad");
   app.setting("buttonTwoURL").text("example.com");
   app.setting("appID").text(APP);

   let activity = shown(app, |activity| activity["name"] == "A Game");

   assert_eq!(activity["type"], 3);
   assert_eq!(activity["details"], "Level 3");
   assert_eq!(activity.get("state"), None);
   assert_eq!(activity["timestamps"], json!({ "start": 1_700_000_000_000_u64 }));
   assert_eq!(activity["assets"], json!({ "large_image": "cover" }));
   assert_eq!(
      activity["buttons"],
      json!([{ "label": "Site", "url": "https://example.com" }])
   );
});

scenario!(takes_the_activity_down_without_an_application, |app| {
   assert!(app.activities().is_empty());
   app.setting("appID").text(APP);
   let _ = shown(app, |activity| activity["type"] == 0);

   app.setting("appID").text("");

   app.wait_for_activity(|activities| activities.last().is_some_and(Option::is_none));
});
