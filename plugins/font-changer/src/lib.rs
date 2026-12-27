use std::cell::RefCell;

use exports::sunbird::plugin::ui_handler::Event;
use sunbird::plugin::{
   appearance::{
      Face,
      Look,
      LookError,
      fonts,
      import_font,
      restart,
      set_face,
      set_fonts,
   },
   log::{
      Level,
      write,
   },
   settings::{
      self,
      Kind,
      Select,
      Spec,
      Value,
      define,
      get,
   },
   storage,
   types::Place,
   ui::{
      Align,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      Input,
      InputStyle,
      Mounted,
      Node,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      choose,
      open_dialog,
      toast,
   },
};

/// The two font slots desktop has, by setting and storage key.
const SLOTS: [(&str, &str); 2] = [("main", "Main font"), ("mono", "Code font")];
/// Fonts the picker lists at once.
const LISTED: usize = 60;

mod tag {
   pub const DIALOG: u32 = 0;
   pub const SEARCH: u32 = 1;
   pub const DEFAULT: u32 = 2;
   pub const FONTS: u32 = 10;
}

/// The font picker while it is open.
struct Picker {
   _dialog: Mounted,
   slot:    &'static str,
   list:    Node,
   /// What the list holds, in order.
   shown:   Vec<Node>,
   fonts:   Vec<String>,
}

thread_local! {
   static FAMILIES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
   static SHOWN: RefCell<Option<Look>> = const { RefCell::new(None) };
   static PICKER: RefCell<Option<Picker>> = const { RefCell::new(None) };
}

fn failed(err: &LookError) {
   if let LookError::Failed(why) = err {
      write(Level::Warn, why);
      toast(why);
   }
}

fn row(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

/// Storage holds JSON, so a family is kept as a JSON string.
fn quoted(text: &str) -> String {
   format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn unquoted(json: &str) -> Option<String> {
   let inner = json.strip_prefix('"')?.strip_suffix('"')?;
   Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"))
}

/// The font picked for `slot`, empty for Discord's own.
fn picked(slot: &str) -> String {
   storage::get(slot)
      .as_deref()
      .and_then(unquoted)
      .unwrap_or_default()
}

fn show_fonts() {
   // Discord draws a font it can't find as its UI font, code too.
   let found = |slot| {
      let font = picked(slot);
      if FAMILIES.with_borrow(|families| families.is_empty() || families.contains(&font)) {
         font
      } else {
         String::new()
      }
   };
   let look = set_fonts(&found("main"), &found("mono"));
   SHOWN.set(None);
   match look {
      Ok(look) => SHOWN.set(Some(look)),
      Err(err) => failed(&err),
   }
}

/// Sets `slot` to `font`, or back to Discord's own without one.
fn use_font(slot: &str, font: Option<&str>) {
   match font {
      Some(font) => {
         let _ = storage::set(slot, &quoted(font));
      },
      None => {
         storage::delete(slot);
      },
   }
   show_fonts();
   define_desktop();
}

/// Lists each slot with the font it has. A two-line description is a heading
/// and its text, and leaves the title for the button.
fn define_desktop() {
   define(
      &SLOTS
         .map(|(key, title)| {
            let font = picked(key);
            let font = if font.is_empty() { "Discord's default" } else { &font };
            Spec {
               key:         key.to_owned(),
               title:       "Change".to_owned(),
               description: Some(format!("{title}\n{font}")),
               kind:        Kind::Button(None),
            }
         }),
   );
}

fn text(value: &str) -> Component {
   Component::Text(Text {
      value: value.to_owned(),
      style: TextStyle::Muted,
      color: None,
   })
}

fn button(label: &str, active: bool) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style: ButtonStyle::Ghost,
      active,
      disabled: false,
   })
}

fn column(gap: Space) -> Component {
   Component::Column(Stack {
      gap,
      align: Align::Stretch,
      wrap: false,
   })
}

impl Picker {
   /// Lists the fonts with `search` in their name, in any case.
   fn find(&mut self, search: &str) -> Result<(), UiError> {
      let search = search.trim().to_lowercase();
      for node in self.shown.drain(..) {
         self.list.remove(&node);
      }
      let mut found: Vec<String> = FAMILIES.with_borrow(|families| {
         families
            .iter()
            .filter(|name| name.to_lowercase().contains(&search))
            .cloned()
            .collect()
      });
      let more = found.len().saturating_sub(LISTED);
      found.truncate(LISTED);
      let now = picked(self.slot);
      if search.is_empty() {
         self.push(Node::create(
            tag::DEFAULT,
            &button("Discord's default", now.is_empty()),
         )?);
      }
      for (name, tag) in found.iter().zip(tag::FONTS..) {
         self.push(Node::create(tag, &button(name, *name == now))?);
      }
      if found.is_empty() {
         self.push(Node::create(tag::DIALOG, &text("No fonts found"))?);
      } else if more > 0 {
         let more = format!("And {more} more. Search to find them.");
         self.push(Node::create(tag::DIALOG, &text(&more))?);
      }
      self.fonts = found;
      Ok(())
   }

