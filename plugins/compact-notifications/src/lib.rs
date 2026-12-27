//! Windows notifications as small as regular Discord's: a picture, a name and
//! the message. The host reads the switches itself.

#[derive(sunbird_sdk::Settings)]
#[expect(dead_code, reason = "the host reads these switches itself")]
struct Options {
   #[setting(
      key = "header",
      title = "Hide the extra name",
      description = "Leave out the line above the picture when it only repeats the name below it",
      default = true,
      tweak = HideNotificationHeader
   )]
   header:    bool,
   #[setting(
      key = "reply",
      title = "Hide the reply box",
      description = "Leave out the Send Message box and its Send button",
      default = true,
      tweak = HideNotificationReply
   )]
   reply:     bool,
   #[setting(
      key = "markRead",
      title = "Hide Mark As Read",
      default = true,
      tweak = HideNotificationMarkRead
   )]
   mark_read: bool,
   #[setting(
      key = "reactions",
      title = "Hide emoji reactions",
      description = "Leave out the buttons that react to the message",
      default = true,
      tweak = HideNotificationReactions
   )]
   reactions: bool,
}

struct CompactNotifications;

#[sunbird_sdk::plugin(
   platform: "windows-x86_64",
   settings: Options,
   grants: [],
   description: "Makes Windows notifications as small as regular Discord's, without the extra \
                 name, reply box, Mark As Read and emoji buttons. Each part has its own switch \
                 (Windows)",
   version: "1.0.0",
   min_sunbird: "2026.12.27.2209",
   author: "Lumince",
   enabled: false,
)]
impl Plugin for CompactNotifications {}
