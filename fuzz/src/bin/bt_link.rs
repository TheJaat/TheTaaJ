//! Bluetooth's link between usbbt and btd, and a radio's ACL stream
//! (bluetooth/src/link.rs, usb.rs; bt-3). The first byte chooses:
//!   0  the rest is one link message: decoded, and if it is one, it must
//!      be encoded back to exactly the same bytes, its packet well-formed;
//!   1  the rest is a radio's ACL bulk IN, piece by piece: each piece's
//!      first byte is its length (bit 7: a full ACL_PIECE; 0x7F: a
//!      failed transfer; else that many bytes, a short one) -
//!      every packet given on must be well-formed;
//!   2  the rest is a radio's event endpoint, 16-byte packets: every
//!      event put together must be well-formed.
//! Nothing may panic.
#![no_main]
use bluetooth::link::{self, Kind, Message};
use bluetooth::usb::{AclStream, Radio, ACL_PIECE};

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&chooser, rest)) = data.split_first() else { return 0 };
    match chooser % 3 {
        0 => {
            if let Some(message) = Message::decode(rest) {
                let mut out = [0u8; link::MESSAGE_MAX];
                let n = message.encode(&mut out);
                assert_eq!(&out[..n], rest, "a message decoded is encoded back the same");
                if let Some((_, kind, bytes)) = message.bytes() {
                    assert!(link::well_formed(kind, bytes));
                }
            }
        }
        1 => {
            let mut stream = AclStream::new();
            let mut data = rest;
            while let Some((&b, more)) = data.split_first() {
                let (length, lost) = match b {
                    0x7F => (0, true),
                    b if b & 0x80 != 0 => (ACL_PIECE, false),
                    b => (usize::from(b), false),
                };
                let length = length.min(more.len());
                stream.push(&more[..length], lost, |p| assert!(link::well_formed(Kind::Acl, p), "{p:?}"));
                data = &more[length..];
            }
        }
        _ => {
            let mut radio = Radio::new();
            for packet in rest.chunks(16) {
                if let Some(event) = radio.event_packet(packet) {
                    assert!(link::well_formed(Kind::Event, event), "{event:?}");
                }
            }
        }
    }
});
