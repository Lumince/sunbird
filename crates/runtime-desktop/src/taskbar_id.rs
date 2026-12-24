//! A fixed taskbar ID for Discord on Windows, so a shortcut that starts it
//! through `phoenix-inject.exe` groups with its window.
//!
//! Windows groups a window by its process's app ID, or by the exe's path when
//! none is set, and a pinned shortcut by the ID stamped on it or by its own
//! target. A pin of `phoenix-inject.exe` and a window of
//! `DiscordDevelopment.exe` are then two apps with two icons. Sunbird sets
//! [`APP_ID`] for the process before Discord's own code runs, and keeps it if
//! Discord later sets one of its own, so shortcuts stamped with the same ID
//! (`System.AppUserModel.ID`) share one icon with every Discord window.
//!
//! Pinning a running window pins what its relaunch properties name, or the
//! window's own exe when it has none, which starts Discord without Sunbird.
//! So each of Discord's windows also gets the ID and the launcher that started
//! it as its relaunch command, like Electron's `setAppDetails`.

use std::{
   ffi::c_void,
   ptr::{
      NonNull,
      null_mut,
   },
   sync::{
      OnceLock,
      atomic::{
         AtomicPtr,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::Inline;

/// The ID shortcuts are stamped with.
pub const APP_ID: &str = "Sunbird.DiscordPhoenix";

/// Set for the Discord a Sunbird restart starts, read once and removed.
pub const RESTARTED: &str = "SUNBIRD_RESTARTED";

static ORIGINAL: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// When Sunbird was loaded, before Discord's own code ran.
static LOADED: OnceLock<Instant> = OnceLock::new();

/// Whether Discord only just started and nothing asked it to start minimized,
/// as its own and Sunbird's startup settings do with `--start-minimized`. A
/// window that is minimized then is one Discord put back the way it was closed.
pub fn starts_shown() -> bool {
   const STARTING: Duration = Duration::from_secs(20);
   LOADED.get().is_some_and(|loaded| loaded.elapsed() < STARTING)
      && !std::env::args_os().any(|arg| arg == "--start-minimized" || arg == "--start-inactive")
}

type SetId = unsafe extern "system" fn(id: *const u16) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
   fn GetModuleHandleA(name: *const u8) -> *mut c_void;
   fn LoadLibraryA(name: *const u8) -> *mut c_void;
   fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

/// [`APP_ID`] as a NUL-terminated wide string.
fn wide_id() -> Vec<u16> {
   APP_ID.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Sets [`APP_ID`] and hooks `SetCurrentProcessExplicitAppUserModelID` so it
/// stays, from [`crate::prepare`], before Discord's threads run.
pub fn install() {
   let _ = LOADED.set(Instant::now());
   let restarted = std::env::var_os(RESTARTED).is_some();
   if restarted {
      // SAFETY: runs before Discord's threads, so nothing reads the
      // environment concurrently; later restarts set it again.
      unsafe { std::env::remove_var(RESTARTED) };
   }
   // SAFETY: NUL-terminated module names; shell32 is a system library, loaded
   // here when Discord hasn't yet, off the loader lock.
   let module = unsafe {
      let loaded = GetModuleHandleA(c"shell32.dll".as_ptr().cast());
      if loaded.is_null() {
         LoadLibraryA(c"shell32.dll".as_ptr().cast())
      } else {
         loaded
      }
   };
   if module.is_null() {
      log::warn!("taskbar id: shell32 did not load, Discord keeps its own");
      return;
   }
   // SAFETY: a live module and a NUL-terminated name.
   let Some(target) = NonNull::new(unsafe {
      GetProcAddress(module, c"SetCurrentProcessExplicitAppUserModelID".as_ptr().cast())
   }) else {
      log::warn!("taskbar id: no SetCurrentProcessExplicitAppUserModelID, Discord keeps its own");
      return;
   };
   let id = wide_id();
   // SAFETY: the export's own signature, handed a NUL-terminated wide string
   // that outlives the call (Windows copies it).
   let set = unsafe { std::mem::transmute::<NonNull<c_void>, SetId>(target) };
   let result = unsafe { set(id.as_ptr()) };
   if result < 0 {
      log::warn!("taskbar id: setting {APP_ID} failed ({result:#x})");
      return;
   }
   let Some(detour) = NonNull::new((detour as *const ()).cast_mut().cast()) else {
      return;
   };
   // SAFETY: before Discord's threads run; the detour has the export's
   // signature and reads the original from the slot sunhook fills first.
   match unsafe { Inline::attach_into(target, detour, &ORIGINAL) } {
      Ok(_) => log::info!("taskbar id: {APP_ID}"),
      Err(err) => log::warn!("taskbar id: {err}, Discord may set its own later"),
   }
   let _ = std::thread::Builder::new()
      .name("sunbird-taskbar-id".to_owned())
      .spawn(move || window::tag_windows(restarted));
}

/// Keeps [`APP_ID`] when Discord sets its own ID.
unsafe extern "system" fn detour(theirs: *const u16) -> i32 {
   // SAFETY: sunhook stores the original before the jump goes in.
   let original =
      unsafe { std::mem::transmute::<*mut c_void, SetId>(ORIGINAL.load(Ordering::Acquire)) };
   if !theirs.is_null() {
      /// Windows caps an app ID at 128 characters.
      const LONGEST: usize = 128;
      // SAFETY: the caller passes a NUL-terminated wide string, read up to its
      // NUL or Windows' cap.
      let len = (0..LONGEST).take_while(|&at| unsafe { *theirs.add(at) } != 0).count();
      // SAFETY: `len` units before the NUL are readable.
      let theirs = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(theirs, len) });
      log::info!("taskbar id: kept {APP_ID} over Discord's {theirs}");
   }
   let id = wide_id();
   // SAFETY: the original export, handed a NUL-terminated wide string.
   unsafe { original(id.as_ptr()) }
}

pub use window::restore as bring_back;

/// The ID and relaunch properties on each of Discord's top-level windows.
mod window {
   use std::{
      collections::HashSet,
      ffi::c_void,
      path::PathBuf,
      ptr::null_mut,
      time::Duration,
   };

   use super::APP_ID;

   /// What a pin of the window shows and starts.
   const NAME: &str = "Discord (Sunbird)";
   /// GPUI's window class.
   const CLASS: &str = "Zed::Window";
   /// How often windows are looked for while Discord starts, and after.
   const EARLY: Duration = Duration::from_secs(1);
   const LATER: Duration = Duration::from_secs(5);
   const EARLY_LOOKS: u32 = 120;
   /// How long after a restart a minimized window is still brought back.
   const RESTORE_LOOKS: u32 = 15;
   const SW_SHOWNORMAL: i32 = 1;
   const SW_SHOWMAXIMIZED: i32 = 3;
   const WPF_RESTORETOMAXIMIZED: u32 = 2;
   const VT_LPWSTR: u16 = 31;
   const COINIT_MULTITHREADED: u32 = 0;

   #[repr(C)]
   #[derive(Clone, Copy)]
   struct Guid {
      data1: u32,
      data2: u16,
      data3: u16,
      data4: [u8; 8],
   }

   /// `PROPERTYKEY`.
   #[repr(C)]
   struct Key {
      fmtid: Guid,
      pid:   u32,
   }

   /// `PROPVARIANT` holding a `VT_LPWSTR`.
   #[repr(C)]
   struct Variant {
      vt:       u16,
      reserved: [u16; 3],
      text:     *mut u16,
      rest:     usize,
   }

   /// `{886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99}`.
   const IID_PROPERTY_STORE: Guid = Guid {
      data1: 0x886D_8EEB,
      data2: 0x8CF2,
      data3: 0x4446,
      data4: [0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99],
   };
   /// `PKEY_AppUserModel_*`'s format, `{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}`.
   const APP_USER_MODEL: Guid = Guid {
      data1: 0x9F4C_2855,
      data2: 0x9F79,
      data3: 0x4B39,
      data4: [0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3],
   };
   const RELAUNCH_COMMAND: u32 = 2;
   const RELAUNCH_ICON: u32 = 3;
   const RELAUNCH_NAME: u32 = 4;
   const ID: u32 = 5;

   /// `IPropertyStore`'s slots after `IUnknown`'s three.
   const RELEASE: usize = 2;
   const SET_VALUE: usize = 6;
   const COMMIT: usize = 7;

   #[link(name = "user32")]
   unsafe extern "system" {
      fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
      fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
      fn IsWindowVisible(hwnd: isize) -> i32;
      fn GetClassNameW(hwnd: isize, buf: *mut u16, max_count: i32) -> i32;
      fn IsIconic(hwnd: isize) -> i32;
      fn GetWindowPlacement(hwnd: isize, placement: *mut Placement) -> i32;
      fn ShowWindowAsync(hwnd: isize, show: i32) -> i32;
      fn SetForegroundWindow(hwnd: isize) -> i32;
   }

   /// `WINDOWPLACEMENT`.
   #[repr(C)]
   #[derive(Default)]
   struct Placement {
      length:  u32,
      flags:   u32,
      show:    u32,
      min:     [i32; 2],
      max:     [i32; 2],
      normal:  [i32; 4],
   }

   /// Brings `hwnd` back when it opened minimized, true once it did.
   /// GPUI keeps drawing at the restored size when a window it made minimized
   /// is maximized again, so a maximized one passes through its normal size,
   /// which makes GPUI take each size, as a drag does.
   pub fn restore(hwnd: isize) -> bool {
      // SAFETY: a window handle EnumWindows passed.
      if unsafe { IsIconic(hwnd) } == 0 {
         return false;
      }
      let mut placement = Placement {
         length: u32::try_from(size_of::<Placement>()).unwrap_or_default(),
         ..Placement::default()
      };
      // SAFETY: `placement` is a `WINDOWPLACEMENT` with its length filled in.
      let maximized = unsafe { GetWindowPlacement(hwnd, &raw mut placement) } != 0
         && placement.flags & WPF_RESTORETOMAXIMIZED != 0;
      // SAFETY: posts show requests to a live window, in order.
      unsafe {
         ShowWindowAsync(hwnd, SW_SHOWNORMAL);
         if maximized {
            ShowWindowAsync(hwnd, SW_SHOWMAXIMIZED);
         }
         SetForegroundWindow(hwnd);
      }
      log::info!("taskbar id: brought back a window that opened minimized");
      true
   }

   #[link(name = "ole32")]
   unsafe extern "system" {
      fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
      fn CoTaskMemAlloc(size: usize) -> *mut c_void;
      fn CoTaskMemFree(ptr: *mut c_void);
   }

   #[link(name = "shell32")]
   unsafe extern "system" {
      fn SHGetPropertyStoreForWindow(hwnd: isize, iid: *const Guid, out: *mut *mut c_void) -> i32;
   }

   /// The launcher that started Discord, as `"exe" args`, and its icon.
   fn relaunch() -> Option<(String, String)> {
      let exe = PathBuf::from(std::env::var_os("SUNBIRD_RESTART_EXE")?);
      if !exe.is_file() {
         return None;
      }
      let args = std::env::var("SUNBIRD_RESTART_ARGS").unwrap_or_default();
      let exe = exe.display().to_string();
      let command = if args.trim().is_empty() {
         format!("\"{exe}\"")
      } else {
         format!("\"{exe}\" {}", args.trim())
      };
      Some((command, format!("{exe},0")))
   }

   /// Tags each new window of this process, quickly while Discord starts and
   /// then now and then, for windows it opens later.
   pub fn tag_windows(restarted: bool) {
      // SAFETY: no preconditions; this thread is Sunbird's own.
      unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
      let relaunch = relaunch();
      if relaunch.is_none() {
         log::info!("taskbar id: no launcher to relaunch, pins keep Discord's exe");
      }
      let mut tagged = HashSet::new();
      let mut restoring = restarted;
      for look in 0.. {
         for hwnd in windows() {
            if tagged.insert(hwnd) && !tag(hwnd, relaunch.as_ref()) {
               log::warn!("taskbar id: could not tag window {hwnd:#x}");
            }
            if restoring && restore(hwnd) {
               restoring = false;
            }
         }
         if look >= RESTORE_LOOKS {
            restoring = false;
         }
         std::thread::sleep(if look < EARLY_LOOKS { EARLY } else { LATER });
      }
   }

   /// This process's visible GPUI windows.
   fn windows() -> Vec<isize> {
      let mut found = (std::process::id(), Vec::new());
      // SAFETY: `collect` reads and writes `found` only during this call.
      unsafe { EnumWindows(collect, (&raw mut found).addr().cast_signed()) };
      found.1
   }

   unsafe extern "system" fn collect(hwnd: isize, lparam: isize) -> i32 {
      // SAFETY: `lparam` is the `(pid, found)` `windows` passed.
      let found = unsafe { &mut *(lparam as *mut (u32, Vec<isize>)) };
      let mut pid = 0u32;
      let mut class = [0u16; 64];
      // SAFETY: Win32 queries on a window handle EnumWindows passed, into
      // locals of the sizes given.
      let len = unsafe {
         GetWindowThreadProcessId(hwnd, &raw mut pid);
         if pid != found.0 || IsWindowVisible(hwnd) == 0 {
            return 1;
         }
         GetClassNameW(hwnd, class.as_mut_ptr(), 64)
      };
      let len = usize::try_from(len).unwrap_or(0);
      if String::from_utf16_lossy(&class[..len]) == CLASS {
         found.1.push(hwnd);
      }
      1
   }

   /// Sets the ID and, when known, the relaunch properties on `hwnd`.
   fn tag(hwnd: isize, relaunch: Option<&(String, String)>) -> bool {
      let mut store = null_mut();
      let iid = IID_PROPERTY_STORE;
      // SAFETY: a live window and an out pointer to a local.
      if unsafe { SHGetPropertyStoreForWindow(hwnd, &raw const iid, &raw mut store) } < 0
         || store.is_null()
      {
         return false;
      }
      let mut ok = true;
      if let Some((command, icon)) = relaunch {
         ok &= set(store, RELAUNCH_COMMAND, command);
         ok &= set(store, RELAUNCH_ICON, icon);
         ok &= set(store, RELAUNCH_NAME, NAME);
      }
      ok &= set(store, ID, APP_ID);
      // SAFETY: `store` is a live `IPropertyStore`; slot 7 is `Commit`, slot 2
      // `Release`.
      unsafe {
         ok &= method::<unsafe extern "system" fn(*mut c_void) -> i32>(store, COMMIT)(store) >= 0;
         method::<unsafe extern "system" fn(*mut c_void) -> u32>(store, RELEASE)(store);
      }
      ok
   }

   /// `store.SetValue(key, text)`.
   fn set(store: *mut c_void, pid: u32, text: &str) -> bool {
      let units = text.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
      let bytes = units.len() * size_of::<u16>();
      // SAFETY: allocates `bytes`, filled from `units` before use.
      let buf = unsafe { CoTaskMemAlloc(bytes) }.cast::<u16>();
      if buf.is_null() {
         return false;
      }
      // SAFETY: `buf` holds `units.len()` units.
      unsafe { std::ptr::copy_nonoverlapping(units.as_ptr(), buf, units.len()) };
      let key = Key {
         fmtid: APP_USER_MODEL,
         pid,
      };
      let value = Variant {
         vt:       VT_LPWSTR,
         reserved: [0; 3],
         text:     buf,
         rest:     0,
      };
      // SAFETY: slot 6 of a live `IPropertyStore` is `SetValue(key, value)`,
      // which copies the value.
      let result = unsafe {
         method::<unsafe extern "system" fn(*mut c_void, *const Key, *const Variant) -> i32>(
            store, SET_VALUE,
         )(store, &raw const key, &raw const value)
      };
      // SAFETY: allocated above with CoTaskMemAlloc.
      unsafe { CoTaskMemFree(buf.cast()) };
      result >= 0
   }

   /// Slot `index` of the COM object `this`'s vtable.
   ///
   /// # Safety
   /// `this` is a live COM object with at least `index + 1` slots, and `F` the
   /// slot's signature.
   unsafe fn method<F: Copy>(this: *mut c_void, index: usize) -> F {
      // SAFETY: the caller's contract.
      unsafe {
         let vtable = *this.cast::<*const *const c_void>();
         std::mem::transmute_copy::<*const c_void, F>(&*vtable.add(index))
      }
   }
}
