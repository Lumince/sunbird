//! Links Discord hands to Windows, for the `links-in-*` and `save-files`
//! tweaks.
//!
//! GPUI opens every link by calling `ShellExecuteW` from a background task, so
//! the import slot Discord calls it through is pointed at [`win::open`]. A link
//! a held tweak knows goes to its app as that app's own link, when Windows has
//! an app for it, and a file sent in a chat is saved to the Downloads folder.
//! Everything else, and anything that fails, goes on as Discord asked. Sunbird
//! has an import of its own and is never sent here.

#![cfg_attr(not(windows), allow(dead_code))]

use phoenix_runtime::LinkApp;

/// What `url` is in the apps `on` holds, best first, or nothing where it stays
/// a web link.
#[must_use]
pub fn in_app(url: &str, on: impl Fn(LinkApp) -> bool) -> Vec<String> {
   let Some((host, path)) = parts(url) else {
      return Vec::new();
   };
   let bare = path.split(['?', '#']).next().unwrap_or_default();
   let steps = bare.split('/').filter(|step| !step.is_empty()).collect::<Vec<_>>();
   match host {
      "open.spotify.com" if on(LinkApp::Spotify) => {
         let steps = match steps.split_first() {
            Some((first, rest)) if first.starts_with("intl-") => rest,
            _ => &steps[..],
         };
         match steps {
            [
               kind @ ("track" | "album" | "artist" | "playlist" | "user" | "episode" | "show"
               | "prerelease"),
               id,
            ] => vec![format!("spotify://{kind}/{id}")],
            _ => Vec::new(),
         }
      },
      // Signing in with Steam, as linking an account to Discord does, only
      // works in the browser that asked.
      "steamcommunity.com" | "store.steampowered.com" | "help.steampowered.com"
         if on(LinkApp::Steam)
            && steps.first().is_some_and(|first| !matches!(*first, "openid" | "login")) =>
      {
         vec![format!("steam://openurl/{url}")]
      },
      "s.team" if on(LinkApp::Steam) && !steps.is_empty() => {
         vec![format!("steam://openurl/{url}")]
      },
      "store.epicgames.com" if on(LinkApp::Epic) && !steps.is_empty() => {
         vec![format!("com.epicgames.launcher://store/{}", steps.join("/"))]
      },
      "tidal.com" | "listen.tidal.com" if on(LinkApp::Tidal) => {
         let steps = steps.strip_prefix(&["browse"]).unwrap_or(&steps);
         match steps {
            [kind @ ("track" | "album" | "artist" | "playlist" | "user" | "video" | "mix"), id, ..] => {
               vec![format!("tidal://{kind}/{id}")]
            },
            _ => Vec::new(),
         }
      },
      "music.apple.com" | "geo.music.apple.com" if on(LinkApp::AppleMusic) => {
         let known = steps.iter().any(|step| {
            matches!(*step, "album" | "artist" | "playlist" | "song" | "curator")
         });
         if known {
            // The query names the song of an album.
            vec![format!("itunes://music.apple.com{path}"), format!("music://music.apple.com{path}")]
         } else {
            Vec::new()
         }
      },
      _ => Vec::new(),
   }
}

