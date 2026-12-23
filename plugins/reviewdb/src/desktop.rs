//! Desktop presents a profile tab as a page from the author's message menu.
//! Keep only the visible page mounted, including while a choice covers it.
use sunbird::plugin::{
   types::Icon,
   ui::{
      Action as MenuHandle,
      Dialog,
      DialogSize,
      MenuAction,
      Scroll,
      add_menu_action,
      open_dialog,
   },
};

use super::*;

struct View {
   user:     u64,
   tag:      u32,
   total:    u32,
   root:     Node,
   body:     Node,
   _footer:  Node,
   _mounted: Mounted,
}

thread_local! {
   static MENU: RefCell<Option<MenuHandle>> = const { RefCell::new(None) };
   static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
}

pub(super) fn register_menu() {
   let action = MenuAction {
      row:         UiChoice {
         label:  "Reviews".to_owned(),
         icon:   Some(Icon::Mana("Star".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   };
   // The message menu remains available on builds without a user menu hook.
   MENU.set(add_menu_action(TAB_TAG, MenuTarget::User, &action).ok());
}

fn make(component: &Component) -> Result<Node, String> {
   Node::create(next_tag(), component).map_err(|err| err.name().to_owned())
}

fn line(gap: Space, align: Align) -> Result<Node, String> {
   make(&Component::Row(stack(gap, align)))
}

fn group(gap: Space, align: Align) -> Result<Node, String> {
   make(&Component::Column(stack(gap, align)))
}

fn count(known: &Known) -> u32 {
   known.page.as_ref().map_or(0, |page| {
      page.review_count.unwrap_or_else(|| {
         known
            .offset
            .saturating_add(page.reviews.iter().filter(|r| can_vote(r)).count() as u32)
      })
   })
}

pub(super) fn dismiss(tag: u32) {
   VIEW.with_borrow_mut(|view| {
      if view.as_ref().is_some_and(|v| v.tag == tag)
         && let Some(old) = view.take()
      {
         PROFILES.with_borrow(|profiles| {
            if let Some(known) = profiles.get(&old.user) {
               revoke(&known.tags);
            }
         });
      }
   });
}

/// Starts `user`'s reviews from the first page.
pub(super) fn reset(user: u64) {
   PROFILES.with_borrow_mut(|profiles| {
      let known = profiles.entry(user).or_default();
      if known.offset != 0 {
         known.loaded = false;
         known.offset = 0;
         known.page = None;
      }
   });
}

pub(super) fn open(user: u64) -> Result<(), String> {
   show_dialog(user)?;
   build(user)
}

fn show_dialog(user: u64) -> Result<(), String> {
   let (title, total) = PROFILES
      .with_borrow(|profiles| {
         let known = profiles.get(&user)?;
         let name = known.name.as_deref().unwrap_or("User");
         let total = count(known);
         let noun = if total == 1 { "Review" } else { "Reviews" };
         Some((format!("{name}'s Reviews ({total} {noun})"), total))
      })
      .ok_or("profile closed")?;
   let tag = next_tag();
   let root = Node::create(tag, &Component::Column(stack(Space::None, Align::Stretch)))
      .map_err(|err| err.name().to_owned())?;
   let body = text_node("Loading…", TextStyle::Muted, next_tag())?;
   root.insert(&body, None);
   // Empty, so the dialog closes from its corner rather than a Close button.
   let footer = line(Space::Sm, Align::Center)?;
   let mounted = open_dialog(
      &Dialog {
         title,
         subtitle: None,
         size: DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .map_err(|err| err.name().to_owned())?;
   if let Some(old) = VIEW.take() {
      PROFILES.with_borrow(|profiles| {
         if let Some(known) = profiles.get(&old.user) {
            revoke(&known.tags);
         }
      });
   }
   VIEW.set(Some(View {
      user,
      tag,
      total,
      root,
      body,
      _footer: footer,
      _mounted: mounted,
   }));
   Ok(())
}

// Older desktop hosts draw the label when the button has no native glyph.
fn icon(
   label: &str,
   glyph: Icon,
   action: Action,
   active: bool,
   disabled: bool,
) -> Result<Node, String> {
   Node::create(
      register(action),
      &Component::Button(Button {
         label: label.to_owned(),
         icon: Some(glyph),
         style: ButtonStyle::Icon,
         active,
         disabled,
      }),
   )
   .map_err(|err| err.name().to_owned())
}

/// Delete for the user's own review, else Report and Block.
fn actions(user: u64, review: &Review) -> Result<Vec<Node>, String> {
   let mine = current_user().is_some_and(|id| id.to_string() == review.sender.discord_id);
   let tools = if mine {
      vec![("Delete", "Trash", Action::Delete(user, review.clone()))]
   } else {
      vec![
         ("Report", "Flag", Action::Report(user, review.clone())),
         ("Block", "Deny", Action::Block(user, review.clone())),
      ]
   };
   tools
      .into_iter()
      .map(|(label, name, action)| icon(label, Icon::Mana(name.to_owned()), action, false, false))
      .collect()
}

fn review_row(user: u64, review: &Review, known: &Known) -> Result<Node, String> {
   let entry = line(Space::Md, Align::Start)?;
   let system = !can_vote(review);
   let sender = &review.sender;
   let url = sender
      .profile_photo
      .as_deref()
      .filter(|url| !url.is_empty());
   let fallback = format!(
      "https://cdn.discordapp.com/embed/avatars/{}.png",
      (sender.discord_id.parse::<u64>().unwrap_or_default() >> 22) % 6
   );
   if let Ok(avatar) = image_node(url.unwrap_or(&fallback), 36, 36, next_tag()) {
      entry.insert(&avatar, None);
   }
   let content = group(Space::Xs, Align::Stretch)?;
   let header = line(Space::Sm, Align::Center)?;
   header.insert(
      &text_node(&sender.username, TextStyle::Muted, next_tag())?,
      None,
   );
   if system {
      let badge = sunbird::plugin::ui::Badge {
         text:  "SYSTEM".to_owned(),
         color: Some(0x5865F2),
      };
      let badge = Node::create_badge(next_tag(), &badge)
         .or_else(|_| text_node("SYSTEM", TextStyle::Label, next_tag()))?;
      header.insert(&badge, None);
   } else {
      header.insert(
         &text_node(&date(review.timestamp), TextStyle::Label, next_tag())?,
         None,
      );
   }
   content.insert(&header, None);
   let (text, images) = media(&review.comment);
   if !text.is_empty() {
      let body = Node::create_markup(next_tag(), &text)
         .or_else(|_| text_node(&text, TextStyle::Body, next_tag()))?;
      content.insert(&body, None);
   }
   for url in images {
      if let Ok(picture) = image_node(&url, 280, 160, next_tag()) {
         content.insert(&picture, None);
      }
   }
   let badges = sender
      .badges
      .iter()
      .filter(|b| b.icon.is_some())
      .map(|b| b.name.as_str())
      .collect::<Vec<_>>();
   if !badges.is_empty() {
      content.insert(
         &text_node(&badges.join(" · "), TextStyle::Muted, next_tag())?,
         None,
      );
   }
   entry.insert(&content, None);
   if system {
      return Ok(entry);
   }
   let score = review.score.to_string();
   let score = if review.score < 0.0 {
      text_color(&score, TextStyle::Body, ERROR_COLOR, next_tag())?
   } else {
      text_node(&score, TextStyle::Muted, next_tag())?
   };
   let vote = known
      .votes
      .as_ref()
      .and_then(|votes| votes.get(&review.id).copied());
   let arrows = group(Space::None, Align::End)?;
   for (label, name, up) in [
      ("Upvote", "ChevronSmallUp", true),
      ("Downvote", "ChevronSmallDown", false),
   ] {
      let action = Action::Vote(user, review.clone(), up);
      arrows.insert(
         &icon(
            label,
            Icon::Mana(name.to_owned()),
            action,
            vote == Some(up),
            known.votes.is_none(),
         )?,
         None,
      );
   }
   let votes = line(Space::Xs, Align::Center)?;
   votes.insert(&score, None);
   votes.insert(&arrows, None);
   entry.insert(&votes, None);
   let tools = actions(user, review)?;
   if let Ok(hover) = Node::create_hover_row(next_tag()) {
      hover.insert(&entry, None);
      for tool in &tools {
         hover.insert(tool, None);
      }
      Ok(hover)
   } else {
      let bar = line(Space::Xs, Align::Center)?;
      for tool in &tools {
         bar.insert(tool, None);
      }
      content.insert(&bar, None);
      Ok(entry)
   }
}

/// Page numbers as pills, the current one filled, between chevrons.
fn pager(user: u64, known: &Known) -> Result<Option<Node>, String> {
   let current = known.offset / PAGE_SIZE + 1;
   let more = known.page.as_ref().and_then(|p| p.has_next_page);
   let last = count(known)
      .div_ceil(PAGE_SIZE)
      .max(current + u32::from(more == Some(true)));
   if last <= 1 {
      return Ok(None);
   }
   let bar = line(Space::Xs, Align::Center)?;
   let target = |page: u32| Action::Page(user, page.saturating_sub(1).saturating_mul(PAGE_SIZE));
   let arrow = |label: &str, glyph: &str, page: u32, enabled: bool| {
      icon(
         label,
         Icon::Mana(glyph.to_owned()),
         target(page),
         false,
         !enabled,
      )
   };
   bar.insert(
      &arrow(
         "Previous page",
         "ChevronSmallLeft",
         current - 1,
         current > 1,
      )?,
      None,
   );
   let mut prev = 0;
   let start = current
      .saturating_sub(1)
      .max(1)
      .min(last.saturating_sub(2).max(1));
   for page in [1, start, start + 1, start + 2, last] {
      if page <= prev || page > last {
         continue;
      }
      if page > prev + 1 {
         bar.insert(&text_node("…", TextStyle::Muted, next_tag())?, None);
      }
      let number = button_node(
         &page.to_string(),
         ButtonStyle::Pill,
         current == page,
         register(target(page)),
      )?;
      bar.insert(&number, None);
      prev = page;
   }
   let next = more.unwrap_or(current < last);
   bar.insert(
      &arrow("Next page", "ChevronSmallRight", current + 1, next)?,
      None,
   );
   let center = group(Space::None, Align::Center)?;
   center.insert(&bar, None);
   Ok(Some(center))
}

/// The review field with its Send beside it, which Enter presses.
fn composer(user: u64, known: &Known, body: &Node) -> Result<(), String> {
   if token().is_empty() {
      let login = button_node(
         "Log in to ReviewDB with Discord",
         ButtonStyle::Primary,
         false,
         register(Action::Login(user)),
      )?;
      body.insert(&login, None);
      return Ok(());
   }
   let placeholder = known.name.as_ref().map_or_else(
      || "Write a review".to_owned(),
      |name| format!("Review @{name}"),
   );
   let tag = register(Action::Send(user));
   let input = Node::create(
      tag,
      &Component::Input(Input {
         initial: DRAFTS
            .with_borrow(|drafts| drafts.get(&user).cloned())
            .unwrap_or_default(),
         placeholder,
         style: InputStyle::Plain,
         multiline: false,
      }),
   )
   .map_err(|err| err.name().to_owned())?;
   let bar = line(Space::Sm, Align::Center)?;
   bar.insert(&input, None);
   bar.insert(
      &button_node("Send", ButtonStyle::Primary, false, tag)?,
      None,
   );
   body.insert(&bar, None);
   Ok(())
}

pub(super) fn draw(user: u64) -> Result<(), String> {
   // Dialog titles are fixed when opened. Replace it only if a write changed the
   // total.
   let shown = VIEW.with_borrow(|view| Some(view.as_ref().filter(|v| v.user == user)?.total));
   if let Some(shown) = shown
      && PROFILES.with_borrow(|profiles| {
         profiles
            .get(&user)
            .is_some_and(|known| known.page.is_some() && count(known) != shown)
      })
   {
      show_dialog(user)?;
   }
   VIEW.with_borrow_mut(|view| {
      let Some(view) = view.as_mut().filter(|view| view.user == user) else {
         return Ok(());
      };
      PROFILES.with_borrow(|profiles| -> Result<(), String> {
         let Some(known) = profiles.get(&user) else {
            return Ok(());
         };
         let body = group(Space::Md, Align::Stretch)?;
         if let Some(err) = &known.load_error {
            body.insert(
               &text_color(
                  &format!("Couldn't load reviews: {err}"),
                  TextStyle::Muted,
                  ERROR_COLOR,
                  next_tag(),
               )?,
               None,
            );
         }
         if let Some(notice) = &known.notice {
            body.insert(
               &text_color(&notice.text, TextStyle::Muted, ERROR_COLOR, next_tag())?,
               None,
            );
         }
         let reviews = known
            .page
            .as_ref()
            .map_or(&[][..], |page| page.reviews.as_slice());
         for review in reviews.iter().filter(|r| !can_vote(r)) {
            body.insert(&review_row(user, review, known)?, None);
         }
         let list = make(&Component::Scroll(Scroll {
            max_height: Some(560),
            columns:    1,
         }))?;
         let mut rows = reviews.iter().filter(|r| can_vote(r)).peekable();
         if known.page.is_some() && rows.peek().is_none() {
            list.insert(
               &text_node("No reviews yet.", TextStyle::Muted, next_tag())?,
               None,
            );
         }
         for review in rows {
            list.insert(&review_row(user, review, known)?, None);
         }
         body.insert(&list, None);
         composer(user, known, &body)?;
         if let Some(bar) = pager(user, known)? {
            body.insert(&bar, None);
         }
         view.root.remove(&view.body);
         view.root.insert(&body, None);
         view.body = body;
         Ok(())
      })
   })
}
