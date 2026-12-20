//! Keeps a server's invites paused until you resume them, a port of
//! PauseInvitesForever for Vencord. Discord's own Pause Invites lasts a day at
//! most. Once it succeeds, this also turns on the server's `INVITES_DISABLED`
//! feature, which has no end, and turns it off again when the invites are
//! resumed there.

use std::cell::RefCell;

use sunbird::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
      get,
      observe,
   },
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::Body,
   json::Value,
   log::{
      Level,
      write,
   },
   ui::toast,
};

const FEATURE: &str = "INVITES_DISABLED";

thread_local! {
   static HOOK: RefCell<Option<Interceptor>> = const { RefCell::new(None) };
}

/// The server id in `/guilds/{id}/incident-actions`.
fn guild_of(path: &str) -> Option<&str> {
   let rest = path.strip_prefix("/guilds/")?;
   let (id, tail) = rest.split_once('/')?;
   (tail.starts_with("incident-actions")
      && !id.is_empty()
      && id.bytes().all(|b| b.is_ascii_digit()))
   .then_some(id)
}

/// The server's features with `FEATURE` added or taken out, or none when it
/// already is as wanted.
fn features(guild: &Value, paused: bool) -> Option<Vec<String>> {
   let mut list = guild
      .get("features")?
      .items()
      .iter()
      .filter_map(Value::text)
      .collect::<Vec<_>>();
   let has = list.iter().any(|feature| feature == FEATURE);
   if has == paused {
      return None;
   }
   if paused {
      list.push(FEATURE.to_owned());
   } else {
      list.retain(|feature| feature != FEATURE);
   }
   Some(list)
}

fn json_list(list: &[String]) -> String {
   let items = list
      .iter()
      .map(|item| format!("\"{}\"", item.replace('\\', "\\\\").replace('"', "\\\"")))
      .collect::<Vec<_>>();
   format!("{{\"features\":[{}]}}", items.join(","))
}

/// Matches the server's feature to whether its invites are paused now.
async fn follow(guild: &str, paused: bool) {
   let res = match get(format!("/guilds/{guild}")).await {
      Ok(res) if res.status == 200 => res,
      Ok(res) => {
         write(Level::Warn, &format!("server: HTTP {}", res.status));
         return;
      },
      Err(err) => {
         write(Level::Warn, &format!("server: {}", err.name()));
         return;
      },
   };
   let Some(list) = Value::parse(&res.body).and_then(|server| features(&server, paused)) else {
      return;
   };
   let sent = send(Write {
      method: WriteMethod::Patch,
      path:   format!("/guilds/{guild}"),
      body:   Some(json_list(&list)),
   })
   .await;
   match sent {
      Ok(res) if (200..300).contains(&res.status) => {
         if paused {
            toast("Invites stay paused until you resume them");
         }
      },
      Ok(res) => {
         write(Level::Warn, &format!("feature change: HTTP {}", res.status));
         if paused {
            toast("Discord wouldn't keep the invites paused, so they resume when the pause ends");
         }
      },
      Err(err) => write(Level::Warn, &format!("feature change: {}", err.name())),
   }
}

struct PauseInvitesForever;

#[sunbird_sdk::plugin(
   grants: [discord_read, discord_write],
   description: "Keeps a server's invites paused until you resume them, instead of for a day at most",
   version: "1.0.0",
   author: "Lumince",
)]
impl Plugin for PauseInvitesForever {
   async fn init() -> Result<(), String> {
      let hook = observe(0, &Route {
         method:   Some(Method::Put),
         endpoint: Endpoint::Path(Pattern {
            prefix: "/guilds/".to_owned(),
            suffix: Some("/incident-actions".to_owned()),
         }),
      });
      HOOK.with_borrow_mut(|held| *held = Some(hook));
      Ok(())
   }

   async fn discord_response(_tag: u32, request: Request, status: u16, body: &Body) {
      if !(200..300).contains(&status) {
         return;
      }
      let Some(guild) = guild_of(&request.path).map(str::to_owned) else {
         return;
      };
      let Some(reply) = body.json() else {
         return;
      };
      let paused = reply
         .get("invites_disabled_until")
         .is_some_and(|until| until.text().is_some());
      follow(&guild, paused).await;
   }
}