/// The host and path of an `https` URL without a user or port.
fn parts(url: &str) -> Option<(&str, &str)> {
   let rest = url.strip_prefix("https://")?;
   let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
   let (host, path) = rest.split_at(end);
   (!url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"')).then_some((host, path))
}

/// The name of the file at `url` when it was sent in a chat and a browser
/// would not show it, which pictures and videos are.
#[must_use]
pub fn sent_file(url: &str) -> Option<String> {
   const SHOWN: [&str; 11] = [
      "png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "mp4", "webm", "mov", "m4v",
   ];
   let (host, path) = parts(url)?;
   if !matches!(host, "cdn.discordapp.com" | "media.discordapp.net") {
      return None;
   }
   let steps = path.split(['?', '#']).next()?.trim_start_matches('/').split('/').collect::<Vec<_>>();
   let ["attachments" | "ephemeral-attachments", _, _, name] = steps[..] else {
      return None;
   };
   let name = clean(&decoded(name));
   let shown = name
      .rsplit_once('.')
      .is_some_and(|(_, kind)| SHOWN.iter().any(|shown| kind.eq_ignore_ascii_case(shown)));
   (!name.is_empty() && !shown).then_some(name)
}

/// `text` with its `%` escapes read.
fn decoded(text: &str) -> String {
   let bytes = text.as_bytes();
   let mut out = Vec::with_capacity(bytes.len());
   let mut at = 0;
   while at < bytes.len() {
      let hex = (bytes[at] == b'%')
         .then(|| text.get(at + 1..at + 3))
         .flatten()
         .and_then(|hex| u8::from_str_radix(hex, 16).ok());
      out.push(hex.unwrap_or(bytes[at]));
      at += if hex.is_some() { 3 } else { 1 };
   }
   String::from_utf8_lossy(&out).into_owned()
}

/// `name` as a file name Windows takes, that leaves no folder.
fn clean(name: &str) -> String {
   let name = name
      .chars()
      .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
      .take(180)
      .collect::<String>();
   let name = name.trim_matches([' ', '.']).to_owned();
   let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
   let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
      || (stem.len() == 4
         && (stem.starts_with("COM") || stem.starts_with("LPT"))
         && stem.ends_with(|c: char| c.is_ascii_digit()));
   if device { format!("_{name}") } else { name }
}

/// `name` the `n`th time it is saved, as browsers number them.
fn numbered(name: &str, n: u32) -> String {
   match (n, name.rsplit_once('.')) {
      (0, _) => name.to_owned(),
      (_, Some((stem, kind))) if !stem.is_empty() => format!("{stem} ({n}).{kind}"),
      _ => format!("{name} ({n})"),
   }
}

#[cfg(windows)]
pub use win::{
   ready,
   set,
};

#[cfg(not(windows))]
pub const fn ready() -> bool {
   false
}

#[cfg(not(windows))]
pub fn set(_apps: impl Iterator<Item = LinkApp>, _save: bool) {}

#[cfg(windows)]
mod win {
   use std::{
      ffi::{
         CStr,
         OsString,
         c_void,
      },
      fs,
      os::windows::ffi::{
         OsStrExt as _,
         OsStringExt as _,
      },
      path::{
         Path,
         PathBuf,
      },
      ptr,
      sync::{
         OnceLock,
         atomic::{
            AtomicBool,
            AtomicU8,
            Ordering,
         },
      },
   };

   use phoenix_runtime::{
      LinkApp,
      fetch::{
         self,
         Request,
      },
   };

   use super::{
      in_app,
      numbered,
      parts,
      sent_file,
   };

   type ShellExecuteFn = unsafe extern "system" fn(
      *mut c_void,
      *const u16,
      *const u16,
      *const u16,
      *const u16,
      i32,
   ) -> isize;
   type UrlDownloadFn = unsafe extern "system" fn(
      *mut c_void,
      *const u16,
      *const u16,
      u32,
      *mut c_void,
   ) -> i32;
   type KnownFolderFn =
      unsafe extern "system" fn(*const Guid, u32, *mut c_void, *mut *mut u16) -> i32;
   type FreeFn = unsafe extern "system" fn(*mut c_void);

   #[repr(C)]
   struct Guid(u32, u16, u16, [u8; 8]);

   /// `FOLDERID_Downloads`.
   static DOWNLOADS: Guid = Guid(0x374D_E290, 0x123F, 0x4565, [
      0x91, 0x64, 0x39, 0xC4, 0x92, 0x5E, 0x46, 0x7B,
   ]);
   /// `ShellExecuteW` answers anything above 32 for a success.
   const OPENED: isize = 33;
   /// `RRF_RT_ANY`.
   const ANY: u32 = 0xFFFF;
   /// `HKEY_CLASSES_ROOT`, which Windows sign-extends.
   const CLASSES: isize = 0x8000_0000_u32.cast_signed() as isize;
   /// Longer than any link Discord opens.
   const LONGEST: usize = 8192;

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetModuleHandleW(name: *const u16) -> *mut c_void;
      fn LoadLibraryA(name: *const u8) -> *mut c_void;
      fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
   }

   #[link(name = "advapi32")]
   unsafe extern "system" {
      fn RegGetValueW(
         key: isize,
         path: *const u16,
         value: *const u16,
         flags: u32,
         kind: *mut u32,
         data: *mut c_void,
         len: *mut u32,
      ) -> i32;
   }

   static ORIGINAL: OnceLock<Option<ShellExecuteFn>> = OnceLock::new();
   static APPS: AtomicU8 = AtomicU8::new(0);
   static SAVE: AtomicBool = AtomicBool::new(false);

   const fn bit(app: LinkApp) -> u8 {
      1 << app as u8
   }

   fn on(app: LinkApp) -> bool {
      APPS.load(Ordering::Acquire) & bit(app) != 0
   }

   /// Opens links in `apps`, and saves sent files if `save`.
   pub fn set(apps: impl Iterator<Item = LinkApp>, save: bool) {
      APPS.store(apps.fold(0, |all, app| all | bit(app)), Ordering::Release);
      SAVE.store(save, Ordering::Release);
   }

   fn export(module: &CStr, name: &CStr) -> Option<*const c_void> {
      // SAFETY: a system library, which stays loaded, and NUL-terminated
      // names.
      let found = unsafe {
         let module = LoadLibraryA(module.as_ptr().cast());
         if module.is_null() {
            return None;
         }
         GetProcAddress(module, name.as_ptr().cast()).cast_const()
      };
      (!found.is_null()).then_some(found)
   }

   /// Points Discord's import at [`open`], once.
   pub fn ready() -> bool {
      ORIGINAL
         .get_or_init(|| {
            let real = export(c"shell32.dll", c"ShellExecuteW")?;
            let Some(slot) = import_slot(real as usize) else {
               log::warn!("links: Discord's import of ShellExecuteW was not found");
               return None;
            };
            // SAFETY: the slot is a pointer-aligned word of Discord's import
            // table that held this function, and `open` has its signature. A
            // thread that reads it gets one or the other.
            let swapped = unsafe {
               phoenix_hook::image::swap_words(&[(slot, open as ShellExecuteFn as usize)])
            };
            if let Err(err) = swapped {
               log::warn!("links: {err}");
               return None;
            }
            log::info!("links: hooked Discord's import @ {slot:#x}");
            // SAFETY: the export's own signature.
            Some(unsafe { std::mem::transmute::<*const c_void, ShellExecuteFn>(real) })
         })
         .is_some()
   }

   /// The slot of the running program's import table that holds `real`.
   fn import_slot(real: usize) -> Option<usize> {
      /// Where a PE64 header keeps the import address table's place and size:
      /// the thirteenth directory.
      const TABLE: usize = 24 + 112 + 12 * 8;
      // SAFETY: the program's own headers and import table, mapped for as long
      // as it runs.
      unsafe {
         let base = GetModuleHandleW(ptr::null()).cast::<u8>();
         if base.is_null() {
            return None;
         }
         let read = |at: usize| base.add(at).cast::<u32>().read_unaligned() as usize;
         let headers = read(0x3C);
         let (table, len) = (read(headers + TABLE), read(headers + TABLE + 4));
         (0..len / size_of::<usize>())
            .map(|index| base.addr() + table + index * size_of::<usize>())
            .find(|&slot| ptr::with_exposed_provenance::<usize>(slot).read_unaligned() == real)
      }
   }

   fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
      text.as_ref().encode_wide().chain([0]).collect()
   }

   /// The text at `text`, `None` when it is null, too long or not text.
   ///
   /// # Safety
   ///
   /// `text` is null or a NUL-terminated string.
   unsafe fn read(text: *const u16) -> Option<String> {
      if text.is_null() {
         return None;
      }
      // SAFETY: each word up to the NUL is readable.
      let len = (0..LONGEST).find(|&at| unsafe { text.add(at).read_unaligned() } == 0)?;
      // SAFETY: as above.
      let words = (0..len).map(|at| unsafe { text.add(at).read_unaligned() }).collect::<Vec<_>>();
      String::from_utf16(&words).ok()
   }

   unsafe extern "system" fn open(
      hwnd: *mut c_void,
      operation: *const u16,
      file: *const u16,
      parameters: *const u16,
      directory: *const u16,
      show: i32,
   ) -> isize {
      let Some(&Some(original)) = ORIGINAL.get() else {
         // Swapped in a moment ago on another thread, which sets it next.
         return match *ORIGINAL.wait() {
            // SAFETY: forwards Discord's own arguments.
            Some(original) => unsafe {
               original(hwnd, operation, file, parameters, directory, show)
            },
            None => 0,
         };
      };
      // SAFETY: Discord passes `ShellExecuteW` a NUL-terminated string.
      if let Some(url) = unsafe { read(file) } {
         let handled = std::panic::catch_unwind(|| {
            for link in app_links(&url) {
               let link = wide(&link);
               // SAFETY: Discord's own arguments with another link, which
               // lives through the call.
               let opened =
                  unsafe { original(hwnd, operation, link.as_ptr(), ptr::null(), ptr::null(), show) };
               if opened >= OPENED - 1 {
                  return true;
               }
            }
            SAVE.load(Ordering::Acquire)
               && sent_file(&url).is_some_and(|name| save(url.clone(), name))
         });
         if handled.unwrap_or(false) {
            return OPENED;
         }
      }
      // SAFETY: forwards Discord's own arguments.
      unsafe { original(hwnd, operation, file, parameters, directory, show) }
   }

   /// `url` as the links of installed apps.
   fn app_links(url: &str) -> Vec<String> {
      if APPS.load(Ordering::Acquire) == 0 {
         return Vec::new();
      }
      let url = if on(LinkApp::Spotify) { unshortened(url) } else { url.to_owned() };
      in_app(&url, on)
         .into_iter()
         .filter(|link| link.split_once(':').is_some_and(|(scheme, _)| registered(scheme)))
         .collect()
   }

   /// Where a `spotify.link` leads. Runs on the background thread GPUI opens
   /// links from.
   fn unshortened(url: &str) -> String {
      const HOPS: usize = 5;
      let mut at = url.to_owned();
      for _ in 0..HOPS {
         if !matches!(parts(&at), Some(("spotify.link" | "spotify.app.link", _))) {
            return at;
         }
         let answer = fetch::send(&Request {
            url:              at.clone(),
            method:           "GET".to_owned(),
            headers:          Vec::new(),
            body:             None,
            follow_redirects: false,
         });
         let next = answer.ok().and_then(|answer| {
            answer
               .headers
               .into_iter()
               .find(|(name, _)| name.eq_ignore_ascii_case("location"))
               .map(|(_, to)| to)
         });
         match next {
            Some(next) => at = next,
            None => break,
         }
      }
      url.to_owned()
   }

   /// Whether an app takes `scheme` links. Windows would offer its store for
   /// one that no app takes.
   fn registered(scheme: &str) -> bool {
      let (path, value) = (wide(scheme), wide("URL Protocol"));
      // SAFETY: NUL-terminated names, and nothing asked for but whether the
      // value is there.
      unsafe {
         RegGetValueW(
            CLASSES,
            path.as_ptr(),
            value.as_ptr(),
            ANY,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
         ) == 0
      }
   }

   fn downloads() -> Option<PathBuf> {
      let find = export(c"shell32.dll", c"SHGetKnownFolderPath")?;
      let free = export(c"ole32.dll", c"CoTaskMemFree")?;
      let mut path = ptr::null_mut::<u16>();
      // SAFETY: the exports' own signatures; the path is a NUL-terminated
      // string to free, whatever the call answers.
      unsafe {
         let find = std::mem::transmute::<*const c_void, KnownFolderFn>(find);
         let free = std::mem::transmute::<*const c_void, FreeFn>(free);
         let found = find(&raw const DOWNLOADS, 0, ptr::null_mut(), &raw mut path);
         let words = (found >= 0 && !path.is_null()).then(|| {
            let len = (0..LONGEST * 4).take_while(|&at| *path.add(at) != 0).count();
            std::slice::from_raw_parts(path, len).to_vec()
         });
         free(path.cast());
         words.map(|words| PathBuf::from(OsString::from_wide(&words)))
      }
   }

   fn toast(text: &str) {
      if let Some(platform) = phoenix_runtime::platform() {
         platform.toast(text);
      }
   }

   /// Starts saving the file at `url` as `name`: whether it did.
   fn save(url: String, name: String) -> bool {
      let (Some(folder), Some(download)) =
         (downloads(), export(c"urlmon.dll", c"URLDownloadToFileW"))
      else {
         return false;
      };
      // SAFETY: the export's own signature.
      let download = unsafe { std::mem::transmute::<*const c_void, UrlDownloadFn>(download) };
      std::thread::Builder::new()
         .name("sunbird-save".to_owned())
         .spawn(move || {
            toast(&format!("Downloading {name}"));
            match save_to(&folder, &url, &name, download) {
               Ok(saved) => toast(&format!("Saved {saved} to Downloads")),
               Err(err) => {
                  log::warn!("links: a file was not saved: {err}");
                  toast(&format!("Couldn't save {name}, opening it in your browser"));
                  if let Err(err) = phoenix_ui_desktop::open_url_on_worker(&url) {
                     log::warn!("links: {err}");
                  }
               },
            }
         })
         .is_ok()
   }

   /// Saves the file at `url` in `folder` under a free name like `name`, which
   /// it returns. It has another name until it is whole.
   fn save_to(
      folder: &Path,
      url: &str,
      name: &str,
      download: UrlDownloadFn,
   ) -> Result<String, String> {
      static PARTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
      let part = folder.join(format!(
         "sunbird-{}-{}.part",
         std::process::id(),
         PARTS.fetch_add(1, Ordering::Relaxed)
      ));
      let (from, to) = (wide(url), wide(&part));
      // SAFETY: NUL-terminated strings, and no callback.
      let result =
         unsafe { download(ptr::null_mut(), from.as_ptr(), to.as_ptr(), 0, ptr::null_mut()) };
      let saved = if result < 0 {
         Err(format!("the download failed with {result:#x}"))
      } else {
         mark(&part);
         name_part(folder, &part, name)
      };
      if saved.is_err() {
         let _ = fs::remove_file(&part);
      }
      saved
   }

   /// Marks a file as from the internet, as browsers do, so Windows checks a
   /// program before it runs.
   fn mark(file: &Path) {
      let mut stream = file.as_os_str().to_owned();
      stream.push(":Zone.Identifier");
      if let Err(err) = fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n") {
         log::warn!("links: a saved file could not be marked as downloaded: {err}");
      }
   }

   fn name_part(folder: &Path, part: &Path, name: &str) -> Result<String, String> {
      for n in 0..1000 {
         let name = numbered(name, n);
         let to = folder.join(&name);
         // Claims the name, so a file that appears meanwhile is kept.
         match fs::File::options().write(true).create_new(true).open(&to) {
            Ok(_) => {},
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.to_string()),
         }
         return match fs::rename(part, &to) {
            Ok(()) => Ok(name),
            Err(err) => {
               let _ = fs::remove_file(&to);
               Err(err.to_string())
            },
         };
      }
      Err("every name is taken".to_owned())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn app(url: &str) -> Vec<String> {
      in_app(url, |_| true)
   }

   #[test]
   fn links_become_their_apps_own() {
      for (url, link) in [
         ("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC?si=abc", "spotify://track/4uLU6hMCjMI75M1A2tKUQC"),
         ("https://open.spotify.com/intl-de/album/1", "spotify://album/1"),
         ("https://store.steampowered.com/app/620/Portal_2/", "steam://openurl/https://store.steampowered.com/app/620/Portal_2/"),
         ("https://s.team/a/620", "steam://openurl/https://s.team/a/620"),
         ("https://store.epicgames.com/en-US/p/fortnite?lang=en", "com.epicgames.launcher://store/en-US/p/fortnite"),
         ("https://tidal.com/browse/track/77646169", "tidal://track/77646169"),
         ("https://listen.tidal.com/album/1", "tidal://album/1"),
         ("https://music.apple.com/us/album/x/1?i=2", "itunes://music.apple.com/us/album/x/1?i=2"),
      ] {
         assert_eq!(app(url).first().map(String::as_str), Some(link), "{url}");
      }
   }

   #[test]
   fn other_links_stay_in_the_browser() {
      for url in [
         "https://example.com/track/1",
         "http://open.spotify.com/track/1",
         "https://open.spotify.com/",
         "https://accounts.spotify.com/authorize?client_id=1",
         "https://open.spotify.com.example.com/track/1",
         "https://user@open.spotify.com/track/1",
         "https://store.steampowered.com/",
         // Linking a Steam account.
         "https://steamcommunity.com/openid/login?openid.mode=checkid_setup",
         "https://store.steampowered.com/login/",
         "https://store.epicgames.com/",
         "https://store.steampowered.com/app/1 \" --bad",
      ] {
         assert_eq!(app(url), Vec::<String>::new(), "{url}");
      }
   }

   #[test]
   fn an_app_that_is_off_gets_no_link() {
      let url = "https://open.spotify.com/track/1";
      assert!(in_app(url, |app| app != LinkApp::Spotify).is_empty());
   }

   #[test]
   fn sent_files_are_saved_and_what_a_browser_shows_is_not() {
      let at = |name: &str| format!("https://cdn.discordapp.com/attachments/1/2/{name}?ex=1&is=2&hm=3");
      assert_eq!(sent_file(&at("notes%20v2.zip")).as_deref(), Some("notes v2.zip"));
      assert_eq!(sent_file(&at("song.mp3")).as_deref(), Some("song.mp3"));
      assert_eq!(sent_file(&at("README")).as_deref(), Some("README"));
      assert_eq!(sent_file(&at("cat.PNG")), None);
      assert_eq!(sent_file(&at("clip.mp4")), None);
      assert_eq!(sent_file("https://cdn.discordapp.com/avatars/1/2.zip"), None);
      assert_eq!(sent_file("https://example.com/attachments/1/2/a.zip"), None);
   }

   #[test]
   fn a_sent_name_leaves_no_folder() {
      let at = |name: &str| sent_file(&format!("https://cdn.discordapp.com/attachments/1/2/{name}"));
      assert_eq!(at("..%2F..%5Cevil.exe").as_deref(), Some("_.._evil.exe"));
      assert_eq!(at("a.txt%3Astream").as_deref(), Some("a.txt_stream"));
      assert_eq!(at("CON.zip").as_deref(), Some("_CON.zip"));
      assert_eq!(at("%2E%2E"), None);
   }

   #[test]
   fn a_taken_name_gets_a_number() {
      assert_eq!(numbered("a.tar.gz", 0), "a.tar.gz");
      assert_eq!(numbered("a.zip", 2), "a (2).zip");
      assert_eq!(numbered(".env", 1), ".env (1)");
      assert_eq!(numbered("README", 1), "README (1)");
   }
}
