//! Saves files people send straight to the Downloads folder, like Vencord's
//! `DirectFileDownload`. Pictures and videos have Discord's own Save, and keep
//! opening in the browser from Open Link.

use std::cell::RefCell;

use sunbird::plugin::{
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      take,
   },
};
use sunbird_sdk::Tweak;

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

struct DirectFileDownload;

#[sunbird_sdk::plugin(
   platform: "windows",
   grants: [],
   description: "Saves files from chat straight to your Downloads folder instead of opening your \
                 browser (Windows)",
   version: "1.0.0",
   author: "Lumince",
   enabled: false,
)]
impl Plugin for DirectFileDownload {
   async fn init() -> Result<(), String> {
      match take(Tweak::SaveFiles.name()) {
         Ok(held) => HELD.set(Some(held)),
         Err(err) => {
            write(
               Level::Warn,
               &format!("files keep opening in the browser here: {}", err.name()),
            );
         },
      }
      Ok(())
   }
}
