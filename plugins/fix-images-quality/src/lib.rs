//! Loads photos in chat without the extra compression Discord gives them, like
//! Vencord's FixImagesQuality. Discord already picks the size for the screen,
//! so only the compression is left to turn off.

use std::cell::RefCell;

use sunbird::plugin::tweaks::{
   Held,
   take,
};
use sunbird_sdk::Tweak;

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct FixImagesQuality;

#[sunbird_sdk::plugin(
   platform: ["windows-x86_64", "linux-x86_64"],
   grants: [],
   description: "Loads photos in chat without the extra compression Discord gives them, so they look as sharp as the original at the size shown",
   version: "1.0.0",
   author: "Lumince",
)]
impl Plugin for FixImagesQuality {
   async fn init() -> Result<(), String> {
      HELD.set(Some(
         take(Tweak::LosslessImages.name()).map_err(|err| err.name().to_owned())?,
      ));
      Ok(())
   }
}
