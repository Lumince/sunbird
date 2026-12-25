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

scenario!(does_nothing_when_no_file_is_picked, |app| {
   let mine = Message::new(900).in_channel(500).by(app.me());
   app.action().press(&mine);
   assert!(app.toasts().is_empty());

   // The closed picker leaves the message free for another try.
   app.pick_file("cat.png", b"png");
   app.action().press(&mine);
   assert_eq!(app.toasts()[0], "Uploading cat.png...");
});

scenario!(says_when_the_upload_fails, |app| {
   app.pick_file("cat.png", b"png");
   app.action()
      .press(&Message::new(900).in_channel(500).by(app.me()));
   let toasts = app.toasts();
   assert_eq!(toasts[0], "Uploading cat.png...");
   assert!(
      toasts
         .last()
         .is_some_and(|toast| toast.starts_with("Couldn't add it: ")),
      "{toasts:?}"
   );
});
