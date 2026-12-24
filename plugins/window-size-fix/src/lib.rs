//! Opens a popped-out window where the last one was left, keeps Discord's
//! maximized windows above the taskbar, as regular Discord's do, has a window
//! that opens maximized take its size again, and has Discord open on screen
//! after it was closed while minimized. Off until turned on.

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

struct WindowSizeFix;

#[sunbird_sdk::plugin(
   platform: "windows",
   grants: [],
   description: "Opens a popped-out stream where you left the last one, keeps maximized windows \
                 above the taskbar, and doesn't open Discord minimized because it was closed \
                 that way (Windows)",
   version: "0.2.0",
   author: "Lumince",
   enabled: false,
)]
impl Plugin for WindowSizeFix {
   async fn init() -> Result<(), String> {
      match take(Tweak::WindowFit.name()) {
         Ok(held) => HELD.set(Some(held)),
         Err(err) => {
            write(Level::Warn, &format!("windows keep their size here: {}", err.name()));
         },
      }
      Ok(())
   }
}
