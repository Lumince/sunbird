use phoenix_runtime::Tweak;
use plugin_harness::{
   Host,
   scenario,
};

scenario!(typing_dots_are_opt_in_and_independent_of_fade, |app| {
   assert_eq!(app.tweaks(), [Tweak::NoAnimationMessageFade]);
   app.setting("messageFade").switch(false);
   assert!(app.tweaks().is_empty());

   app.setting("typingDots").switch(true);
   if matches!(app.host(), Host::Windows | Host::Linux) {
      assert_eq!(app.tweaks(), [Tweak::NoAnimationTypingDots]);
   } else {
      assert!(app.tweaks().is_empty());
   }
   app.setting("typingDots").switch(false);
   assert!(app.tweaks().is_empty());
});

scenario!(call_tiles_are_opt_in, |app| {
   if !matches!(app.host(), Host::Windows | Host::Linux) {
      return;
   }
   app.setting("messageFade").switch(false);
   assert_eq!(app.tweaks(), []);
   app.setting("callTiles").switch(true);
   assert_eq!(app.tweaks(), [Tweak::NoAnimationCallTiles]);
   app.setting("callTiles").switch(false);
   assert_eq!(app.tweaks(), []);
});
