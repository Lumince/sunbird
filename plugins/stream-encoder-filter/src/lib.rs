use std::cell::RefCell;

use sunbird::plugin::tweaks::{
   Held,
   take,
};

use sunbird_sdk::Tweak;

#[derive(Clone, Copy, sunbird_sdk::Choice)]
enum Effort {
   #[choice(value = "auto", label = "Discord's choice")]
   Auto,
   #[choice(value = "balanced", label = "Balanced")]
   Balanced,
   #[choice(value = "fast", label = "Fast")]
   Fast,
   #[choice(value = "fastest", label = "Fastest")]
   Fastest,
}

impl Effort {
   const fn tweak(self) -> Option<Tweak> {
      match self {
         Self::Auto => None,
         Self::Balanced => Some(Tweak::NvencBalanced),
         Self::Fast => Some(Tweak::NvencFast),
         Self::Fastest => Some(Tweak::NvencFastest),
      }
   }
}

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
   #[setting(
      key = "nvidiaEffort",
      title = "NVIDIA encoder effort",
      description = "Pick a lighter one if Video Encode in Task Manager sits at 100% while you \
                     stream. The lighter it is, the smoother the stream, with a bit less detail \
                     in fast motion. Applies when Discord next starts.",
      default = Effort::Auto
   )]
   effort: Effort,
}

thread_local! {
   static HELD: RefCell<Vec<Held>> = const { RefCell::new(Vec::new()) };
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
      HELD.take();
      let backends = self.backends();
      if !backends.is_empty() {
         let held = take(&sunbird_sdk::deny_encoders(&backends))
            .map_err(|err| format!("Encoder filter unavailable: {}", err.name()))?;
         HELD.with_borrow_mut(|all| all.push(held));
      }
      if let Some(tweak) = self.effort.tweak() {
         let held = take(tweak.name())
            .map_err(|err| format!("NVIDIA encoder effort unavailable: {}", err.name()))?;
         HELD.with_borrow_mut(|all| all.push(held));
      }
      Ok(())
   }
}

struct StreamEncoderFilter;

#[sunbird_sdk::plugin(
   platform: "windows",
   settings: Options,
   grants: [],
   description: "Keeps Go Live and camera encoding off the GPUs you pick, and can make NVIDIA's \
                 encoder work less, so a stream doesn't stutter. Changes apply when Discord \
                 next starts",
   version: "1.1.0",
   min_sunbird: "2026.12.27.2349",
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
