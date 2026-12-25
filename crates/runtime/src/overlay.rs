//! Notifications for XSOverlay, which shows a PC's windows in VR.
//!
//! It listens on this computer alone: for `SendNotification` commands on a
//! WebSocket, and for bare notifications in UDP packets, which other overlays
//! take too. One notification is one connection, so all that is needed of
//! WebSocket is its handshake and a text frame.

use std::{
   io::{
      self,
      Read as _,
      Write as _,
   },
   net::{
      Ipv4Addr,
      SocketAddr,
      TcpStream,
      UdpSocket,
   },
   time::Duration,
};

use base64::{
   Engine as _,
   engine::general_purpose::STANDARD,
};
use serde_json::json;

const WEB_SOCKET: u16 = 42070;
const UDP: u16 = 42069;
const PATIENCE: Duration = Duration::from_secs(2);
const SOURCE: &str = "Sunbird";
/// What the frames below are masked with, which the protocol asks of a client
/// to keep a proxy between the two from misreading them. Nothing is between
/// these two.
const MASK: [u8; 4] = *b"bird";

pub struct Notice {
   pub title:   String,
   pub content: String,
   pub picture: Option<Vec<u8>>,
   pub seconds: f32,
   pub height:  f32,
   pub opacity: f32,
   pub volume:  f32,
   pub sound:   String,
}

impl Notice {
   /// The notification, whose type is under `kind`.
   fn json(&self, kind: &str) -> serde_json::Value {
      json!({
         kind: 1,
         "timeout": self.seconds,
         "height": self.height,
         "opacity": self.opacity,
         "volume": self.volume,
         "audioPath": self.sound,
         "title": self.title,
         "content": self.content,
         "useBase64Icon": self.picture.is_some(),
         "icon": self.picture.as_ref().map_or_else(|| "default".to_owned(), |icon| STANDARD.encode(icon)),
         "sourceApp": SOURCE,
      })
   }
}

/// Shows `notice`, over UDP when `udp`, which goes out whether or not anything
/// listens.
pub fn send(notice: &Notice, udp: bool) -> io::Result<()> {
   if udp {
      let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
      let packet = notice.json("messageType").to_string();
      socket.send_to(packet.as_bytes(), (Ipv4Addr::LOCALHOST, UDP))?;
      return Ok(());
   }
   command(WEB_SOCKET, notice)
}

fn command(port: u16, notice: &Notice) -> io::Result<()> {
   let mut stream = TcpStream::connect_timeout(
      &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
      PATIENCE,
   )?;
   stream.set_read_timeout(Some(PATIENCE))?;
   stream.set_write_timeout(Some(PATIENCE))?;
   write!(
      stream,
      "GET /?client={SOURCE} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: \
       websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: \
       13\r\n\r\n",
      STANDARD.encode(b"sunbird overlay!")
   )?;
   shook(&mut stream)?;

   let message = json!({
      "sender": SOURCE,
      "target": "xsoverlay",
      "command": "SendNotification",
      "jsonData": notice.json("type").to_string(),
      "rawData": null,
   });
   stream.write_all(&frame(0x1, message.to_string().as_bytes()))?;
   // The answer to a close comes after everything before it was read.
   stream.write_all(&frame(0x8, &1000_u16.to_be_bytes()))?;
   let _ = stream.take(1 << 20).read_to_end(&mut Vec::new());
   Ok(())
}

/// Reads the handshake's answer.
fn shook(stream: &mut TcpStream) -> io::Result<()> {
   const LONGEST: usize = 8192;
   let mut answer = Vec::new();
   let mut byte = [0];
   while !answer.ends_with(b"\r\n\r\n") {
      if answer.len() == LONGEST || stream.read(&mut byte)? == 0 {
         return Err(io::Error::other("no WebSocket answers there"));
      }
      answer.push(byte[0]);
   }
   if answer.starts_with(b"HTTP/1.1 101") {
      Ok(())
   } else {
      Err(io::Error::other("the WebSocket was refused"))
   }
}

/// `payload` as the one frame of a message of kind `op`.
fn frame(op: u8, payload: &[u8]) -> Vec<u8> {
   let mut frame = vec![0x80 | op];
   match (u8::try_from(payload.len()), u16::try_from(payload.len())) {
      (Ok(len @ 0..=125), _) => frame.push(0x80 | len),
      (_, Ok(len)) => {
         frame.push(0x80 | 126);
         frame.extend(len.to_be_bytes());
      },
      _ => {
         frame.push(0x80 | 127);
         frame.extend((payload.len() as u64).to_be_bytes());
      },
   }
   frame.extend(MASK);
   frame.extend(payload.iter().zip(MASK.iter().cycle()).map(|(byte, mask)| byte ^ mask));
   frame
}

#[cfg(test)]
mod tests {
   use std::{
      io::{
         Read as _,
         Write as _,
      },
      net::TcpListener,
      thread,
   };

   use super::{
      MASK,
      Notice,
      command,
      frame,
   };

   fn notice(content: &str) -> Notice {
      Notice {
         title:   "Someone".to_owned(),
         content: content.to_owned(),
         picture: Some(b"png".to_vec()),
         seconds: 3.0,
         height:  100.0,
         opacity: 1.0,
         volume:  0.5,
         sound:   "default".to_owned(),
      }
   }

   #[test]
   fn sends_a_notification_over_a_web_socket() {
      let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
      let port = listener.local_addr().expect("it is bound").port();
      let overlay = thread::spawn(move || {
         let (mut stream, _) = listener.accept().expect("a client");
         let mut asked = Vec::new();
         let mut byte = [0];
         while !asked.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).expect("a request");
            asked.push(byte[0]);
         }
         stream
            .write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n")
            .expect("it listens");
         let mut head = [0; 8];
         stream.read_exact(&mut head).expect("a frame");
         assert_eq!(head[..2], [0x81, 0xFE]);
         let mut body = vec![0; u16::from_be_bytes([head[2], head[3]]).into()];
         stream.read_exact(&mut body).expect("its payload");
         for (byte, mask) in body.iter_mut().zip(MASK.iter().cycle()) {
            *byte ^= mask;
         }
         (String::from_utf8(asked).expect("text"), body)
      });

      command(port, &notice("hi")).expect("the overlay takes it");

      let (asked, body) = overlay.join().expect("it read the frame");
      assert!(asked.starts_with("GET /?client=Sunbird HTTP/1.1\r\n"));
      let sent = serde_json::from_slice::<serde_json::Value>(&body).expect("JSON");
      assert_eq!(sent["command"], "SendNotification");
      let shown = serde_json::from_str::<serde_json::Value>(
         sent["jsonData"].as_str().expect("JSON within"),
      )
      .expect("JSON");
      assert_eq!(shown["title"], "Someone");
      assert_eq!(shown["content"], "hi");
      assert_eq!(shown["icon"], "cG5n");
   }

   #[test]
   fn tells_when_nothing_listens() {
      let port = TcpListener::bind("127.0.0.1:0")
         .and_then(|listener| listener.local_addr())
         .expect("a free port")
         .port();
      assert!(command(port, &notice("hi")).is_err());
   }

   #[test]
   fn frames_say_their_length() {
      assert_eq!(frame(8, &[]), [0x88, 0x80, MASK[0], MASK[1], MASK[2], MASK[3]]);
      assert_eq!(frame(1, &[0; 200])[1..4], [0xFE, 0, 200]);
      assert_eq!(frame(1, &[0; 70_000])[1..10], [0xFF, 0, 0, 0, 0, 0, 1, 0x11, 0x70]);
   }
}
