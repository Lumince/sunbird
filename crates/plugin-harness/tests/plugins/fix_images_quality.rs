use phoenix_runtime::Tweak;
use plugin_harness::scenario;

scenario!(loads_photos_without_loss, |app| {
   assert_eq!(app.tweaks(), [Tweak::LosslessImages]);
});

scenario!(goes_back_with_the_plugin_off, |app| {
   app.turn(false);
   assert_eq!(app.tweaks(), []);
});
