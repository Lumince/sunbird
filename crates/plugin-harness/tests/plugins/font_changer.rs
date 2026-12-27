use phoenix_runtime::Look;
use plugin_harness::{
   App,
   Host,
   scenario,
};

/// The main and code fonts that are on. The harness has Inter, Inter Display
/// and JetBrains Mono installed.
fn fonts(app: &App) -> (String, String) {
   let looks = app.looks();
   let [Look::Fonts { main, mono }] = &looks[..] else {
      panic!("one pair of fonts is on, not {looks:?}");
   };
   (main.clone(), mono.clone())
}

/// Presses the button labeled `label` in the open font list.
fn press(app: &App, label: &str) {
   let page = app.page();
   let at = page
      .buttons()
      .iter()
      .position(|button| *button == label)
      .unwrap_or_else(|| panic!("no {label} in {:?}", page.buttons()));
   page.press(at);
}

scenario!(sets_a_font_picked_from_the_list, |app| {
   // Phones pick a face from a list instead.
   if matches!(app.host(), Host::Android) {
      return;
   }

   app.setting("mono").press();
   assert_eq!(app.page().buttons(), [
      "Discord's default",
      "Inter",
      "Inter Display",
      "JetBrains Mono"
   ]);
   press(app, "JetBrains Mono");

   assert!(!app.page_open());
   assert_eq!(fonts(app), (String::new(), "JetBrains Mono".to_owned()));
   assert_eq!(app.setting("mono").description(), "Code font\nJetBrains Mono");
});

scenario!(finds_fonts_by_name, |app| {
   if matches!(app.host(), Host::Android) {
      return;
   }
   app.setting("main").press();

   app.page().type_text(0, "INT");
   assert_eq!(app.page().buttons(), ["Inter", "Inter Display"]);
   app.page().type_text(0, "comic sans");
   assert_eq!(app.page().texts(), ["No fonts found"]);
   app.page().type_text(0, "display");
   press(app, "Inter Display");

   assert_eq!(fonts(app).0, "Inter Display");
});

scenario!(
   goes_back_to_discords_font,
   storage = Some(r#"{"main":"Inter"}"#),
   |app| {
      if matches!(app.host(), Host::Android) {
         return;
      }
      assert_eq!(app.setting("main").description(), "Main font\nInter");

      app.setting("main").press();
      press(app, "Discord's default");

      assert_eq!(
         app.setting("main").description(),
         "Main font\nDiscord's default"
      );
   }
);

scenario!(
   leaves_out_a_picked_font_that_is_gone,
   storage = Some(r#"{"main":"Inter","mono":"Fira Code"}"#),
   |app| {
      if matches!(app.host(), Host::Android) {
         return;
      }

      app.wait_until("setting the fonts", |app| !app.looks().is_empty());

      assert_eq!(fonts(app), ("Inter".to_owned(), String::new()));
   }
);
