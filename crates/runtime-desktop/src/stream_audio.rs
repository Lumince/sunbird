//! The `stream-discord-audio` tweak: Go Live of a whole screen keeps the sound
//! of videos Discord plays itself, and still leaves out calls.
//!
//! Windows Phoenix captures a screen's sound with process loopback
//! (`ActivateAudioInterfaceAsync` on `VAD\Process_Loopback`), excluding one
//! process tree. `discord_media_core.dll` takes that process from a global the
//! media process sets to the app's pid when Discord starts it, so the whole of
//! Discord is left out: the media engine, where calls, streams you watch and
//! soundboard sounds play, and `Discord.exe` itself, where attachment videos
//! (Media Foundation) and Discord's notification sounds (rodio) play. When the
//! global is 0 the engine leaves out its own process instead.
//!
//! While held, a worker sets that global in each `discord_media.exe` this
//! process started to the media process's own pid, so only the engine's tree
//! stays out. Calls play nowhere else, so they never reach the stream. Each
//! write checks the code that reads the global against the DLL on disk and
//! that the global still holds this process's pid, and the worker puts this
//! process's pid back when the hold goes. Nothing is written when the engine
//! runs inside `Discord.exe`, which has no media process, or when the code
//! isn't found. A capture already running keeps its sources, so the change
//! reaches the next stream.

#![cfg_attr(not(windows), allow(dead_code))]
// Offsets and sizes here come from a DLL far smaller than 4 GiB.
#![allow(clippy::cast_possible_truncation)]

/// Where the soundshare code reads the process to leave out, as RVAs in
/// `discord_media_core.dll`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
   /// `mov ecx, [rip + global]` before the exclude-mode activation call.
   pub load:   u32,
   /// The pid global, in a writable section.
   pub global: u32,
}

/// How many bytes at [`Site::load`] the worker compares with the file:
/// `mov ecx, [rip+d32]; test ecx, ecx; jne; call rel32`, all position
/// independent.
const LOAD_LEN: usize = 15;

