use phoenix_runtime::{
   ToastPart,
   Tweak,
};
use plugin_harness::scenario;

const PARTS: [(&str, ToastPart); 4] = [
   ("header", ToastPart::Header),
   ("reply", ToastPart::Reply),
   ("markRead", ToastPart::MarkRead),
   ("reactions", ToastPart::Reactions),
];

scenario!(each_part_has_its_own_switch, |app| {
   assert_eq!(
      app.tweaks(),
      PARTS.map(|(_, part)| Tweak::HideToastPart(part))
   );
   for (key, _) in PARTS {
      app.setting(key).switch(false);
   }
   assert_eq!(app.tweaks(), []);
   for (key, part) in PARTS {
      app.setting(key).switch(true);
      assert_eq!(app.tweaks(), [Tweak::HideToastPart(part)]);
      app.setting(key).switch(false);
   }
});
