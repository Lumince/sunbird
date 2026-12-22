use phoenix_runtime::Tweak;
use plugin_harness::scenario;

scenario!(sizes_windows_again, |app| {
   assert_eq!(app.tweaks(), [Tweak::WindowFit]);
});