struct Section {
   name:     [u8; 8],
   rva:      u32,
   size:     u32,
   raw:      u32,
   raw_size: u32,
   writable: bool,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
   Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
   Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
   Some(i32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn sections(dll: &[u8]) -> Option<Vec<Section>> {
   const WRITE: u32 = 0x8000_0000;
   let nt = usize::try_from(u32_at(dll, 0x3c)?).ok()?;
   if dll.get(nt..nt + 4)? != b"PE\0\0" {
      return None;
   }
   let count = usize::from(u16_at(dll, nt + 6)?);
   let optional = usize::from(u16_at(dll, nt + 20)?);
   (0..count)
      .map(|index| {
         let at = nt + 24 + optional + 40 * index;
         Some(Section {
            name:     dll.get(at..at + 8)?.try_into().ok()?,
            size:     u32_at(dll, at + 8)?,
            rva:      u32_at(dll, at + 12)?,
            raw_size: u32_at(dll, at + 16)?,
            raw:      u32_at(dll, at + 20)?,
            writable: u32_at(dll, at + 36)? & WRITE != 0,
         })
      })
      .collect()
}

/// The soundshare read in `discord_media_core.dll`'s bytes, when exactly one
/// fits: the load of the pid global, tested for 0, whose branch soon calls
/// the activation function with `dl = 1` (exclude), where that function takes
/// the address of `VAD\Process_Loopback`.
#[must_use]
pub fn locate(dll: &[u8]) -> Option<Site> {
   let sections = sections(dll)?;
   let file_rva = |at: usize| {
      let at = u32::try_from(at).ok()?;
      sections
         .iter()
         .find(|section| (section.raw..section.raw + section.raw_size).contains(&at))
         .map(|section| section.rva + at - section.raw)
   };
   let needle: Vec<u8> = "VAD\\Process_Loopback\0"
      .encode_utf16()
      .flat_map(u16::to_le_bytes)
      .collect();
   let device = file_rva(dll.windows(needle.len()).position(|run| run == needle)?)?;

   let text = sections.iter().find(|section| &section.name == b".text\0\0\0")?;
   let start = text.raw as usize;
   let code = dll.get(start..start + text.raw_size.min(text.size) as usize)?;
   let rva = |at: usize| text.rva + at as u32;
   let target = |at: usize, len: usize| -> Option<u32> {
      let disp = i32_at(code, at + len - 4)?;
      rva(at + len).checked_add_signed(disp)
   };

   let takes_device = |function: u32| {
      let Some(begin) = function.checked_sub(text.rva).map(|at| at as usize) else {
         return false;
      };
      (begin..begin + 0x400).any(|at| {
         matches!(code.get(at), Some(0x48 | 0x4c))
            && code.get(at + 1) == Some(&0x8d)
            && code.get(at + 2).is_some_and(|modrm| modrm & 0xc7 == 0x05)
            && target(at, 7) == Some(device)
      })
   };

   let mut found = None;
   for at in 0..code.len().saturating_sub(LOAD_LEN) {
      if code[at..at + 2] != [0x8b, 0x0d]
         || code[at + 6..at + 8] != [0x85, 0xc9]
         || code[at + 8] != 0x75
         || code[at + 10] != 0xe8
      {
         continue;
      }
      let exclude = (at + 15..at + 40).find(|&mov| code.get(mov..mov + 2) == Some(&[0xb2, 0x01]));
      let Some(exclude) = exclude else { continue };
      let Some(call) = (exclude + 2..exclude + 14).find(|&c| code.get(c) == Some(&0xe8)) else {
         continue;
      };
      if !target(call, 5).is_some_and(takes_device) {
         continue;
      }
      let global = target(at, 6)?;
      let in_data = sections.iter().any(|section| {
         section.writable && (section.rva..section.rva + section.size).contains(&global)
      });
      if !in_data || found.is_some() {
         return None;
      }
      found = Some(Site { load: rva(at), global });
   }
   found
}

#[cfg(windows)]
pub use windows::enable;

#[cfg(windows)]
mod windows {
   use std::{
      ffi::c_void,
      path::PathBuf,
      ptr::null_mut,
      sync::{
         Mutex,
         OnceLock,
         PoisonError,
         atomic::{
            AtomicBool,
            Ordering,
         },
      },
      time::Duration,
   };

   use super::{
      LOAD_LEN,
      Site,
   };

   const MEDIA_EXE: &str = "discord_media.exe";
   const MEDIA_DLL: &str = "discord_media_core.dll";
   const EVERY: Duration = Duration::from_secs(2);

   /// A kernel handle, as `isize` like the crate's other `CloseHandle`.
   type Handle = isize;
   const INVALID: Handle = -1;
   const SNAP_PROCESS: u32 = 0x2;
   const SNAP_MODULE: u32 = 0x8;
   const VM_OPERATION: u32 = 0x8;
   const VM_READ: u32 = 0x10;
   const VM_WRITE: u32 = 0x20;
   const QUERY_LIMITED: u32 = 0x1000;

   #[repr(C)]
   struct ProcessEntry {
      size:         u32,
      usage:        u32,
      pid:          u32,
      heap:         usize,
      module:       u32,
      threads:      u32,
      parent:       u32,
      priority:     i32,
      flags:        u32,
      exe:          [u16; 260],
   }

   #[repr(C)]
   struct ModuleEntry {
      size:         u32,
      module:       u32,
      pid:          u32,
      global_usage: u32,
      usage:        u32,
      base:         *mut u8,
      base_size:    u32,
      handle:       *mut c_void,
      name:         [u16; 256],
      path:         [u16; 260],
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetCurrentProcessId() -> u32;
      fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
      fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
      fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry) -> i32;
      fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry) -> i32;
      fn Module32FirstW(snapshot: Handle, entry: *mut ModuleEntry) -> i32;
      fn Module32NextW(snapshot: Handle, entry: *mut ModuleEntry) -> i32;
      fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
      fn ReadProcessMemory(
         process: Handle,
         at: *const c_void,
         into: *mut c_void,
         len: usize,
         read: *mut usize,
      ) -> i32;
      fn WriteProcessMemory(
         process: Handle,
         at: *mut c_void,
         from: *const c_void,
         len: usize,
         written: *mut usize,
      ) -> i32;
      fn CloseHandle(handle: Handle) -> i32;
   }

   static ON: AtomicBool = AtomicBool::new(false);
   static STARTED: AtomicBool = AtomicBool::new(false);
   /// The site in the DLL beside Discord and the bytes expected at its load,
   /// or `None` when this build doesn't have it.
   static SITE: OnceLock<Option<(Site, [u8; LOAD_LEN])>> = OnceLock::new();
   /// Media processes whose global holds their own pid because of the worker.
   static SET: Mutex<Vec<u32>> = Mutex::new(Vec::new());

