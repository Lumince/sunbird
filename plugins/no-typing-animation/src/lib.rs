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

struct NoTypingAnimation;

#[sunbird_sdk::plugin(
   platform: ["windows-x86_64", "linux-x86_64"],
   grants: [],
   description: "Keeps the typing indicator's dots still instead of pulsing",
   version: "1.1.0",
   author: "Lumince",
)]
impl Plugin for NoTypingAnimation {
   async fn init() -> Result<(), String> {
      match take(Tweak::NoAnimationTypingDots.name()) {
         Ok(held) => HELD.set(Some(held)),
         Err(err) => {
            write(
               Level::Warn,
               &format!("typing dots keep pulsing here: {}", err.name()),
            )
         },
      }
      Ok(())
   }
}
