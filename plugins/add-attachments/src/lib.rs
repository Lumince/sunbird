// based on vencord's AddAttachments by lumap
// https://github.com/Vendicated/Vencord/tree/main/src/plugins/addAttachments

use std::{
   cell::RefCell,
   collections::HashSet,
};

use sunbird::plugin::{
   commands::File,
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::{
      Message,
      MessageFlags,
   },
   host::current_user,
   http::{
      Method as HttpMethod,
      Request as HttpRequest,
      fetch,
   },
   json::Value,
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      pick_file,
      toast,
   },
};

// discord caps a message at 10 files
const MAX: usize = 10;
#[derive(Clone, Copy, sunbird_sdk::Tag)]
enum Hook {
   Pick,
}

#[derive(Clone, Copy)]
struct Target {
   channel: u64,
   message: u64,
}

thread_local! {
   // dropping this takes the row back out
   static HELD: RefCell<Option<Action>> = const { RefCell::new(None) };
   // one upload per message at a time, two at once would each patch from the
   // same old list and the second one would wipe out the first file
   static BUSY: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

// your own normal messages and replies only, voice messages break if you edit
// them
fn editable(message: &Message) -> bool {
   let me = current_user();
   if me.is_none() || message.author().and_then(|a| a.id()) != me {
      return false;
   }
   if message.flags().contains(MessageFlags::IS_VOICE_MESSAGE) {
      return false;
   }
   let kind = message
      .json()
      .get("type")
      .and_then(|t| t.integer())
      .unwrap_or(0);
   matches!(kind, 0 | 19) && message.attachments().len() < MAX
}

// we build the json by hand so a quote in a filename would break it otherwise
fn quote(text: &str) -> String {
   let mut out = String::from('"');
   for c in text.chars() {
      match c {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
         c => out.push(c),
      }
   }
   out.push('"');
   out
}

// users can't fetch one message by id, around= with limit 1 gets it anyway
async fn current(channel: u64, message: u64) -> Result<Vec<String>, String> {
   let res = get(format!(
      "/channels/{channel}/messages?around={message}&limit=1"
   ))
   .await
   .map_err(|e| format!("{e:?}"))?;
   if res.status != 200 {
      return Err(format!("couldn't read the message (HTTP {})", res.status));
   }
   let list = Value::parse(&res.body).ok_or("discord sent junk")?;
   let found = list
      .items()
      .into_iter()
      .find(|m| m.get("id").and_then(|id| id.unsigned()) == Some(message))
      .ok_or("the message is gone")?;
   Ok(found
      .get("attachments")
      .map(|a| a.items())
      .unwrap_or_default()
      .iter()
      .filter_map(|a| a.get("id").and_then(|id| id.text()))
      .collect())
}

// same three steps the client does: get upload slots, put the bytes, then edit
async fn upload(channel: u64, files: &[File]) -> Result<Vec<String>, String> {
   let wanted = files
      .iter()
      .enumerate()
      .map(|(i, f)| {
         format!(
            r#"{{"id":"{i}","filename":{},"file_size":{}}}"#,
            quote(&f.filename),
            f.bytes.len()
         )
      })
      .collect::<Vec<_>>()
      .join(",");
   let res = send(Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{channel}/attachments"),
      body:   Some(format!(r#"{{"files":[{wanted}]}}"#)),
   })
   .await
   .map_err(|e| format!("{e:?}"))?;
   if !(200..300).contains(&res.status) {
      return Err(format!("the upload failed (HTTP {})", res.status));
   }
   let body = Value::parse(&res.body).ok_or("discord sent junk")?;
   let slots = body
      .get("attachments")
      .map(|a| a.items())
      .unwrap_or_default();
   if slots.len() != files.len() {
      return Err("discord gave the wrong number of upload slots".to_owned());
   }
   let mut done = vec![];
   for (i, (slot, file)) in slots.iter().zip(files).enumerate() {
      let url = slot
         .get("upload_url")
         .and_then(|u| u.text())
         .ok_or("no upload url")?;
      let name = slot
         .get("upload_filename")
         .and_then(|u| u.text())
         .ok_or("no upload name")?;
      let id = slot
         .get("id")
         .and_then(|id| id.integer())
         .unwrap_or(i as i64);
      // the content type has to match or the upload gets a 403
      let put = fetch(HttpRequest {
         method: HttpMethod::Put,
         url,
         headers: vec![("Content-Type".to_owned(), file.content_type.clone())],
         body: Some(file.bytes.clone()),
      })
      .await
      .map_err(|e| format!("{e:?}"))?;
      if !(200..300).contains(&put.status) {
         return Err(format!(
            "uploading {} failed (HTTP {})",
            file.filename, put.status
         ));
      }
      done.push(format!(
         r#"{{"id":"{id}","filename":{},"uploaded_filename":{}}}"#,
         quote(&file.filename),
         quote(&name)
      ));
   }
   Ok(done)
}

async fn attach(target: Target, files: &[File]) -> Result<(), String> {
   let old = current(target.channel, target.message).await?;
   if old.len() + files.len() > MAX {
      return Err("that would go over discord's 10 file limit".to_owned());
   }
   let new = upload(target.channel, files).await?;
   // the edit replaces the whole list so the old files have to go in too
   let all = old
      .iter()
      .map(|id| format!(r#"{{"id":{}}}"#, quote(id)))
      .chain(new)
      .collect::<Vec<_>>()
      .join(",");
   let res = send(Write {
      method: WriteMethod::Patch,
      path:   format!("/channels/{}/messages/{}", target.channel, target.message),
      body:   Some(format!(r#"{{"attachments":[{all}]}}"#)),
   })
   .await
   .map_err(|e| format!("{e:?}"))?;
   if (200..300).contains(&res.status) {
      Ok(())
   } else {
      Err(format!("the edit failed (HTTP {})", res.status))
   }
}

struct AddAttachments;

#[sunbird_sdk::plugin(
   tags: Hook,
   grants: [discord_write, http],
   description: "Adds attachments to messages you already sent",
   version: "1.1.0",
   min_sunbird: "2026.12.25.0231",
   author: "proimpacts",
)]
impl Plugin for AddAttachments {
   async fn init() -> Result<(), String> {
      let action = add_message_action(Hook::Pick.into(), &MessageAction {
         row:         Choice {
            label:  "Add Attachments".to_owned(),
            icon:   Some(Icon::Mana("Upload".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    vec![],
      })
      .map_err(|e| e.name().to_owned())?;
      HELD.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      editable(message)
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
         toast("Couldn't tell which message that was");
         return;
      };
      let target = Target {
         channel,
         message: id,
      };
      if !BUSY.with_borrow_mut(|busy| busy.insert(id)) {
         toast("Still adding the last file to that message");
         return;
      }
      let result = match pick_file().await {
         Ok(Some(file)) => {
            toast(&format!("Uploading {}...", file.filename));
            attach(target, &[file]).await.map(|()| true)
         },
         // closed the picker
         Ok(None) => Ok(false),
         Err(why) => Err(why),
      };
      BUSY.with_borrow_mut(|busy| busy.remove(&id));
      match result {
         Ok(true) => toast("Attachment added"),
         Ok(false) => {},
         Err(why) => toast(&format!("Couldn't add it: {why}")),
      }
   }
}
