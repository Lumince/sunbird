use phoenix_runtime::Decoration;
use plugin_harness::{
   Api,
   App,
   Event,
   Message,
   Method,
   scenario,
};
use serde_json::json;

const MESSAGE: u64 = 900;

fn reactors(app: &App, emoji: &str, avatars: &[Option<&str>]) {
   let users = avatars
      .iter()
      .enumerate()
      .map(|(index, avatar)| json!({ "id": (index + 50).to_string(), "username": "x", "avatar": avatar }))
      .collect::<Vec<_>>();
   app.reply_with(
      Api::Other {
         method: Method::Get,
         path:   format!("/channels/1/messages/{MESSAGE}/reactions/{emoji}?limit=5&type=0"),
      },
      200,
      &users,
   );
}

fn drawn(app: &App) -> Vec<String> {
   app.decorations(Decoration::MessageReactions, MESSAGE)
      .iter()
      .flat_map(|rendered| &rendered.pieces)
      .map(|piece| piece.text.clone())
      .collect()
}

fn wait_for(app: &App, pieces: &[&str]) {
   app.wait_until("the avatars", |app| drawn(app) == pieces);
}

scenario!(shows_who_reacted, |app| {
   reactors(app, "%F0%9F%91%8D", &[Some("aa"), None]);
   reactors(app, "blob:7", &[Some("bb")]);
   app.draw_message(
      &Message::new(MESSAGE).reacted("👍", None, 9, 0).reacted("blob", Some(7), 1, 0),
   );
   wait_for(app, &["👍 50:aa 51: +7", "7 50:bb"]);
});

scenario!(leaves_super_reactions_out, |app| {
   reactors(app, "%F0%9F%91%8D", &[Some("aa")]);
   app.draw_message(
      &Message::new(MESSAGE).reacted("👍", None, 1, 1).reacted("🔥", None, 0, 2),
   );
   wait_for(app, &["👍 50:aa"]);
});

scenario!(asks_again_when_a_reaction_changes, |app| {
   reactors(app, "%F0%9F%91%8D", &[Some("aa")]);
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 1, 0));
   wait_for(app, &["👍 50:aa"]);

   reactors(app, "%F0%9F%91%8D", &[Some("aa"), Some("bb")]);
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 2, 0));
   app.gateway_json(
      Event::MessageReactionAdd,
      &json!({
         "user_id": "51", "message_id": MESSAGE.to_string(), "channel_id": "1",
         "emoji": { "id": null, "name": "👍" }, "burst": false, "type": 0
      })
      .to_string(),
   );
   wait_for(app, &["👍 50:aa 51:bb"]);
});

scenario!(the_last_reaction_takes_the_avatars_with_it, |app| {
   reactors(app, "%F0%9F%91%8D", &[Some("aa")]);
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 1, 0));
   wait_for(app, &["👍 50:aa"]);

   app.draw_message(&Message::new(MESSAGE));
   app.gateway_json(
      Event::MessageReactionRemoveAll,
      &json!({ "message_id": MESSAGE.to_string(), "channel_id": "1" }).to_string(),
   );
   wait_for(app, &[]);
});

scenario!(a_message_without_reactions_asks_nothing, |app| {
   app.draw_message(&Message::new(MESSAGE));
   assert_eq!(drawn(app), [""; 0]);
   assert_eq!(app.requests(), []);
});

scenario!(a_reaction_discord_draws_late_still_shows, |app| {
   reactors(app, "%F0%9F%91%8D", &[Some("aa")]);
   app.draw_message(&Message::new(MESSAGE));
   app.gateway_json(
      Event::MessageReactionAdd,
      &json!({
         "user_id": "50", "message_id": MESSAGE.to_string(), "channel_id": "1",
         "emoji": { "id": null, "name": "👍" }, "burst": false, "type": 0
      })
      .to_string(),
   );
   wait_for(app, &[]);
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 1, 0));
   wait_for(app, &["👍 50:aa"]);
});

scenario!(asks_again_after_a_failure, |app| {
   let path = format!("/channels/1/messages/{MESSAGE}/reactions/%F0%9F%91%8D?limit=5&type=0");
   app.reply_with(Api::Other { method: Method::Get, path }, 500, &json!({}));
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 1, 0));
   wait_for(app, &[]);
   reactors(app, "%F0%9F%91%8D", &[Some("aa")]);
   wait_for(app, &["👍 50:aa"]);
});
