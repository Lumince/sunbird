//! Photos in chat without the extra compression Discord's image proxy gives
//! them, for the `lossless-images` tweak.
//!
//! Discord asks its proxy for a WebP of the size it draws, and for one without
//! loss only where the original is a PNG or a WebP. Asking for that of the
//! rest too is one more parameter. The addresses pass through the fetch that
//! [`crate::badges`] hooks.

use std::sync::atomic::{
   AtomicBool,
   Ordering,
};

const PROXIES: [&str; 3] = [
   "https://media.discordapp.net/",
   "https://images-ext-1.discordapp.net/",
   "https://images-ext-2.discordapp.net/",
];

static ON: AtomicBool = AtomicBool::new(false);

pub fn enable(on: bool) {
   ON.store(on, Ordering::Relaxed);
}

/// `url` for a picture without loss, where it is one Discord compresses.
pub fn rewrite(url: &str) -> Option<String> {
   ON.load(Ordering::Relaxed).then(|| lossless(url))?
}

fn lossless(url: &str) -> Option<String> {
   if !PROXIES.iter().any(|proxy| url.starts_with(proxy)) {
      return None;
   }
   let (_, query) = url.rsplit_once('?')?;
   let mut webp = false;
   for part in query.split('&') {
      match part.split_once('=')? {
         ("quality", _) => return None,
         // A moving one would come out many times its size.
         ("animated", "true") => return None,
         ("format", "webp") => webp = true,
         _ => {},
      }
   }
   webp.then(|| format!("{url}&quality=lossless"))
}

#[cfg(test)]
mod tests {
   use super::lossless;

   const PHOTO: &str = "https://media.discordapp.net/attachments/1/2/photo.jpg?ex=6a&is=69&hm=ab&\
                        format=webp&width=550&height=412";

   #[test]
   fn asks_for_photos_without_loss() {
      assert_eq!(lossless(PHOTO), Some(format!("{PHOTO}&quality=lossless")));
      let embed = "https://images-ext-1.discordapp.net/external/a/https/b.example/c.jpg?format=webp";
      assert_eq!(lossless(embed), Some(format!("{embed}&quality=lossless")));
   }

   #[test]
   fn leaves_the_rest_alone() {
      for url in [
         "https://media.discordapp.net/attachments/1/2/a.png?format=webp&quality=lossless&width=5",
         "https://media.discordapp.net/attachments/1/2/a.gif?format=webp&animated=true&width=5",
         "https://media.discordapp.net/attachments/1/2/clip.mp4?ex=6a&is=69&hm=ab",
         "https://cdn.discordapp.com/avatars/1/2.webp?size=80&format=webp",
         "https://media.discordapp.net/attachments/1/2/photo.jpg",
      ] {
         assert_eq!(lossless(url), None, "{url}");
      }
   }
}
