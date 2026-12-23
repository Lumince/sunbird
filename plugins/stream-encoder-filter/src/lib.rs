use std::cell::RefCell;

use sunbird::plugin::tweaks::{
   Held,
   take,
};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "skipIntel",
      title = "Skip Intel Quick Sync",
      description = "Keep encoding off an Intel iGPU, like the UHD 770 next to an NVIDIA or AMD \
                     card. Leave it off if Intel is your only GPU.",
      default = true
   )]
   intel:  bool,
   #[setting(
      key = "skipAmd",
      title = "Skip AMD AMF",
      description = "Keep encoding off an AMD GPU, like a Ryzen iGPU next to an NVIDIA card.",
      default = false
   )]
   amd:    bool,
   #[setting(
      key = "skipNvidia",
      title = "Skip NVIDIA NVENC",
      description = "Keep encoding off an NVIDIA GPU.",
      default = false
   )]
   nvidia: bool,
}

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

impl Options {
   fn backends(&self) -> Vec<&'static str> {
      let mut backends = Vec::new();
      if self.intel {
         // Windows' own encoders run on the iGPU too, like for AV1 next to a
         // card that can't encode it. NVIDIA and AMD cards have theirs above.
         backends.extend(["intel-dx11", "intel-cpu", "wmf-gpu", "wmf-dx11"]);
      }
      if self.amd {
         backends.push("amd-dx11");
      }
      if self.nvidia {
         backends.extend(["nvidia-dx11", "nvidia-cuda", "nvidia-vulkan"]);
      }
      backends
   }

   fn apply(&self) -> Result<(), String> {
      HELD.set(None);
      let backends = self.backends();
      if backends.is_empty() {
         return Ok(());
      }
      let held = take(&sunbird_sdk::deny_encoders(&backends))
         .map_err(|err| format!("Encoder filter unavailable: {}", err.name()))?;
      HELD.set(Some(held));
      Ok(())
   }
}

struct StreamEncoderFilter;

#[sunbird_sdk::plugin(
   platform: "windows",
   settings: Options,
   grants: [],
   description: "Keeps Go Live and camera encoding off the GPUs you pick, so a stream doesn't \
                 stutter while Discord copies frames to an iGPU. Changes apply when Discord \
                 next starts",
   version: "1.0.1",
   author: "Lumince",
   enabled: false,
)]
impl Plugin for StreamEncoderFilter {
   async fn init() -> Result<(), String> {
      Options::load().apply()
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      if let Err(error) = options.apply() {
         sunbird::plugin::log::write(sunbird::plugin::log::Level::Warn, &error);
      }
   }
}