   /// Takes or lets go of the tweak; the worker applies it within
   /// [`EVERY`].
   pub fn enable(on: bool) {
      ON.store(on, Ordering::Release);
      if on && !STARTED.swap(true, Ordering::AcqRel) {
         let spawned = std::thread::Builder::new()
            .name("sunbird-stream-audio".into())
            .spawn(|| {
               loop {
                  tick();
                  std::thread::sleep(EVERY);
               }
            });
         if let Err(err) = spawned {
            STARTED.store(false, Ordering::Release);
            log::warn!("stream sound: no worker thread: {err}");
         }
      }
   }

   fn tick() {
      let on = ON.load(Ordering::Acquire);
      let mut set = SET.lock().unwrap_or_else(PoisonError::into_inner);
      if !on && set.is_empty() {
         return;
      }
      let Some((site, expected)) = site() else { return };
      // SAFETY: takes no arguments.
      let app = unsafe { GetCurrentProcessId() };
      let children = media_processes(app);
      set.retain(|pid| children.contains(pid));
      if on {
         // Every tick, in case the engine sets the app's pid again.
         for &media in &children {
            match swap(media, site, &expected, app, media) {
               Ok(true) if !set.contains(&media) => {
                  log::info!("stream sound: screen streams leave out only discord_media ({media})");
                  set.push(media);
               },
               Ok(_) => {},
               Err(err) => log::warn!("stream sound: discord_media ({media}): {err}"),
            }
         }
         return;
      }
      set.retain(|&media| match swap(media, site, &expected, media, app) {
         Ok(put_back) => {
            if put_back {
               log::info!("stream sound: screen streams leave out all of Discord again");
            }
            false
         },
         Err(err) => {
            log::warn!("stream sound: discord_media ({media}): {err}");
            true
         },
      });
   }

   fn site() -> Option<(Site, [u8; LOAD_LEN])> {
      *SITE.get_or_init(|| {
         let path = beside_exe(MEDIA_DLL)?;
         let dll = std::fs::read(&path)
            .map_err(|err| log::warn!("stream sound: {}: {err}", path.display()))
            .ok()?;
         let Some(site) = super::locate(&dll) else {
            log::warn!("stream sound: this {MEDIA_DLL} has no soundshare pid to set");
            return None;
         };
         let bytes = file_bytes(&dll, site.load)?;
         log::info!("stream sound: soundshare pid at {:#x}, read at {:#x}", site.global, site.load);
         Some((site, bytes))
      })
   }

   fn file_bytes(dll: &[u8], rva: u32) -> Option<[u8; LOAD_LEN]> {
      let section = super::sections(dll)?
         .into_iter()
         .find(|section| (section.rva..section.rva + section.raw_size).contains(&rva))?;
      let at = (section.raw + rva - section.rva) as usize;
      dll.get(at..at + LOAD_LEN)?.try_into().ok()
   }

