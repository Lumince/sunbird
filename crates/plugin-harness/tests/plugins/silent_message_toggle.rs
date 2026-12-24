use phoenix_runtime::MountSlot;
use plugin_harness::{
   App,
   Draft,
   Host,
   scenario,
};

scenario!(sends_a_prefixed_message_silently, |app| {
   let sent = app
      .post(Draft::new("!s hello"))
      .expect("the message is sent");

   assert!(sent.silent());
   assert_eq!(sent.content(), "hello");
});

scenario!(notifies_for_the_message_after_a_silent_one, |app| {
   let _silent = app.post(Draft::new("!s hello"));

   let sent = app.post(Draft::new("hello")).expect("the message is sent");

   assert!(!sent.silent());
});

scenario!(silences_everything_when_set_to, |app| {
   app.setting("always").switch(true);

   let sent = app.post(Draft::new("hello")).expect("the message is sent");

   assert!(sent.silent());
});

scenario!(preview_does_not_consume_a_pending_silent_send, |app| {
   assert_eq!(app.send("!s first").as_deref(), Some("first"));
   assert_eq!(app.rehearse("plain").as_deref(), Some("plain"));
   assert!(app.post(Draft::new("first")).unwrap().silent());
   assert_eq!(app.rehearse("!s second").as_deref(), Some("second"));
   assert!(!app.post(Draft::new("ordinary")).unwrap().silent());
});

/// Phones have no chat bar button.
fn has_button(app: &App) -> bool {
   !matches!(app.host(), Host::Android | Host::Ios)
}

fn silent(app: &App) -> bool {
   app.post(Draft::new("hello"))
      .expect("the message is sent")
      .silent()
}

scenario!(the_button_silences_one_message, |app| {
   if !has_button(app) {
      return;
   }
   let button = || app.button(MountSlot::ComposerActions);
   assert_eq!(button().label(), "Silent messages (off)");

   button().press();
   assert_eq!(button().label(), "Silent messages (on)");

   assert!(silent(app));
   assert_eq!(button().label(), "Silent messages (off)");
   assert!(!silent(app));
});

scenario!(the_button_stays_on_when_set_to, |app| {
   if !has_button(app) {
      return;
   }
   app.setting("auto_off").switch(false);
   app.button(MountSlot::ComposerActions).press();

   assert!(silent(app));
   assert!(silent(app));
   app.button(MountSlot::ComposerActions).press();
   assert!(!silent(app));
});

scenario!(the_button_turns_off_always, |app| {
   if !has_button(app) {
      return;
   }
   app.setting("always").switch(true);
   assert_eq!(
      app.button(MountSlot::ComposerActions).label(),
      "Silent messages (on)"
   );

   app.button(MountSlot::ComposerActions).press();

   assert!(!silent(app));
});
