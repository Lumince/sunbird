//! The `window-fit` tweak: Discord's windows maximize into the monitor's work
//! area, the way Electron's frameless windows do, so a popped-out stream no
//! longer reaches under the taskbar, and a window that opens maximized is
//! asked to take its size once more.
//!
//! Windows maximizes a window without a caption over the whole monitor. Like
//! Electron, Sunbird answers `WM_GETMINMAXINFO` for each of Discord's GPUI
//! windows with the monitor's work area, plus the invisible sizing border
//! Windows gives a captioned window, so a maximize lands where a normal
//! window's would. That is a subclass: the window procedure runs GPUI's own
//! first and only adjusts its answer to that one message; every other message
//! passes straight through.
//!
//! A thread of Sunbird's own listens for this process's window events. It
//! subclasses each window as it appears. A pop-out goes back to where the last
//! one was left, below. Any other window, once it has settled:
//! - a maximized window past the work area is moved onto it,
//! - a window that opened maximized is asked to recompute its frame,
//! - a new framed window that opened past the work area is maximized.
//!
//! GPUI is then told the size the window has, since it can keep drawing at an
//! old one.
//!
//! A minimized window is looked at once it is back. GPUI takes the size it
//! comes back with for its layout but leaves what it draws on at the size from
//! before, so Discord opened minimized and then maximized filled only a corner
//! of its window. The window procedure hands GPUI that first `WM_SIZE` twice:
//! it sizes both for the second.
//!
//! Discord also closes with a note of whether it was minimized, and minimizes
//! itself again as it next opens. It is brought back then, unless it was
//! started to be minimized.
//!
//! Pop-outs: with monitors at different scales, Discord can open a pop-out at
//! its size times or divided by the ratio of the two. So the last pop-out's
//! monitor, place in real pixels and whether it was maximized are kept in
//! Sunbird's home ([`Saved`]), and a new pop-out is put back there. A window
//! moved to a monitor of another scale is resized by GPUI as it lands, so it is
//! moved first and sized once it is there, and checked again after. Until it is
//! in place it is cloaked, drawn but not shown, so it doesn't open at one size
//! and jump to another.
//!
//! All of it happens only as a window opens, the moves are posted so the
//! thread never waits on Discord's, and a window being dragged is left alone.

#![cfg_attr(not(windows), allow(dead_code))]

/// A screen rectangle, left, top, right, bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
   pub left:   i32,
   pub top:    i32,
   pub right:  i32,
   pub bottom: i32,
}

impl Rect {
   const fn height(self) -> i32 {
      self.bottom - self.top
   }

   const fn width(self) -> i32 {
      self.right - self.left
   }

   const fn inflate(self, by: i32) -> Self {
      Self {
         left:   self.left - by,
         top:    self.top - by,
         right:  self.right + by,
         bottom: self.bottom + by,
      }
   }
}

/// Where Windows puts a captioned window maximized on a monitor with `work`
/// as its work area: the work area with the sizing border past each edge.
#[must_use]
pub const fn maximized(work: Rect, frame: i32) -> Rect {
   work.inflate(frame)
}

/// `MINMAXINFO`'s maximized position, relative to the monitor, and size, for
/// a window on `monitor` with `work` as its work area.
#[must_use]
pub const fn max_info(monitor: Rect, work: Rect, frame: i32) -> ([i32; 2], [i32; 2]) {
   let to = maximized(work, frame);
   (
      [to.left - monitor.left, to.top - monitor.top],
      [to.width(), to.height()],
   )
}

/// Where a window is.
#[derive(Clone, Copy, Debug)]
pub struct At {
   /// The monitor it is on.
   pub monitor:   Rect,
   pub rect:      Rect,
   pub maximized: bool,
}

/// Where the last pop-out was left, in real pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Saved {
   pub monitor:   Rect,
   /// Its place while not maximized, when it had one on `monitor`.
   pub normal:    Option<Rect>,
   pub maximized: bool,
}

/// The next move that puts a pop-out back, from [`Saved::toward`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
   There,
   /// Move it to its monitor; its size is set once it is there.
   Move(Rect),
   /// Give it this place, then maximize it if asked.
   Set(Rect, bool),
}

impl Saved {
   /// What to keep for a pop-out that is `at`, after `last`. A maximized one
   /// keeps the place it had on the same monitor before.
   #[must_use]
   pub fn of(at: At, last: Option<Self>) -> Self {
      Self {
         monitor:   at.monitor,
         normal:    if at.maximized {
            last.filter(|last| last.monitor == at.monitor).and_then(|last| last.normal)
         } else {
            Some(at.rect)
         },
         maximized: at.maximized,
      }
   }

   /// What brings a window that is `at` closer to here, on a monitor whose
   /// work area is `work`.
   #[must_use]
   pub fn toward(self, at: At, work: Rect) -> Toward {
      /// Windows can round an edge by a pixel.
      const NEAR: i32 = 2;
      let normal = self.normal.unwrap_or_else(|| {
         work.inflate(-(work.width().min(work.height()) / 8))
      });
      if at.monitor != self.monitor {
         return Toward::Move(normal);
      }
      let near = |a: i32, b: i32| (a - b).abs() <= NEAR;
      let placed = near(at.rect.left, normal.left)
         && near(at.rect.top, normal.top)
         && near(at.rect.right, normal.right)
         && near(at.rect.bottom, normal.bottom);
      if at.maximized == self.maximized && (self.maximized || placed) {
         return Toward::There;
      }
      Toward::Set(normal, self.maximized)
   }
}

/// `WM_SIZE`'s kind for a window that was minimized.
const SIZE_MINIMIZED: usize = 1;

/// Whether a window is minimized after a `WM_SIZE` of `kind`, and whether GPUI
/// needs that message again, which it does for the first after a minimize.
#[must_use]
pub const fn sized(was_minimized: bool, kind: usize) -> (bool, bool) {
   let minimized = kind == SIZE_MINIMIZED;
   (minimized, was_minimized && !minimized)
}

/// What to do with a window, from [`decide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
   Leave,
   /// Move the maximized window to this rectangle.
   Place(Rect),
   /// Have the window recompute its frame at the size it has.
   Refresh,
   /// Maximize a window that opened past the work area without being
   /// maximized.
   Maximize,
}

