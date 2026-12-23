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

fn reactors(app: &App, emoji: &str, kind: u8, limit: usize, names: &[&str]) {
   let users = names
      .iter()
      .enumerate()
      .map(|(index, name)| json!({ "id": (index + 50).to_string(), "username": "x", "global_name": name }))
      .collect::<Vec<_>>();
   app.reply_with(
      Api::Other {
         method: Method::Get,
         path:   format!("/channels/1/messages/{MESSAGE}/reactions/{emoji}?limit={limit}&type={kind}"),
      },
      200,
      &users,
   );
}

fn line(app: &App) -> Option<String> {
   app.decorations(Decoration::MessageContentMarkup, MESSAGE)
      .first()
      .map(phoenix_runtime::Rendered::text)
}

fn wait_for(app: &App, text: &str) {
   app.wait_until(text, |app| line(app).as_deref() == Some(text));
}

scenario!(names_who_reacted, |app| {
   reactors(app, "%F0%9F%91%8D", 0, 5, &["Ann", "Bo_b"]);
   reactors(app, "blob:7", 0, 5, &["Cy"]);
   app.draw_message(
      &Message::new(MESSAGE).reacted("👍", None, 9, 0).reacted("blob", Some(7), 1, 0),
   );
   wait_for(app, r"-# 👍 Ann, Bo\_b +7  •  <:blob:7> Cy");
});

scenario!(names_super_reactions_after_the_others, |app| {
   reactors(app, "%F0%9F%91%8D", 0, 5, &["Ann"]);
   app.reply_with(
      Api::Other {
         method: Method::Get,
         path:   format!("/channels/1/messages/{MESSAGE}/reactions/%F0%9F%91%8D?limit=4&type=1"),
      },
      200,
      &[json!({ "id": "80", "username": "dee", "global_name": null })],
   );
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 1, 1));
   wait_for(app, "-# 👍 Ann, dee");
});

scenario!(asks_again_when_a_reaction_changes, |app| {
   reactors(app, "%F0%9F%91%8D", 0, 5, &["Ann"]);
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 1, 0));
   wait_for(app, "-# 👍 Ann");

   reactors(app, "%F0%9F%91%8D", 0, 5, &["Ann", "Bob"]);
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 2, 0));
   app.gateway_json(
      Event::MessageReactionAdd,
      &json!({
         "user_id": "51", "message_id": MESSAGE.to_string(), "channel_id": "1",
         "emoji": { "id": null, "name": "👍" }, "burst": false, "type": 0
      })
      .to_string(),
   );
   wait_for(app, "-# 👍 Ann, Bob");
});

scenario!(the_last_reaction_takes_the_line_with_it, |app| {
   reactors(app, "%F0%9F%91%8D", 0, 5, &["Ann"]);
   app.draw_message(&Message::new(MESSAGE).reacted("👍", None, 1, 0));
   wait_for(app, "-# 👍 Ann");

   app.draw_message(&Message::new(MESSAGE));
   app.gateway_json(
      Event::MessageReactionRemoveAll,
      &json!({ "message_id": MESSAGE.to_string(), "channel_id": "1" }).to_string(),
   );
   app.wait_until("nothing", |app| line(app).is_none());
});

scenario!(a_message_without_reactions_asks_nothing, |app| {
   app.draw_message(&Message::new(MESSAGE));
   assert_eq!(line(app), None);
   assert_eq!(app.requests(), []);
});
