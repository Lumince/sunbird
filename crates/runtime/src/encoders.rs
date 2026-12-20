//! Video encoders a plugin keeps Discord's media engine from using, like an
//! Intel iGPU's Quick Sync next to an NVIDIA card.
//!
//! Desktop Phoenix's engine reads a deny list of encoder backends when it
//! starts (`LIBDISCORD_VIDEO_DENY_ENCODERS`, comma separated, matched without
//! case). A denied backend is never picked for Go Live or the camera, so the
//! encoder can't move to that GPU and copy every frame across.

use std::{
   fmt,
   str::FromStr,
};

/// The backend names the engine knows, in its own order.
pub const BACKENDS: [&str; 14] = [
   "nvidia-dx11",
   "nvidia-cuda",
   "nvidia-vulkan",
   "amd-dx11",
   "vulkan-vaapi",
   "vulkan-video",
   "intel-dx11",
   "intel-cpu",
   "wmf-gpu",
   "wmf-dx11",
   "wmf-cpu",
   "videotoolbox",
   "mediacodec",
   "libvpx",
];

/// A set of [`BACKENDS`], one bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Encoders(u16);

impl Encoders {
   #[must_use]
   pub const fn is_empty(self) -> bool {
      self.0 == 0
   }

   #[must_use]
   pub const fn union(self, other: Self) -> Self {
      Self(self.0 | other.0)
   }

   /// The backends' names, in [`BACKENDS`] order.
   pub fn names(self) -> impl Iterator<Item = &'static str> {
      BACKENDS
         .into_iter()
         .enumerate()
         .filter_map(move |(bit, name)| (self.0 & (1 << bit) != 0).then_some(name))
   }
}

/// `intel-dx11,intel-cpu`: known backends only, at least one. `libvpx` is
/// refused, since it is VP8's only encoder and every client's last resort.
impl FromStr for Encoders {
   type Err = ();

   fn from_str(list: &str) -> Result<Self, ()> {
      let mut set = 0_u16;
      for name in list.split(',') {
         let name = name.trim();
         let bit = BACKENDS
            .iter()
            .position(|known| known.eq_ignore_ascii_case(name))
            .ok_or(())?;
         if BACKENDS[bit] == "libvpx" {
            return Err(());
         }
         set |= 1 << bit;
      }
      if set == 0 {
         return Err(());
      }
      Ok(Self(set))
   }
}

impl fmt::Display for Encoders {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      for (at, name) in self.names().enumerate() {
         if at > 0 {
            f.write_str(",")?;
         }
         f.write_str(name)?;
      }
      Ok(())
   }
}

/// `held` joined to `list`, a deny list that was already set, keeping its
/// entries and order and adding the held ones it lacks.
#[must_use]
pub fn joined(list: Option<&str>, held: Encoders) -> Option<String> {
   let mut names: Vec<String> = list
      .unwrap_or_default()
      .split(',')
      .map(str::trim)
      .filter(|name| !name.is_empty())
      .map(str::to_owned)
      .collect();
   for name in held.names() {
      if !names.iter().any(|known| known.eq_ignore_ascii_case(name)) {
         names.push(name.to_owned());
      }
   }
   (!names.is_empty()).then(|| names.join(","))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn parses_known_backends() {
      let set: Encoders = "intel-dx11, Intel-CPU".parse().unwrap();
      assert_eq!(set.to_string(), "intel-dx11,intel-cpu");
      assert!("".parse::<Encoders>().is_err());
      assert!("intel-dx11,quicksync".parse::<Encoders>().is_err());
      assert!("libvpx".parse::<Encoders>().is_err());
   }

   #[test]
   fn keeps_a_list_already_set() {
      let set: Encoders = "intel-dx11,intel-cpu".parse().unwrap();
      assert_eq!(
         joined(Some("wmf-gpu, INTEL-DX11"), set).as_deref(),
         Some("wmf-gpu,INTEL-DX11,intel-cpu")
      );
      assert_eq!(joined(None, set).as_deref(), Some("intel-dx11,intel-cpu"));
      assert_eq!(joined(None, Encoders::default()), None);
      assert_eq!(joined(Some(" "), Encoders::default()), None);
   }
}
