use std::cell::RefCell;

use sunbird::plugin::{
   discord::{
      FavoritesError,
      favorite_emojis,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      sleep,
   },
   ui::{
      FavoriteEmojis,
      set_favorite_emojis,
   },
};
use sunbird_sdk::Event;

#[derive(Default)]
struct Held {
   favorites:     Option<FavoriteEmojis>,
   subscriptions: Vec<Subscription>,
}

thread_local! {
   static HELD: RefCell<Held> = RefCell::new(Held::default());
}

/// Fetches the account's favorite emoji from Discord and puts them first.
/// Returns whether the settings could be read.
async fn refresh() -> bool {
   let emojis = match favorite_emojis().await {
      Ok(emojis) => emojis,
      Err(FavoritesError::NoSessionYet) => return false,
      Err(_) => return true,
   };
   HELD.with_borrow_mut(|held| {
      held.favorites = None;
      if !emojis.is_empty() {
         held.favorites = set_favorite_emojis(&emojis).ok();
      }
   });
   true
}

/// Waits for Discord's session to be ready, up to a minute, then fetches the
/// favorites.
async fn wait_for_session() {
   for _ in 0..120 {
      sleep(500).await;
      if refresh().await {
         return;
      }
   }
}

struct FavoriteEmojiFirst;

#[sunbird_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Puts your favorite emoji first in the emoji autocomplete",
   version: "0.1.0",
   author: "Lia Milenakos",
   platform: "desktop",
   min_sunbird: "2026.12.21.1347",
)]
impl Plugin for FavoriteEmojiFirst {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let subscriptions = [Event::Ready, Event::UserSettingsProtoUpdate]
         .into_iter()
         .filter_map(|event| subscribe(0, event.name(), all).ok())
         .collect();
      HELD.with_borrow_mut(|held| held.subscriptions = subscriptions);
      if !refresh().await {
         defer(0, 0);
      }
      Ok(())
   }

   async fn gateway_event(_tag: u32, _payload: &Payload) {
      if !refresh().await {
         defer(0, 0);
      }
   }

   async fn deferred(_tag: u32, _id: u64) {
      wait_for_session().await;
   }
}
