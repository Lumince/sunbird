//! Hides the device menus beside the account row's microphone and headphones
//! buttons, for a plainer voice panel like Vencord's UserActivityRedesign.

use std::cell::RefCell;

use sunbird::plugin::{
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      hide,
   },
};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "input",
      title = "Hide the microphone menu",
      description = "The arrow beside the microphone button that picks an input device",
      default = true
   )]
   input:  bool,
   #[setting(
      key = "output",
      title = "Hide the headphones menu",
      description = "The arrow beside the headphones button that picks an output device",
      default = true
   )]
   output: bool,
}

thread_local! {
   static HELD: RefCell<Vec<(&'static str, Held)>> = const { RefCell::new(Vec::new()) };
}

fn sync(options: &Options) {
   let wanted: Vec<&str> = [
      (options.input, "account.input-menu"),
      (options.output, "account.output-menu"),
   ]
   .into_iter()
   .filter_map(|(on, id)| on.then_some(id))
   .collect();

   HELD.with_borrow_mut(|held| {
      held.retain(|(id, _)| wanted.contains(id));
      for id in wanted {
         if held.iter().any(|(known, _)| *known == id) {
            continue;
         }
         match hide(id) {
            Ok(handle) => held.push((id, handle)),
            Err(err) => write(Level::Info, &format!("{id}: {}", err.name())),
         }
      }
   });
}

struct HideDeviceMenus;

#[sunbird_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [],
   description: "Hides the device menus beside the microphone and headphones buttons",
   version: "1.0.0",
   author: "Lumince",
   enabled: false,
   min_sunbird: "2026.12.30.1209",
)]
impl Plugin for HideDeviceMenus {
   async fn init() -> Result<(), String> {
      sync(&Options::load());
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      sync(&options);
   }
}
