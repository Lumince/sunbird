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

struct StreamDiscordAudio;

#[sunbird_sdk::plugin(
   platform: "windows",
   grants: [],
   description: "Lets people watching you stream your screen hear videos you play in Discord. \
                 Calls, streams you watch and soundboard sounds stay out of the stream, while \
                 Discord's notification and call sounds, like join chimes, come through. \
                 Reaches your next stream",
   version: "1.0.0",
   author: "Lumince",
   enabled: false,
)]
impl Plugin for StreamDiscordAudio {
   async fn init() -> Result<(), String> {
      match take(Tweak::StreamDiscordAudio.name()) {
         Ok(held) => HELD.set(Some(held)),
         Err(err) => {
            write(
               Level::Warn,
               &format!("Discord's videos stay out of streams here: {}", err.name()),
            )
         },
      }
      Ok(())
   }
}
