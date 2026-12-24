use std::cell::{
   Cell,
   RefCell,
};

use exports::sunbird::plugin::{
   discord_write_handler,
   messages_handler,
   ui_handler,
};
use sunbird::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::{
      Body,
      MessageFlags,
   },
   host::running_on,
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
      is_preview,
   },
   settings::{
      self,
      Value,
   },
   types::{
      Icon,
      Place,
      Platform,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      mount,
   },
};
use sunbird_sdk::{
   Api,
   Slot,
};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "always",
      title = "Send every message silently",
      description = "Nobody gets a notification or a sound, like @silent",
      default = false
   )]
   always:      bool,
   #[setting(
      key = "prefix",
      title = "Silent prefix",
      description = "A message starting with this goes out silently, without the prefix. Empty \
                     turns it off",
      default = "!s "
   )]
   prefix:      String,
   #[setting(
      key = "show_button",
      title = "Chat bar button",
      description = "Show a bell in the chat bar that turns silent messages on and off (Desktop)",
      default = true
   )]
   show_button: bool,
   #[setting(
      key = "auto_off",
      title = "Turn off after one message",
      description = "The bell goes back to normal once a silent message is sent",
      default = true
   )]
   auto_off:    bool,
}

/// A bell, struck through with a gap cut around the line while messages go out
/// silently, as Discord draws its off states.
fn bell(struck: bool) -> String {
   const BELL: &str = concat!(
      "M12 22.5a2.25 2.25 0 0 0 2.25-2.25h-4.5A2.25 2.25 0 0 0 12 22.5Z",
      "M19 15.75V10.5c0-3.45-1.84-6.34-5.06-7.1v-.71a1.94 1.94 0 0 0-3.88 0v.71C6.83 4.16 5 7.04 ",
      "5 10.5v5.25L2.75 18v1.12h18.5V18L19 15.75Z",
   );
   let (open, line) = if struck {
      (
         r##"<defs><mask id="cut"><rect width="24" height="24" fill="#fff"/><path d="M3 3 21 21" stroke="#000" stroke-width="5" stroke-linecap="round"/></mask></defs><g mask="url(#cut)">"##,
         r##"<path d="M3 3 21 21" stroke="#000" stroke-width="2" stroke-linecap="round"/>"##,
      )
   } else {
      ("<g>", "")
   };
   format!(
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g>{open}<path fill="#000" d="{BELL}"/></g>{line}</g></svg>"##
   )
}

fn look(on: bool) -> Component {
   let label = if on { "Silent messages (on)" } else { "Silent messages (off)" };
   Component::Button(Button {
      label:    label.to_owned(),
      icon:     Some(Icon::Svg(bell(on))),
      style:    ButtonStyle::Icon,
      active:   on,
      disabled: false,
   })
}

/// The chat bar button and the mount that keeps it drawn.
struct Toggle {
   node:     Node,
   _mounted: Mounted,
}

/// Turns the button's own silence on or off, and draws the button to match it
/// and the options, or takes it away.
fn show(on: bool, options: &Options) {
   ON.set(on);
   if !options.show_button
      || !matches!(
         running_on(),
         Platform::Windows | Platform::Linux | Platform::Macos
      )
   {
      BUTTON.set(None);
      return;
   }
   let look = look(on || options.always);
   if BUTTON.with_borrow(|button| {
      button.as_ref().map(|button| {
         let _ = button.node.update(&look);
      })
   })
   .is_some()
   {
      return;
   }
   let mounted = Node::create(0, &look)
      .and_then(|node| Ok((mount(Slot::ComposerActions.name(), &node)?, node)));
   match mounted {
      Ok((mounted, node)) => {
         BUTTON.set(Some(Toggle {
            node,
            _mounted: mounted,
         }));
      },
      Err(err) => write(Level::Info, &format!("no chat bar button: {}", err.name())),
   }
}

thread_local! {
   /// The button is on.
   static ON: Cell<bool> = const { Cell::new(false) };
   static BUTTON: RefCell<Option<Toggle>> = const { RefCell::new(None) };
   static NEXT_SILENT: Cell<bool> = const { Cell::new(false) };
   static HOOKS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
   static SEND: RefCell<Option<SendHook>> = const { RefCell::new(None) };
}

struct SilentMessageToggle;

#[sunbird_sdk::plugin(
   settings: Options,
   grants: [discord_write, messages],
   description: "Sends messages without notifying anyone, from a chat bar button, when they start with a prefix, or always",
   version: "1.2.0",
   min_sunbird: "2026.12.21.2048",
   author: "Lil Poop",
)]
impl Plugin for SilentMessageToggle {
   async fn init() -> Result<(), String> {
      let hook = intercept_requests(0, &Route {
         method:   Some(Method::Post),
         endpoint: Api::Messages.into(),
      });
      let send = hook_send(0);
      HOOKS.set(vec![hook]);
      SEND.set(Some(send));
      show(false, &Options::load());
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      show(ON.get(), &options);
   }

   async fn ui_event(_tag: u32, event: ui_handler::Event, _place: Place) {
      if !matches!(event, ui_handler::Event::Press) {
         return;
      }
      let mut options = Options::load();
      let on = !(ON.get() || options.always);
      // The button shows both, so turning it off turns off both.
      if options.always && settings::set("always", &Value::Switch(false)) {
         options.always = false;
      }
      show(on, &options);
   }

   fn send(_tag: u32, text: String, _place: Place) -> messages_handler::Verdict {
      let prefix = Options::load().prefix;
      let Some(rest) = text
         .strip_prefix(&prefix)
         .filter(|s| !prefix.is_empty() && !s.trim().is_empty())
      else {
         return messages_handler::Verdict::Keep;
      };
      if !is_preview() {
         NEXT_SILENT.set(true);
      }
      messages_handler::Verdict::Replace(rest.to_owned())
   }

   fn discord_request(
      _tag: u32,
      _request: Request,
      body: &Body,
   ) -> discord_write_handler::RequestVerdict {
      let options = Options::load();
      let prefix = !is_preview() && NEXT_SILENT.replace(false);
      if !prefix && !ON.get() && !options.always {
         return discord_write_handler::RequestVerdict::Keep;
      }
      if ON.get() && options.auto_off && !is_preview() {
         show(false, &options);
      }
      for message in body.messages() {
         let _ = message.set_flags(message.flags() | MessageFlags::SUPPRESS_NOTIFICATIONS);
      }
      discord_write_handler::RequestVerdict::Keep
   }
}
