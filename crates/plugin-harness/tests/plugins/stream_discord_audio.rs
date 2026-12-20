use phoenix_runtime::Tweak;
use plugin_harness::scenario;

scenario!(lets_discords_videos_into_screen_streams, |app| {
   assert_eq!(app.tweaks(), [Tweak::StreamDiscordAudio]);
});