   fn beside_exe(name: &str) -> Option<PathBuf> {
      let mut buffer = [0_u16; 1024];
      // SAFETY: the buffer is as long as the size passed.
      let len = unsafe { GetModuleFileNameW(null_mut(), buffer.as_mut_ptr(), buffer.len() as u32) };
      if len == 0 || len as usize >= buffer.len() {
         return None;
      }
      let exe = PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize]));
      Some(exe.parent()?.join(name))
   }

   fn wide_name(name: &[u16]) -> String {
      let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
      String::from_utf16_lossy(&name[..end])
   }

   /// The `discord_media.exe` processes `app` started.
   fn media_processes(app: u32) -> Vec<u32> {
      // SAFETY: plain call; the handle is closed below.
      let snapshot = unsafe { CreateToolhelp32Snapshot(SNAP_PROCESS, 0) };
      if snapshot == INVALID {
         return Vec::new();
      }
      let mut found = Vec::new();
      // SAFETY: zeroed is a valid entry; `size` is set as the API asks.
      let mut entry: ProcessEntry = unsafe { std::mem::zeroed() };
      entry.size = size_of::<ProcessEntry>() as u32;
      // SAFETY: the snapshot is open and the entry sized.
      let mut more = unsafe { Process32FirstW(snapshot, &raw mut entry) } != 0;
      while more {
         if entry.parent == app && wide_name(&entry.exe).eq_ignore_ascii_case(MEDIA_EXE) {
            found.push(entry.pid);
         }
         // SAFETY: as above.
         more = unsafe { Process32NextW(snapshot, &raw mut entry) } != 0;
      }
      // SAFETY: opened above.
      unsafe { CloseHandle(snapshot) };
      found
   }

   fn module_base(pid: u32) -> Option<usize> {
      // SAFETY: plain call; the handle is closed below.
      let snapshot = unsafe { CreateToolhelp32Snapshot(SNAP_MODULE, pid) };
      if snapshot == INVALID {
         return None;
      }
      let mut base = None;
      // SAFETY: zeroed is a valid entry; `size` is set as the API asks.
      let mut entry: ModuleEntry = unsafe { std::mem::zeroed() };
      entry.size = size_of::<ModuleEntry>() as u32;
      // SAFETY: the snapshot is open and the entry sized.
      let mut more = unsafe { Module32FirstW(snapshot, &raw mut entry) } != 0;
      while more {
         if wide_name(&entry.name).eq_ignore_ascii_case(MEDIA_DLL) {
            base = Some(entry.base as usize);
            break;
         }
         // SAFETY: as above.
         more = unsafe { Module32NextW(snapshot, &raw mut entry) } != 0;
      }
      // SAFETY: opened above.
      unsafe { CloseHandle(snapshot) };
      base
   }

   /// In `media`, writes `to` over the pid global when it holds `from`, after
   /// checking the code that reads it. `Ok(false)` when it holds anything
   /// else.
   fn swap(
      media: u32,
      site: Site,
      expected: &[u8; LOAD_LEN],
      from: u32,
      to: u32,
   ) -> Result<bool, String> {
      let base = module_base(media).ok_or_else(|| format!("no {MEDIA_DLL} loaded"))?;
      // SAFETY: plain call; the handle is closed below.
      let process =
         unsafe { OpenProcess(VM_OPERATION | VM_READ | VM_WRITE | QUERY_LIMITED, 0, media) };
      if process == 0 {
         return Err(format!("can't open it: {}", std::io::Error::last_os_error()));
      }
      let result = (|| {
         let mut code = [0_u8; LOAD_LEN];
         read(process, base + site.load as usize, &mut code)?;
         if &code != expected {
            return Err(format!("its {MEDIA_DLL} isn't the one beside Discord"));
         }
         let global = base + site.global as usize;
         let mut now = [0_u8; 4];
         read(process, global, &mut now)?;
         if u32::from_le_bytes(now) != from {
            return Ok(false);
         }
         let mut written = 0;
         // SAFETY: a 4-byte write to the global's address in the media
         // process, which the code check above found as this build's.
         let ok = unsafe {
            WriteProcessMemory(
               process,
               global as *mut c_void,
               to.to_le_bytes().as_ptr().cast(),
               4,
               &raw mut written,
            )
         };
         if ok == 0 || written != 4 {
            return Err(format!("can't write it: {}", std::io::Error::last_os_error()));
         }
         Ok(true)
      })();
      // SAFETY: opened above.
      unsafe { CloseHandle(process) };
      result
   }

   fn read(process: Handle, at: usize, into: &mut [u8]) -> Result<(), String> {
      let mut read = 0;
      // SAFETY: reads `into.len()` bytes into `into`.
      let ok = unsafe {
         ReadProcessMemory(
            process,
            at as *const c_void,
            into.as_mut_ptr().cast(),
            into.len(),
            &raw mut read,
         )
      };
      if ok == 0 || read != into.len() {
         return Err(format!("can't read it: {}", std::io::Error::last_os_error()));
      }
      Ok(())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   /// `PHOENIX_MEDIA_CORE=<path to discord_media_core.dll> cargo test -p
   /// phoenix-runtime-desktop stream_audio -- --ignored`
   #[test]
   #[ignore = "needs a discord_media_core.dll"]
   fn finds_the_soundshare_pid() {
      let path = std::env::var("PHOENIX_MEDIA_CORE").expect("PHOENIX_MEDIA_CORE");
      let dll = std::fs::read(path).expect("the DLL");
      let site = locate(&dll).expect("one soundshare read");
      println!("load {:#x} global {:#x}", site.load, site.global);
   }

   #[test]
   fn refuses_what_isnt_a_pe() {
      assert_eq!(locate(b"MZ not a PE file at all"), None);
      assert_eq!(locate(&[]), None);
   }
}
