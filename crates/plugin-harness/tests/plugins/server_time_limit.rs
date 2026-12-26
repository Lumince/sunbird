use plugin_harness::{
   App,
   scenario,
};

const LIMITED: &str = r#"{"config":{"limits":{"900":45},"access":"none"}}"#;

fn press(app: &App, label: &str) {
   let page = app.page();
   let at = page
      .buttons()
      .iter()
      .position(|button| *button == label)
      .unwrap_or_else(|| panic!("no {label} in {:?}", page.buttons()));
   page.press(at);
}

/// Whether the open settings list a server with its 45 minutes left.
fn limited(app: &App) -> bool {
   app.page()
      .texts()
      .iter()
      .any(|text| text.starts_with("Used ") && text.ends_with("45m 00s left"))
}

scenario!(
   removes_a_server_with_its_cross,
   storage = Some(LIMITED),
   |app| {
      app.setting("options").press();
      assert!(limited(app), "{:?}", app.page().texts());

      press(app, "Remove");
      assert!(app.page().texts().contains(&"No limits yet."));
      press(app, "Save");

      app.setting("options").press();
      assert!(app.page().texts().contains(&"No limits yet."));
   }
);

scenario!(
   saves_when_closed,
   storage = Some(LIMITED),
   |app| {
      app.setting("options").press();
      press(app, "Remove");
      app.page().dismiss();

      app.setting("options").press();
      assert!(app.page().texts().contains(&"No limits yet."));
   }
);

scenario!(
   keeps_a_removed_server_when_canceled,
   storage = Some(LIMITED),
   |app| {
      app.setting("options").press();
      press(app, "Remove");
      press(app, "Cancel");

      app.setting("options").press();
      assert!(limited(app), "{:?}", app.page().texts());
   }
);

scenario!(
   shows_only_the_picked_access_controls_fields,
   storage = Some(LIMITED),
   |app| {
      app.setting("options").press();
      let math = |app: &App| app.page().texts().contains(&"Math difficulty");
      assert!(!math(app));

      app.page().pick(0, "math");
      assert!(math(app));
      app.page().pick(0, "passcode");
      assert!(!math(app));
      press(app, "Save");
      assert!(app.page().texts().contains(&"Set a passcode first."));
   }
);

scenario!(
   shows_a_toggle_as_it_was_clicked,
   storage = Some(LIMITED),
   |app| {
      app.setting("options").press();

      app.page().turn(1, true);

      assert_eq!(app.page().toggles(), [
         ("Mute blocked servers until midnight", false),
         ("Lock these settings while a server is blocked", true),
      ]);
   }
);

scenario!(opens_with_a_passcode_typed_with_a_space, |app| {
   let says = |words: &str| app.page().texts().iter().any(|text| text.contains(words));
   app.setting("options").press();
   if says("Solve this problem") {
      let page = app.page();
      let texts = page.texts();
      let shown = texts.iter().find_map(|text| text.strip_suffix(" = ?")).expect("a problem");
      let (a, rest) = shown.split_once(" × ").expect("a product");
      let (b, c) = rest.split_once(" + ").expect("a sum");
      let [a, b, c] = [a, b, c].map(|number| number.parse::<u32>().unwrap());
      page.type_text(0, &(a * b + c).to_string());
      press(app, "OK");
   }
   app.page().pick(0, "passcode");
   for input in [1, 2] {
      app.page().type_text(input, "hunter22 ");
   }
   press(app, "Save");

   app.setting("options").press();
   assert!(says("Enter your passcode"));
   app.page().type_text(0, "hunter22");
   press(app, "OK");
   assert!(says("Server limits"));
});
