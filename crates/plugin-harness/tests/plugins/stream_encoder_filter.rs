use phoenix_runtime::Tweak;
use plugin_harness::scenario;

fn skipping(list: &str) -> Vec<Tweak> {
   vec![Tweak::DenyEncoders(list.parse().unwrap())]
}

scenario!(skips_intel_quick_sync_until_set, |app| {
   assert_eq!(app.tweaks(), skipping("intel-dx11,intel-cpu,wmf-gpu,wmf-dx11"));

   app.setting("skipAmd").switch(true);
   assert_eq!(app.tweaks(), skipping("intel-dx11,intel-cpu,wmf-gpu,wmf-dx11,amd-dx11"));

   app.setting("skipIntel").switch(false);
   app.setting("skipAmd").switch(false);
   assert!(app.tweaks().is_empty());
});

scenario!(keeps_the_chosen_encoders_after_a_restart, |app| {
   app.setting("skipNvidia").switch(true);
   app.restart();
   assert_eq!(
      app.tweaks(),
      skipping("intel-dx11,intel-cpu,wmf-gpu,wmf-dx11,nvidia-dx11,nvidia-cuda,nvidia-vulkan")
   );
});