/// The state [`decide`] reads.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
   /// The window just appeared (or the tweak was just turned on).
   pub first:     bool,
   pub maximized: bool,
   /// The window has a sizing frame, as normal windows do and a fullscreen
   /// or popup one doesn't.
   pub framed:    bool,
   pub rect:      Rect,
   pub work:      Rect,
   /// Windows' invisible sizing border at the window's DPI, which a
   /// maximized window reaches past the work area by.
   pub frame:     i32,
}

/// Whether `rect` reaches past `work` on any side by more than a maximized
/// window's border with as much again to spare.
fn overreaches(rect: Rect, work: Rect, frame: i32) -> bool {
   let slack = frame.max(1) * 2;
   rect.left < work.left - slack
      || rect.top < work.top - slack
      || rect.right > work.right + slack
      || rect.bottom > work.bottom + slack
}

#[must_use]
pub fn decide(seen: Seen) -> Fit {
   if seen.maximized {
      if overreaches(seen.rect, seen.work, seen.frame) {
         return Fit::Place(maximized(seen.work, seen.frame));
      }
      return if seen.first { Fit::Refresh } else { Fit::Leave };
   }
   if seen.first
      && seen.framed
      && seen.rect.height() > seen.work.height()
      && overreaches(seen.rect, seen.work, seen.frame)
   {
      return Fit::Maximize;
   }
   Fit::Leave
}

#[cfg(all(windows, target_pointer_width = "64"))]
pub use win::enable;

#[cfg(not(all(windows, target_pointer_width = "64")))]
pub const fn enable(_on: bool) {}

#[cfg(all(windows, target_pointer_width = "64"))]
mod win {
   use std::{
      cell::RefCell,
      collections::HashMap,
      ffi::c_void,
      path::PathBuf,
      sync::{
         OnceLock,
         atomic::{
            AtomicBool,
            AtomicU32,
            Ordering,
         },
      },
      time::{
         Duration,
         Instant,
      },
   };

   use super::{
      At,
      Fit,
      Rect,
      Saved,
      Seen,
      Toward,
      decide,
      max_info,
      sized,
   };

   const CLASS: &str = "Zed::Window";

   const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000A;
   const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
   const EVENT_OBJECT_DESTROY: u32 = 0x8001;
   const EVENT_OBJECT_SHOW: u32 = 0x8002;
   const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
   const WINEVENT_OUTOFCONTEXT: u32 = 0;
   const WINEVENT_SKIPOWNTHREAD: u32 = 1;
   const MONITOR_DEFAULTTONULL: u32 = 0;
   const MONITOR_DEFAULTTONEAREST: u32 = 2;
   const GWL_STYLE: i32 = -16;
   const GWLP_WNDPROC: i32 = -4;
   const WS_THICKFRAME: u32 = 0x0004_0000;
   const WS_POPUP: u32 = 0x8000_0000;
   const SW_SHOWMAXIMIZED: i32 = 3;
   const SW_SHOWNOACTIVATE: i32 = 4;
   const SM_CXSIZEFRAME: i32 = 32;
   const SM_CXPADDEDBORDER: i32 = 92;
   const VK_LBUTTON: i32 = 1;
   const PM_NOREMOVE: u32 = 0;
   const PM_REMOVE: u32 = 1;
   const QS_ALLINPUT: u32 = 0x04FF;
   const WM_NULL: u32 = 0;
   const WM_SIZE: u32 = 0x0005;
   const SIZE_RESTORED: usize = 0;
   const SIZE_MAXIMIZED: usize = 2;
   const WM_QUIT: u32 = 0x0012;
   const WM_GETMINMAXINFO: u32 = 0x0024;
   const WM_NCDESTROY: u32 = 0x0082;
   const SWP_NOSIZE: u32 = 0x0001;
   const SWP_NOMOVE: u32 = 0x0002;
   const SWP_NOZORDER: u32 = 0x0004;
   const SWP_NOACTIVATE: u32 = 0x0010;
   const SWP_FRAMECHANGED: u32 = 0x0020;
   const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
   const INFINITE: u32 = u32::MAX;
   const DWMWA_CLOAK: u32 = 13;

   /// The window property that holds the procedure a subclassed window had.
   const PROP: &[u16] = &[
      b'S' as u16,
      b'u' as u16,
      b'n' as u16,
      b'b' as u16,
      b'i' as u16,
      b'r' as u16,
      b'd' as u16,
      b'F' as u16,
      b'i' as u16,
      b't' as u16,
      0,
   ];

   /// The window property a subclassed window has while it is minimized.
   const MINIMIZED: &[u16] = &[
      b'S' as u16,
      b'u' as u16,
      b'n' as u16,
      b'b' as u16,
      b'i' as u16,
      b'r' as u16,
      b'd' as u16,
      b'M' as u16,
      b'i' as u16,
      b'n' as u16,
      0,
   ];

   /// How long after a window appears it is looked at, so Discord has
   /// placed it.
   const SETTLE: Duration = Duration::from_millis(400);
   /// How long to wait for a drag or a held button to end before looking
   /// again, and how many times.
   const RETRY: Duration = Duration::from_millis(300);
   const TRIES: u8 = 10;
   /// How often a pop-out being put back is looked at, how long a move gets to
   /// take hold before it is asked again, and how many moves it gets.
   const POLL: Duration = Duration::from_millis(30);
   const VERIFY: Duration = Duration::from_millis(250);
   const MOVES: u8 = 4;
   /// How long a cloaked pop-out gets to draw at its new size.
   const DRAW: Duration = Duration::from_millis(60);
   /// The longest a pop-out stays cloaked, in place or not.
   const HIDDEN: Duration = Duration::from_millis(800);
   /// How long after a window was sized GPUI is told its size.
   const TELL: Duration = Duration::from_millis(200);
   /// How long a pop-out has to stay put before its place is saved.
   const STILL: Duration = Duration::from_millis(500);
   /// Where [`Saved`] is kept, in Sunbird's home.
   const FILE: &str = "popout-window.json";

   #[repr(C)]
   #[derive(Default, Clone, Copy)]
   struct Win32Rect {
      left:   i32,
      top:    i32,
      right:  i32,
      bottom: i32,
   }

   impl From<Win32Rect> for Rect {
      fn from(rect: Win32Rect) -> Self {
         Self {
            left:   rect.left,
            top:    rect.top,
            right:  rect.right,
            bottom: rect.bottom,
         }
      }
   }

   impl From<Rect> for Win32Rect {
      fn from(rect: Rect) -> Self {
         Self {
            left:   rect.left,
            top:    rect.top,
            right:  rect.right,
            bottom: rect.bottom,
         }
      }
   }