   fn push(&mut self, node: Node) {
      self.list.insert(&node, None);
      self.shown.push(node);
   }
}

fn open_picker(slot: &'static str, title: &str) -> Result<(), UiError> {
   let root = Node::create(tag::DIALOG, &column(Space::Sm))?;
   let search = Node::create(
      tag::SEARCH,
      &Component::Input(Input {
         initial:     String::new(),
         placeholder: "Search fonts".to_owned(),
         style:       InputStyle::Search,
         multiline:   false,
      }),
   )?;
   root.insert(&search, None);
   let list = Node::create(tag::DIALOG, &column(Space::Xs))?;
   root.insert(&list, None);
   let dialog = open_dialog(
      &Dialog {
         title:    title.to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      },
      &root,
      None,
   )?;
   let mut picker = Picker {
      _dialog: dialog,
      slot,
      list,
      shown: Vec::new(),
      fonts: Vec::new(),
   };
   picker.find("")?;
   PICKER.set(Some(picker));
   Ok(())
}

fn define_phone() {
   let option = |value: &str, label: &str| {
      settings::Choice {
         value: value.to_owned(),
         label: label.to_owned(),
      }
   };
   define(&[
      Spec {
         key:         "font".to_owned(),
         title:       "Font".to_owned(),
         description: Some("Discord's default text on Android.".to_owned()),
         kind:        Kind::Select(Select {
            options: vec![
               option("discord", "Discord"),
               option("system", "System"),
               option("imported", "Imported font"),
            ],
            default: "discord".to_owned(),
         }),
      },
      Spec {
         key:         "import".to_owned(),
         title:       "Import font".to_owned(),
         description: Some("Choose a TTF or OTF file and use it.".to_owned()),
         kind:        Kind::Button(None),
      },
   ]);
}

fn face(value: &str) -> Face {
   match value {
      "system" => Face::System,
      "imported" => Face::Imported,
      _ => Face::Discord,
   }
}

/// Text already on screen keeps its font until Discord restarts, so a live pick offers one.
async fn select(face: Face, live: bool) {
   if let Err(err) = set_face(face).await {
      return failed(&err);
   }
   if !live {
      return;
   }
   let picked = choose(
      Some("Restart Discord?".to_owned()),
      Some("Restart to use the new font everywhere.".to_owned()),
      vec![row("Restart"), row("Later")],
   )
   .await;
   if picked == Some(0)
      && let Err(err) = restart()
   {
      failed(&err);
   }
}

struct FontChanger;

#[sunbird_sdk::plugin(
   platform: ["android", "desktop"],
   grants: [],
   description: "Change Discord's fonts on desktop or import a font on Android",
   version: "0.3.1",
   author: "klfnn",
)]
impl Plugin for FontChanger {
   async fn init() -> Result<(), String> {
      match fonts() {
         Ok(families) => {
            FAMILIES.set(families);
            define_desktop();
            show_fonts();
         },
         Err(LookError::NotOnThisPlatform) => {
            define_phone();
            if let Value::Text(saved) = get("font")
               && saved != "discord"
            {
               select(face(&saved), false).await;
            }
         },
         Err(err) => failed(&err),
      }
      Ok(())
   }

   async fn setting_changed(key: String, value: Value) {
      let Value::Text(text) = value else {
         return;
      };
      if key == "font" {
         select(face(&text), true).await;
      }
   }

   async fn setting_pressed(key: String) {
      if let Some((slot, title)) = SLOTS.into_iter().find(|(slot, _)| *slot == key) {
         if let Err(err) = open_picker(slot, title) {
            write(Level::Warn, &format!("opening the font list: {}", err.name()));
         }
         return;
      }
      if key != "import" {
         return;
      }
      match import_font().await {
         Ok(true) => select(Face::Imported, true).await,
         Ok(false) => {},
         Err(err) => failed(&err),
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (tag::SEARCH, Event::Input(search)) => {
            let found = PICKER.with_borrow_mut(|picker| {
               picker.as_mut().map(|picker| picker.find(&search))
            });
            if let Some(Err(err)) = found {
               write(Level::Warn, &format!("listing fonts: {}", err.name()));
            }
         },
         (tag::DIALOG, Event::Dismissed) => PICKER.set(None),
         (tag::DEFAULT, Event::Press) => {
            if let Some(picker) = PICKER.take() {
               use_font(picker.slot, None);
            }
         },
         (tag::FONTS.., Event::Press) => {
            let font = PICKER.with_borrow(|picker| {
               let at = usize::try_from(tag - tag::FONTS).ok()?;
               let picker = picker.as_ref()?;
               Some((picker.slot, picker.fonts.get(at)?.clone()))
            });
            if let Some((slot, font)) = font {
               PICKER.set(None);
               use_font(slot, Some(&font));
            }
         },
         _ => {},
      }
   }
}
