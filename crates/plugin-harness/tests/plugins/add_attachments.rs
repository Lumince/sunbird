use plugin_harness::{
   Message,
   scenario,
};

scenario!(shows_only_on_my_own_messages, |app| {
   let row = app.action();
   assert_eq!(row.label(), "Add Attachments");
   assert!(row.shown_on(&Message::new(900).by(app.me())));
   assert!(!row.shown_on(&Message::new(901)));
});

scenario!(types_attach_for_the_picker, |app| {
   app.action()
      .press(&Message::new(900).in_channel(500).by(app.me()));
   assert_eq!(app.toasts(), ["Press Enter to pick a file"]);
});