   #[repr(C)]
   #[derive(Default)]
   struct MonitorInfo {
      size:    u32,
      monitor: Win32Rect,
      work:    Win32Rect,
      flags:   u32,
   }

   /// `MINMAXINFO`.
   #[repr(C)]
   struct MinMaxInfo {
      reserved:      [i32; 2],
      max_size:      [i32; 2],
      max_position:  [i32; 2],
      min_track:     [i32; 2],
      max_track:     [i32; 2],
   }

   #[repr(C)]
   struct Msg {
      hwnd:    isize,
      message: u32,
      wparam:  usize,
      lparam:  isize,
      time:    u32,
      pt:      [i32; 2],
      private: u32,
   }

   type WinEventProc = unsafe extern "system" fn(isize, u32, isize, i32, i32, u32, u32);
   type WndProc = unsafe extern "system" fn(isize, u32, usize, isize) -> isize;

   #[link(name = "user32")]
   unsafe extern "system" {
      fn SetWinEventHook(
         min: u32,
         max: u32,
         module: *mut c_void,
         proc: WinEventProc,
         pid: u32,
         thread: u32,
         flags: u32,
      ) -> isize;
      fn UnhookWinEvent(hook: isize) -> i32;
      fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
      fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
      fn GetClassNameW(hwnd: isize, buf: *mut u16, max_count: i32) -> i32;
      fn IsWindow(hwnd: isize) -> i32;
      fn IsWindowVisible(hwnd: isize) -> i32;
      fn IsIconic(hwnd: isize) -> i32;
      fn IsZoomed(hwnd: isize) -> i32;
      fn GetWindowRect(hwnd: isize, rect: *mut Win32Rect) -> i32;
      fn GetClientRect(hwnd: isize, rect: *mut Win32Rect) -> i32;
      fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
      fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
      fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
      fn CallWindowProcW(proc: WndProc, hwnd: isize, msg: u32, wparam: usize, lparam: isize)
      -> isize;
      fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
      fn GetPropW(hwnd: isize, name: *const u16) -> isize;
      fn SetPropW(hwnd: isize, name: *const u16, data: isize) -> i32;
      fn RemovePropW(hwnd: isize, name: *const u16) -> isize;
      fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
      fn MonitorFromRect(rect: *const Win32Rect, flags: u32) -> isize;
      fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
      fn GetDpiForWindow(hwnd: isize) -> u32;
      fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
      fn GetAsyncKeyState(key: i32) -> i16;
      fn ShowWindowAsync(hwnd: isize, show: i32) -> i32;
      fn SetWindowPos(
         hwnd: isize,
         after: isize,
         x: i32,
         y: i32,
         cx: i32,
         cy: i32,
         flags: u32,
      ) -> i32;
      fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
      fn DispatchMessageW(msg: *const Msg) -> isize;
      fn MsgWaitForMultipleObjects(
         count: u32,
         handles: *const isize,
         wait_all: i32,
         millis: u32,
         wake: u32,
      ) -> u32;
      fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
      fn PostThreadMessageW(thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetCurrentThreadId() -> u32;
      fn LoadLibraryA(name: *const u8) -> *mut c_void;
      fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
   }

   type SetAttribute = unsafe extern "system" fn(isize, u32, *const c_void, u32) -> i32;

   /// Hides `hwnd` from the screen, or shows it again, without Discord or
   /// Windows counting it as hidden or closed: whether that worked.
   fn cloak(hwnd: isize, on: bool) -> bool {
      static SET: OnceLock<Option<SetAttribute>> = OnceLock::new();
      let set = SET.get_or_init(|| {
         // SAFETY: a system library that GPUI's windows already use, and
         // NUL-terminated names.
         let set = unsafe {
            let module = LoadLibraryA(c"dwmapi.dll".as_ptr().cast());
            if module.is_null() {
               return None;
            }
            GetProcAddress(module, c"DwmSetWindowAttribute".as_ptr().cast())
         };
         // SAFETY: the export's own signature; null is `None`.
         unsafe { std::mem::transmute::<*mut c_void, Option<SetAttribute>>(set) }
      });
      let value = i32::from(on);
      // SAFETY: `DWMWA_CLOAK` reads a `BOOL`, for a window of this process.
      set.is_some_and(|set| unsafe {
         set(
            hwnd,
            DWMWA_CLOAK,
            (&raw const value).cast(),
            u32::try_from(size_of::<i32>()).unwrap_or_default(),
         ) >= 0
      })
   }

   static ON: AtomicBool = AtomicBool::new(false);
   static STARTED: OnceLock<()> = OnceLock::new();
   static THREAD: AtomicU32 = AtomicU32::new(0);

   pub fn enable(on: bool) {
      ON.store(on, Ordering::Release);
      if on {
         STARTED.get_or_init(|| {
            let spawned = std::thread::Builder::new()
               .name("sunbird-window-fit".into())
               .spawn(run);
            if let Err(err) = spawned {
               log::warn!("window fit: could not start its thread: {err}");
            }
         });
      }
      let thread = THREAD.load(Ordering::Acquire);
      if thread != 0 {
         // SAFETY: wakes the watcher's own message loop; a thread that has
         // exited just drops it.
         unsafe { PostThreadMessageW(thread, WM_NULL, 0, 0) };
      }
   }

   /// A monitor's rectangle and work area.
   fn areas(monitor: isize) -> Option<(Rect, Rect)> {
      let mut info = MonitorInfo {
         size: u32::try_from(size_of::<MonitorInfo>()).unwrap_or_default(),
         ..MonitorInfo::default()
      };
      // SAFETY: a monitor handle Win32 returned, into a local with its size
      // filled in.
      if monitor == 0 || unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
         return None;
      }
      Some((info.monitor.into(), info.work.into()))
   }

