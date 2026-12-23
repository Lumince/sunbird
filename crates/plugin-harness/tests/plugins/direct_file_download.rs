use phoenix_runtime::Tweak;
use plugin_harness::scenario;

scenario!(saves_sent_files, |app| {
   assert_eq!(app.tweaks(), [Tweak::SaveFiles]);
});
