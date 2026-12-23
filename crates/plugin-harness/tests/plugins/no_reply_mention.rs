use phoenix_runtime::Tweak;
use plugin_harness::{
   Draft,
   Host,
   scenario,
};

scenario!(stops_a_reply_from_pinging, |app| {
   let sent = app
      .post(Draft::new("on it").replying_to(900))
      .expect("the reply is sent");

   if matches!(app.host(), Host::Android | Host::Ios) {
      assert_eq!(app.tweaks(), []);
      assert!(!sent.pings_reply());
   } else {
      // The reply bar starts with the ping off, so one that is on was meant.
      assert_eq!(app.tweaks(), [Tweak::ReplyPingOff]);
      assert!(sent.pings_reply());
   }
   assert_eq!(sent.content(), "on it");
});