   /// The monitor `hwnd` is on, its work area and its sizing border.
   fn placement(hwnd: isize) -> Option<(Rect, Rect, i32)> {
      // SAFETY: Win32 queries on a live window handle.
      unsafe {
         let (monitor, work) = areas(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))?;
         let dpi = GetDpiForWindow(hwnd).max(96);
         let frame = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
            + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
         Some((monitor, work, frame))
      }
   }

   /// The work area of the monitor `saved` was on, while it is still there.
   fn work_of(saved: Saved) -> Option<Rect> {
      let rect = Win32Rect::from(saved.monitor);
      // SAFETY: reads a local rectangle.
      let monitor = unsafe { MonitorFromRect(&raw const rect, MONITOR_DEFAULTTONULL) };
      areas(monitor).filter(|&(monitor, _)| monitor == saved.monitor).map(|(_, work)| work)
   }

   /// Whether `hwnd` has a sizing frame, which a fullscreen window drops.
   fn framed(hwnd: isize) -> bool {
      // SAFETY: a Win32 query on a window handle.
      let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) }.cast_unsigned();
      style & WS_THICKFRAME != 0 && style & WS_POPUP == 0
   }

   /// Where `hwnd` is, `None` while it is hidden or minimized.
   fn at(hwnd: isize) -> Option<At> {
      let mut rect = Win32Rect::default();
      // SAFETY: Win32 queries on a window handle, into a local.
      let maximized = unsafe {
         if IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || GetWindowRect(hwnd, &raw mut rect) == 0
         {
            return None;
         }
         IsZoomed(hwnd) != 0
      };
      let (monitor, ..) = placement(hwnd)?;
      Some(At {
         monitor,
         rect: rect.into(),
         maximized,
      })
   }

   fn file() -> Option<PathBuf> {
      phoenix_runtime::state().map(|state| state.home.join(FILE))
   }

   fn load() -> Option<Saved> {
      serde_json::from_slice(&std::fs::read(file()?).ok()?).ok()
   }

   fn save(saved: Saved) {
      let Some(path) = file() else {
         return;
      };
      if let Err(err) = phoenix_runtime::located::save(&path, &saved) {
         log::warn!("window fit: {}: {err}", path.display());
      }
   }

   /// The subclass: GPUI's own procedure answers every message. While the
   /// tweak is held its answer to `WM_GETMINMAXINFO` gets the work area's
   /// maximized size and place, and it gets the `WM_SIZE` that ends a minimize
   /// twice.
   unsafe extern "system" fn procedure(
      hwnd: isize,
      msg: u32,
      wparam: usize,
      lparam: isize,
   ) -> isize {
      // SAFETY: the property holds the procedure `subclass` replaced, and is
      // set before this procedure is.
      let raw = unsafe { GetPropW(hwnd, PROP.as_ptr()) };
      if raw == 0 {
         // SAFETY: no procedure to forward to, so Windows' default answers.
         return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
      }
      // SAFETY: a non-null window procedure address, stored by `subclass`.
      let theirs: WndProc = unsafe { std::mem::transmute::<isize, WndProc>(raw) };
      if msg == WM_NCDESTROY {
         // SAFETY: puts GPUI's procedure back on a window this thread owns
         // and drops the property before the window goes.
         unsafe {
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, raw);
            RemovePropW(hwnd, PROP.as_ptr());
            RemovePropW(hwnd, MINIMIZED.as_ptr());
         }
      }
      // SAFETY: forwards the message to the window's own procedure.
      let answer = unsafe { CallWindowProcW(theirs, hwnd, msg, wparam, lparam) };
      if msg == WM_SIZE {
         // SAFETY: a property of a window this thread owns, and the same
         // message again, which holds only numbers.
         unsafe {
            let (minimized, again) = sized(GetPropW(hwnd, MINIMIZED.as_ptr()) != 0, wparam);
            if minimized {
               SetPropW(hwnd, MINIMIZED.as_ptr(), 1);
            } else if again {
               RemovePropW(hwnd, MINIMIZED.as_ptr());
               if ON.load(Ordering::Acquire) {
                  return CallWindowProcW(theirs, hwnd, msg, wparam, lparam);
               }
            }
         }
      }
      if msg == WM_GETMINMAXINFO
         && lparam != 0
         && ON.load(Ordering::Acquire)
         && let Some((monitor, work, frame)) = placement(hwnd)
      {
         let (position, size) = max_info(monitor, work, frame);
         // SAFETY: `WM_GETMINMAXINFO`'s `lparam` is the `MINMAXINFO` to fill.
         let info = unsafe { &mut *(lparam as *mut MinMaxInfo) };
         info.max_position = position;
         info.max_size = size;
         info.max_track[0] = info.max_track[0].max(size[0]);
         info.max_track[1] = info.max_track[1].max(size[1]);
      }
      answer
   }

   /// Puts [`procedure`] in front of `hwnd`'s own, once. It stays while the
   /// tweak is off, and something else may have put its own in front of it
   /// since, so only the property tells whether it is there. In twice, it would
   /// forward to the one that forwards to it.
   fn subclass(hwnd: isize) {
      let ours = (procedure as WndProc as usize).cast_signed();
      // SAFETY: reads and replaces the procedure of a window of this
      // process; the property is set first so `procedure` always finds the
      // one it forwards to.
      unsafe {
         if GetPropW(hwnd, PROP.as_ptr()) != 0 {
            return;
         }
         let theirs = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
         if theirs == 0 || theirs == ours {
            return;
         }
         if SetPropW(hwnd, PROP.as_ptr(), theirs) == 0 {
            return;
         }
         if IsIconic(hwnd) != 0 {
            SetPropW(hwnd, MINIMIZED.as_ptr(), 1);
         }
         let replaced = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, ours);
         if replaced == 0 {
            RemovePropW(hwnd, PROP.as_ptr());
            RemovePropW(hwnd, MINIMIZED.as_ptr());
            return;
         }
         if replaced != theirs {
            SetPropW(hwnd, PROP.as_ptr(), replaced);
         }
      }
   }

   /// What a window's next look does.
   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   enum Step {
      /// See how it opened.
      Look,
      /// Put it back where the last pop-out was, after this many moves.
      Restore(u8),
      /// See that it stayed there, after this many moves.
      Stay(u8),
      /// Tell GPUI the size it has.
      Tell,
      /// Save where the pop-out was left.
      Save,
   }

   struct Window {
      first:  bool,
      due:    Option<Instant>,
      tries:  u8,
      step:   Step,
      popout: bool,
      /// It opened hidden or minimized, and is looked at once it is not.
      waits:  bool,
      /// It has opened, so a pop-out's moves are the user's from here on.
      opened: bool,
      /// When it was cloaked, until it is shown.
      hidden: Option<Instant>,
      /// The last move it was asked to make, and when.
      asked:  Option<(Toward, Instant)>,
   }

   #[derive(Default)]
   struct Tracker {
      windows:  HashMap<isize, Window>,
      dragging: Option<isize>,
      /// Discord's own windows: the first it opens, or all that were open
      /// when the tweak was turned on. One that opens beside them is a
      /// pop-out.
      mains:    Vec<isize>,
      /// Where the last pop-out was left, and whether the file has it.
      saved:    Option<Saved>,
      unsaved:  bool,
   }

   thread_local! {
      static TRACKER: RefCell<Tracker> = RefCell::new(Tracker::default());
   }

   fn run() {
      let mut msg = Msg {
         hwnd:    0,
         message: 0,
         wparam:  0,
         lparam:  0,
         time:    0,
         pt:      [0; 2],
         private: 0,
      };
      // SAFETY: makes this thread's message queue before its id is shared.
      unsafe {
         PeekMessageW(&raw mut msg, 0, 0, 0, PM_NOREMOVE);
         THREAD.store(GetCurrentThreadId(), Ordering::Release);
      }
      let mut hooks: Vec<isize> = Vec::new();
      loop {
         let on = ON.load(Ordering::Acquire);
         if on && hooks.is_empty() {
            hooks = hook();
            TRACKER.with_borrow_mut(|tracker| tracker.saved = load());
            seed();
            log::info!("window fit: watching Discord's windows");
         } else if !on && !hooks.is_empty() {
            for hook in std::mem::take(&mut hooks) {
               // SAFETY: a hook this thread set.
               unsafe { UnhookWinEvent(hook) };
            }
            save_changed();
            let open = TRACKER
               .with_borrow(|tracker| tracker.windows.keys().copied().collect::<Vec<_>>());
            for hwnd in open {
               reveal(hwnd);
            }
            TRACKER.with_borrow_mut(|tracker| *tracker = Tracker::default());
            log::info!("window fit: stopped");
         }
         let wait = if hooks.is_empty() { INFINITE } else { next_wait() };
         // SAFETY: waits on this thread's own queue with no handles.
         unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, wait, QS_ALLINPUT) };
         // SAFETY: drains this thread's queue; WinEvent callbacks run in here.
         while unsafe { PeekMessageW(&raw mut msg, 0, 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_QUIT {
               return;
            }
            // SAFETY: a message this thread just took off its queue.
            unsafe { DispatchMessageW(&raw const msg) };
         }
         if !hooks.is_empty() {
            due_checks();
         }
      }
   }

   fn hook() -> Vec<isize> {
      let pid = std::process::id();
      let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNTHREAD;
      [
         (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
         (EVENT_OBJECT_DESTROY, EVENT_OBJECT_SHOW),
         (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
      ]
      .into_iter()
      .filter_map(|(min, max)| {
         // SAFETY: an out-of-context hook on this process, delivered to this
         // thread's message loop.
         let hook =
            unsafe { SetWinEventHook(min, max, std::ptr::null_mut(), event, pid, 0, flags) };
         if hook == 0 {
            log::warn!("window fit: could not watch window events {min:#x}..{max:#x}");
            None
         } else {
            Some(hook)
         }
      })
      .collect()
   }

   /// Takes in the windows already open when the tweak is turned on, as if
   /// they had just appeared.
   fn seed() {
      let mut found: Vec<isize> = Vec::new();
      // SAFETY: `collect` writes `found` only during this call.
      unsafe { EnumWindows(collect, (&raw mut found).addr().cast_signed()) };
      for hwnd in found {
         appeared(hwnd, true);
      }
   }

   unsafe extern "system" fn collect(hwnd: isize, lparam: isize) -> i32 {
      // SAFETY: `lparam` is the vector `seed` passed.
      let found = unsafe { &mut *(lparam as *mut Vec<isize>) };
      if ours(hwnd) {
         found.push(hwnd);
      }
      1
   }

   /// A visible GPUI window of this process.
   fn ours(hwnd: isize) -> bool {
      let mut pid = 0u32;
      let mut class = [0u16; 64];
      // SAFETY: Win32 queries on a window handle, into locals of the sizes
      // given.
      let len = unsafe {
         GetWindowThreadProcessId(hwnd, &raw mut pid);
         if pid != std::process::id() || IsWindowVisible(hwnd) == 0 {
            return false;
         }
         GetClassNameW(hwnd, class.as_mut_ptr(), 64)
      };
      let len = usize::try_from(len).unwrap_or(0);
      String::from_utf16_lossy(&class[..len]) == CLASS
   }

   unsafe extern "system" fn event(
      _hook: isize,
      event: u32,
      hwnd: isize,
      object: i32,
      child: i32,
      _thread: u32,
      _time: u32,
   ) {
      if hwnd == 0 || object != 0 || child != 0 || !ON.load(Ordering::Acquire) {
         return;
      }
      if event == EVENT_OBJECT_DESTROY {
         let popout = TRACKER.with_borrow_mut(|tracker| {
            tracker.mains.retain(|&main| main != hwnd);
            if tracker.dragging == Some(hwnd) {
               tracker.dragging = None;
            }
            tracker.windows.remove(&hwnd).is_some_and(|window| window.popout)
         });
         if popout {
            save_changed();
         }
         return;
      }
      if !ours(hwnd) {
         return;
      }
      match event {
         EVENT_SYSTEM_MOVESIZESTART => {
            TRACKER.with_borrow_mut(|tracker| {
               tracker.dragging = Some(hwnd);
               // A pop-out the user already moves is theirs to place.
               if let Some(window) = tracker.windows.get_mut(&hwnd)
                  && window.popout
                  && !window.opened
               {
                  window.opened = true;
                  window.first = false;
                  window.due = None;
               }
            });
            reveal(hwnd);
         },
         EVENT_SYSTEM_MOVESIZEEND => {
            TRACKER.with_borrow_mut(|tracker| tracker.dragging = None);
            moved(hwnd);
         },
         EVENT_OBJECT_LOCATIONCHANGE => {
            back(hwnd);
            moved(hwnd);
         },
         EVENT_OBJECT_SHOW => {
            appeared(hwnd, false);
            back(hwnd);
         },
         _ => {},
      }
   }

   /// Subclasses a window the first time it shows and schedules one look.
   /// `open` is for the windows found when the tweak is turned on.
   fn appeared(hwnd: isize, open: bool) {
      let now = Instant::now();
      let framed = framed(hwnd);
      // Cloaked first, so it is on screen for as little as possible.
      let restores = framed
         && !open
         && TRACKER.with_borrow(|tracker| {
            !tracker.windows.contains_key(&hwnd)
               && !tracker.mains.is_empty()
               && tracker.saved.is_some_and(|saved| work_of(saved).is_some())
         });
      let hidden = (restores && cloak(hwnd, true)).then_some(now);
      let new = TRACKER.with_borrow_mut(|tracker| {
         if tracker.windows.contains_key(&hwnd) {
            return false;
         }
         let popout = framed && !open && !tracker.mains.is_empty();
         if framed && !popout {
            tracker.mains.push(hwnd);
         }
         let settle = if restores { Duration::ZERO } else { SETTLE };
         tracker.windows.insert(hwnd, Window {
            first: true,
            due: Some(now + settle),
            tries: 0,
            step: if restores { Step::Restore(0) } else { Step::Look },
            popout,
            waits: false,
            opened: false,
            hidden,
            asked: None,
         });
         true
      });
      if new {
         subclass(hwnd);
      }
   }

   /// Schedules the first look at a window that opened hidden or minimized,
   /// once it is neither.
   fn back(hwnd: isize) {
      // SAFETY: a Win32 query on a window handle.
      if unsafe { IsIconic(hwnd) } != 0 {
         return;
      }
      TRACKER.with_borrow_mut(|tracker| {
         if let Some(window) = tracker.windows.get_mut(&hwnd)
            && std::mem::take(&mut window.waits)
         {
            window.tries = 0;
            window.due = Some(Instant::now() + SETTLE);
         }
      });
   }

   /// Notes where the user left a pop-out, to save once it stays put.
   fn moved(hwnd: isize) {
      let opened = TRACKER.with_borrow(|tracker| {
         tracker.windows.get(&hwnd).is_some_and(|window| window.popout && window.opened)
      });
      if !opened || !framed(hwnd) {
         return;
      }
      let Some(at) = at(hwnd) else {
         return;
      };
      TRACKER.with_borrow_mut(|tracker| {
         let saved = Saved::of(at, tracker.saved);
         if tracker.saved == Some(saved) {
            return;
         }
         tracker.saved = Some(saved);
         tracker.unsaved = true;
         if let Some(window) = tracker.windows.get_mut(&hwnd)
            && (window.due.is_none() || window.step == Step::Save)
         {
            window.step = Step::Save;
            window.due = Some(Instant::now() + STILL);
         }
      });
   }

   /// Writes where the last pop-out was left, if that changed.
   fn save_changed() {
      let saved = TRACKER.with_borrow_mut(|tracker| {
         std::mem::take(&mut tracker.unsaved).then_some(tracker.saved).flatten()
      });
      if let Some(saved) = saved {
         save(saved);
      }
   }

   /// Schedules `hwnd`'s next look.
   fn next(hwnd: isize, step: Step, due: Instant) {
      TRACKER.with_borrow_mut(|tracker| {
         if let Some(window) = tracker.windows.get_mut(&hwnd) {
            window.step = step;
            window.due = Some(due);
            window.tries = 0;
         }
      });
   }

   /// Shows a pop-out that was cloaked while it was put in place.
   fn reveal(hwnd: isize) {
      let hidden = TRACKER.with_borrow_mut(|tracker| {
         tracker.windows.get_mut(&hwnd).and_then(|window| window.hidden.take())
      });
      if hidden.is_some() && !cloak(hwnd, false) {
         log::warn!("window fit: could not show a pop-out again");
      }
   }

   /// Ends `hwnd`'s opening: a pop-out's moves are the user's from here on.
   fn opened(hwnd: isize) {
      reveal(hwnd);
      TRACKER.with_borrow_mut(|tracker| {
         if let Some(window) = tracker.windows.get_mut(&hwnd) {
            window.opened = true;
            window.first = false;
            window.due = None;
         }
      });
   }

   fn next_wait() -> u32 {
      let now = Instant::now();
      TRACKER.with_borrow(|tracker| {
         tracker
            .windows
            .values()
            .filter_map(|window| window.due)
            .min()
            .map_or(INFINITE, |due| {
               u32::try_from(due.saturating_duration_since(now).as_millis())
                  .unwrap_or(INFINITE - 1)
            })
      })
   }

   fn due_checks() {
      let now = Instant::now();
      let due: Vec<isize> = TRACKER.with_borrow(|tracker| {
         tracker
            .windows
            .iter()
            .filter(|(_, window)| window.due.is_some_and(|at| at <= now))
            .map(|(hwnd, _)| *hwnd)
            .collect()
      });
      for hwnd in due {
         check(hwnd, now);
      }
   }

   fn check(hwnd: isize, now: Instant) {
      // SAFETY: Win32 queries on a window handle that may have gone.
      if unsafe { IsWindow(hwnd) } == 0 {
         TRACKER.with_borrow_mut(|tracker| tracker.windows.remove(&hwnd));
         return;
      }
      let Some(step) = TRACKER.with_borrow_mut(|tracker| {
         tracker.windows.get_mut(&hwnd).map(|window| {
            if window.step == Step::Save {
               window.due = None;
            }
            window.step
         })
      }) else {
         return;
      };
      if step == Step::Save {
         save_changed();
         return;
      }
      // SAFETY: as above.
      let hidden = unsafe { IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 };
      // SAFETY: reads the button's state; the top bit says it is down.
      let held = unsafe { GetAsyncKeyState(VK_LBUTTON) } < 0;
      // The button may still be down from the click that opened a pop-out.
      let held = held && !matches!(step, Step::Restore(_));
      let dragging = TRACKER.with_borrow(|tracker| tracker.dragging.is_some());
      if hidden || held || dragging {
         reveal(hwnd);
         let shows = TRACKER.with_borrow_mut(|tracker| {
            let main = tracker.mains.contains(&hwnd);
            if let Some(window) = tracker.windows.get_mut(&hwnd) {
               if hidden && step == Step::Look {
                  window.waits = true;
                  window.due = None;
                  return main && window.first;
               }
               window.tries += 1;
               window.due = (!hidden && window.tries < TRIES).then(|| now + RETRY);
               if window.due.is_none() {
                  window.first = false;
                  window.opened = true;
               }
            }
            false
         });
         if shows && crate::taskbar_id::starts_shown() {
            crate::taskbar_id::bring_back(hwnd);
         }
         return;
      }
      match step {
         Step::Look => look(hwnd, now),
         Step::Restore(moves) => {
            if !restore(hwnd, moves, now, false) {
               opened(hwnd);
            }
         },
         Step::Stay(moves) => {
            if !restore(hwnd, moves, now, true) {
               opened(hwnd);
            }
         },
         Step::Tell => {
            tell(hwnd);
            opened(hwnd);
         },
         Step::Save => {},
      }
   }

   /// Puts a pop-out back where the last one was left, a move at a time:
   /// whether it is, or is on its way. `stayed` once it was there before.
   fn restore(hwnd: isize, moves: u8, now: Instant, stayed: bool) -> bool {
      let found = TRACKER.with_borrow(|tracker| {
         let window = tracker.windows.get(&hwnd).filter(|window| !window.opened)?;
         Some((tracker.saved?, window.asked, window.hidden))
      });
      let Some((saved, asked, hidden)) = found.filter(|_| framed(hwnd)) else {
         return false;
      };
      if hidden.is_some_and(|since| now.duration_since(since) >= HIDDEN) {
         reveal(hwnd);
      }
      let (Some(work), Some(at)) = (work_of(saved), at(hwnd)) else {
         return false;
      };
      let toward = saved.toward(at, work);
      if toward == Toward::There {
         tell(hwnd);
         if hidden.is_some() && asked.is_none_or(|(last, _)| last != Toward::There) {
            // It draws at this size once before it is shown.
            ask(hwnd, toward, now);
            next(hwnd, Step::Restore(moves), now + DRAW);
            return true;
         }
         reveal(hwnd);
         if stayed {
            opened(hwnd);
         } else {
            // Discord can size a window it just opened after this.
            next(hwnd, Step::Stay(moves), now + VERIFY);
         }
         return true;
      }
      // The last move is posted, and Discord may not have come to it yet.
      if !stayed
         && asked.is_some_and(|(last, when)| last == toward && now.duration_since(when) < VERIFY)
      {
         next(hwnd, Step::Restore(moves), now + POLL);
         return true;
      }
      if moves >= MOVES {
         log::warn!("window fit: a pop-out wouldn't go back to {saved:?}, it is at {at:?}");
         return false;
      }
      // SAFETY: posts moves and shows to a live window, in order, without
      // waiting on its thread.
      unsafe {
         if at.maximized {
            ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
         }
         match toward {
            Toward::There => {},
            Toward::Move(to) => place(hwnd, to),
            Toward::Set(to, maximize) => {
               place(hwnd, to);
               if maximize {
                  ShowWindowAsync(hwnd, SW_SHOWMAXIMIZED);
               }
            },
         }
      }
      log::info!("window fit: {toward:?} for a pop-out at {at:?}");
      ask(hwnd, toward, now);
      next(hwnd, Step::Restore(moves + 1), now + POLL);
      true
   }

   /// Notes the move `hwnd` was just asked to make.
   fn ask(hwnd: isize, toward: Toward, now: Instant) {
      TRACKER.with_borrow_mut(|tracker| {
         if let Some(window) = tracker.windows.get_mut(&hwnd) {
            window.asked = Some((toward, now));
         }
      });
   }

   /// Posts a move of `hwnd` to `to`.
   fn place(hwnd: isize, to: Rect) {
      // SAFETY: posts a move to a window handle without waiting on its thread.
      unsafe {
         SetWindowPos(
            hwnd,
            0,
            to.left,
            to.top,
            to.width(),
            to.height(),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS,
         );
      }
   }

   /// Posts GPUI the size `hwnd` has, as Windows does when that changes.
   fn tell(hwnd: isize) {
      let mut client = Win32Rect::default();
      // SAFETY: Win32 queries on a window handle into a local, and a posted
      // `WM_SIZE` with the size just read.
      unsafe {
         if IsIconic(hwnd) != 0 || GetClientRect(hwnd, &raw mut client) == 0 {
            return;
         }
         let (Ok(width), Ok(height)) = (u16::try_from(client.right), u16::try_from(client.bottom))
         else {
            return;
         };
         if width == 0 || height == 0 {
            return;
         }
         let kind = if IsZoomed(hwnd) != 0 { SIZE_MAXIMIZED } else { SIZE_RESTORED };
         let size = u32::from(height) << 16 | u32::from(width);
         PostMessageW(hwnd, WM_SIZE, kind, size as isize);
      }
   }

   /// Sizes a window that just opened, where [`decide`] says so.
   fn look(hwnd: isize, now: Instant) {
      let first = TRACKER.with_borrow_mut(|tracker| {
         tracker.windows.get_mut(&hwnd).is_some_and(|window| {
            window.due = None;
            std::mem::replace(&mut window.first, false)
         })
      });
      let Some(seen) = seen(hwnd, first) else {
         opened(hwnd);
         return;
      };
      let fit = decide(seen);
      // SAFETY: posts a move or a show to a live window without waiting on
      // its thread.
      unsafe {
         match fit {
            Fit::Leave => {
               opened(hwnd);
               return;
            },
            Fit::Place(to) => place(hwnd, to),
            Fit::Refresh => {
               SetWindowPos(
                  hwnd,
                  0,
                  0,
                  0,
                  0,
                  0,
                  SWP_NOMOVE
                     | SWP_NOSIZE
                     | SWP_NOZORDER
                     | SWP_NOACTIVATE
                     | SWP_FRAMECHANGED
                     | SWP_ASYNCWINDOWPOS,
               );
            },
            Fit::Maximize => {
               ShowWindowAsync(hwnd, SW_SHOWMAXIMIZED);
            },
         }
      }
      log::info!(
         "window fit: {fit:?} for a window {} at {:?}, work area {:?}",
         if first { "just opened" } else { "maximized" },
         seen.rect,
         seen.work,
      );
      next(hwnd, Step::Tell, now + TELL);
   }

   fn seen(hwnd: isize, first: bool) -> Option<Seen> {
      let mut rect = Win32Rect::default();
      let (_, work, frame) = placement(hwnd)?;
      // SAFETY: Win32 queries on a live window handle into a local.
      unsafe {
         if GetWindowRect(hwnd, &raw mut rect) == 0 {
            return None;
         }
         Some(Seen {
            first,
            maximized: IsZoomed(hwnd) != 0,
            framed: framed(hwnd),
            rect: rect.into(),
            work,
            frame,
         })
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   /// A 1920x1080 monitor with a 48 px taskbar along the bottom.
   const MONITOR: Rect = Rect {
      left:   0,
      top:    0,
      right:  1920,
      bottom: 1080,
   };
   const WORK: Rect = Rect {
      left:   0,
      top:    0,
      right:  1920,
      bottom: 1032,
   };

   fn seen(first: bool, maximized: bool, rect: Rect) -> Seen {
      Seen {
         first,
         maximized,
         framed: true,
         rect,
         work: WORK,
         frame: 8,
      }
   }

   const FITTED: Rect = Rect {
      left:   -8,
      top:    -8,
      right:  1928,
      bottom: 1040,
   };

   const UNDER_TASKBAR: Rect = Rect {
      left:   -8,
      top:    -8,
      right:  1928,
      bottom: 1088,
   };

   #[test]
   fn repeats_the_size_a_window_comes_back_with() {
      const RESTORED: usize = 0;
      const MAXIMIZED: usize = 2;
      assert_eq!(sized(false, SIZE_MINIMIZED), (true, false));
      assert_eq!(sized(true, SIZE_MINIMIZED), (true, false));
      assert_eq!(sized(true, MAXIMIZED), (false, true));
      assert_eq!(sized(true, RESTORED), (false, true));
      assert_eq!(sized(false, MAXIMIZED), (false, false));
   }

   #[test]
   fn a_maximize_lands_on_the_work_area_like_a_captioned_window() {
      assert_eq!(max_info(MONITOR, WORK, 8), ([-8, -8], [1936, 1048]));
      let second = Rect {
         left:   1920,
         top:    0,
         right:  3840,
         bottom: 1080,
      };
      let work = Rect {
         bottom: 1040,
         ..second
      };
      assert_eq!(max_info(second, work, 8), ([-8, -8], [1936, 1056]));
   }

   #[test]
   fn a_window_that_opens_maximized_takes_its_size_again() {
      assert_eq!(decide(seen(true, true, FITTED)), Fit::Refresh);
   }

   #[test]
   fn a_fitted_maximized_window_is_left_alone() {
      assert_eq!(decide(seen(false, true, FITTED)), Fit::Leave);
   }

   #[test]
   fn a_maximized_window_under_the_taskbar_moves_onto_the_work_area() {
      assert_eq!(decide(seen(true, true, UNDER_TASKBAR)), Fit::Place(FITTED));
      assert_eq!(decide(seen(false, true, UNDER_TASKBAR)), Fit::Place(FITTED));
   }

   #[test]
   fn a_new_window_past_the_work_area_is_maximized() {
      assert_eq!(decide(seen(true, false, UNDER_TASKBAR)), Fit::Maximize);
   }

   #[test]
   fn a_fullscreen_or_older_window_is_left_alone() {
      let mut popup = seen(true, false, UNDER_TASKBAR);
      popup.framed = false;
      assert_eq!(decide(popup), Fit::Leave);
      assert_eq!(decide(seen(false, false, UNDER_TASKBAR)), Fit::Leave);
   }

   #[test]
   fn a_normal_window_is_left_alone() {
      let small = Rect {
         left:   100,
         top:    100,
         right:  900,
         bottom: 700,
      };
      assert_eq!(decide(seen(true, false, small)), Fit::Leave);
   }

   /// A 1920x1080 monitor at 100% left of a 2560x1440 one at 125%, and a
   /// pop-out Discord opened at its size divided by 1.25.
   const LEFT: Rect = Rect {
      left:   -1920,
      top:    0,
      right:  0,
      bottom: 1080,
   };
   const LEFT_WORK: Rect = Rect {
      bottom: 1022,
      ..LEFT
   };
   const RIGHT: Rect = Rect {
      left:   0,
      top:    0,
      right:  2560,
      bottom: 1440,
   };
   const SHRUNK: Rect = Rect {
      left:   -1920,
      top:    0,
      right:  -384,
      bottom: 818,
   };
   const PLACE: Rect = Rect {
      left:   -1700,
      top:    100,
      right:  -500,
      bottom: 800,
   };

   fn at(monitor: Rect, rect: Rect, maximized: bool) -> At {
      At {
         monitor,
         rect,
         maximized,
      }
   }

   #[test]
   fn a_popout_left_maximized_opens_maximized() {
      let saved = Saved {
         monitor:   LEFT,
         normal:    Some(PLACE),
         maximized: true,
      };
      assert_eq!(
         saved.toward(at(LEFT, SHRUNK, false), LEFT_WORK),
         Toward::Set(PLACE, true)
      );
      let full = maximized(LEFT_WORK, 8);
      assert_eq!(saved.toward(at(LEFT, full, true), LEFT_WORK), Toward::There);
   }

   #[test]
   fn a_popout_gets_its_size_after_it_reaches_its_monitor() {
      let saved = Saved {
         monitor:   LEFT,
         normal:    Some(PLACE),
         maximized: false,
      };
      assert_eq!(saved.toward(at(RIGHT, RIGHT, false), LEFT_WORK), Toward::Move(PLACE));
      // GPUI resized it by the monitors' scales as it landed.
      let landed = Rect {
         right: -740,
         bottom: 660,
         ..PLACE
      };
      assert_eq!(
         saved.toward(at(LEFT, landed, false), LEFT_WORK),
         Toward::Set(PLACE, false)
      );
      assert_eq!(saved.toward(at(LEFT, PLACE, false), LEFT_WORK), Toward::There);
   }

   #[test]
   fn a_popout_never_seen_unmaximized_gets_a_place_on_its_monitor() {
      let saved = Saved::of(at(LEFT, maximized(LEFT_WORK, 8), true), None);
      assert_eq!(saved.normal, None);
      let Toward::Set(to, true) = saved.toward(at(LEFT, SHRUNK, false), LEFT_WORK) else {
         panic!("it is not maximized again");
      };
      assert!(to.left > LEFT_WORK.left && to.right < LEFT_WORK.right);
      assert!(to.top > LEFT_WORK.top && to.bottom < LEFT_WORK.bottom);
   }

   #[test]
   fn maximizing_keeps_the_place_on_the_same_monitor_only() {
      let placed = Saved::of(at(LEFT, PLACE, false), None);
      assert_eq!(placed.normal, Some(PLACE));
      assert_eq!(Saved::of(at(LEFT, LEFT, true), Some(placed)).normal, Some(PLACE));
      assert_eq!(Saved::of(at(RIGHT, RIGHT, true), Some(placed)).normal, None);
   }

   #[test]
   fn what_is_saved_reads_back() {
      let saved = Saved::of(at(LEFT, PLACE, false), None);
      let text = serde_json::to_vec(&saved).unwrap();
      assert_eq!(serde_json::from_slice::<Saved>(&text).unwrap(), saved);
   }
}
