use phoenix_runtime::Tweak;
use plugin_harness::scenario;

scenario!(keeps_the_typing_dots_still, |app| {
   assert_eq!(app.tweaks(), [Tweak::NoAnimationTypingDots]);
});
