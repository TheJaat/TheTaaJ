//! HCI over USB (Core, volume 4, part B): the transport's side, what
//! `usbbt` does with what `usb` hands it of a radio (bt-3).
//!
//! - **Events** come from the interrupt endpoint in packets of its size
//!   (16 or 64 bytes); `Assembler` puts each event together by its length
//!   byte.
//! - **ACL data** comes from the bulk IN endpoint, which `usb` asks for
//!   `ACL_PIECE` bytes at a time. A USB transfer ends with a short packet
//!   (or a zero-length one); an ACL packet that is a whole number of USB
//!   packets long may run on into the next transfer, so the packets are
//!   cut from the stream by their own headers (`AclStream`), as Linux's
//!   btusb does. Unlike btusb, the stream is checked: a header that claims
//!   more than `link::ACL_DATA_MAX` bytes, or a packet still unfinished
//!   when a transfer ended short, is the radio's error - what is held is
//!   dropped and counted, and the next transfer starts afresh, so one bad
//!   packet cannot leave the stream misaligned for the ones after it. A
//!   failed transfer drops the packet it was in.
//!
//! Commands and ACL packets to the radio need nothing here: `usb` sends
//! a command as the class request to the radio's interface and an ACL
//! packet out of its bulk OUT, each as the host made it (checked whole by
//! `link`).
//!
//! Tested on the host (`tests`): every event cut into the endpoint's
//! packets, ACL packets cut and joined across transfers, every refusal.

use crate::link::{ACL_DATA_MAX, ACL_MAX};
use crate::{Assembler, EVENT_MAX};

/// What `usb` asks a radio's ACL bulk IN for at a time (a whole number of
/// every bulk packet size: 64 at full speed, 512 at high): `usb::class`'s
/// `ACL_PIECE`, which `usbbt` checks is the same.
pub const ACL_PIECE: usize = 1024;

/// The most one event packet is: the endpoint's size (16 or 64 bytes, as
/// radios' are), as `usb` reports it.
pub const PACKET_MAX: usize = 64;

/// Why bytes from a radio were dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dropped {
    /// A transfer failed: the packet it was in is lost.
    Lost,
    /// A header claimed more than `ACL_DATA_MAX` bytes.
    TooLong,
    /// A transfer ended short in the middle of a packet.
    Unfinished,
}

/// ACL packets cut from the bulk IN's stream by their headers.
pub struct AclStream {
    held: [u8; ACL_MAX],
    have: usize,
    /// Within the current transfer, the rest is dropped: a header lied.
    skipping: bool,
    /// What was dropped, and why: counted for the log.
    pub lost: u32,
    pub too_long: u32,
    pub unfinished: u32,
}

impl Default for AclStream {
    fn default() -> Self {
        Self::new()
    }
}

impl AclStream {
    pub const fn new() -> AclStream {
        AclStream { held: [0; ACL_MAX], have: 0, skipping: false, lost: 0, too_long: 0, unfinished: 0 }
    }

    fn drop(&mut self, why: Dropped) {
        match why {
            Dropped::Lost => self.lost += 1,
            Dropped::TooLong => self.too_long += 1,
            Dropped::Unfinished => self.unfinished += 1,
        }
        self.have = 0;
    }

    /// The length of the packet whose header is held, if it is held.
    fn wanted(&self) -> Option<usize> {
        (self.have >= 4).then(|| 4 + usize::from(u16::from_le_bytes([self.held[2], self.held[3]])))
    }

    /// Takes one piece `usb` handed over: `data` (at most `ACL_PIECE`
    /// bytes; fewer means the transfer ended short), or, `lost`, a
    /// failed transfer. Each whole packet goes to `each`, well-formed
    /// (`link::well_formed`) - its length is its header's. Returns what
    /// was dropped, if anything was.
    pub fn push(&mut self, data: &[u8], lost: bool, mut each: impl FnMut(&[u8])) -> Option<Dropped> {
        let mut dropped = None;
        if lost {
            if self.have > 0 || self.skipping {
                self.drop(Dropped::Lost);
                dropped = Some(Dropped::Lost);
            }
            self.skipping = false;
            return dropped;
        }
        let data = &data[..data.len().min(ACL_PIECE)];
        let ended = data.len() < ACL_PIECE;
        let mut at = 0;
        while at < data.len() && !self.skipping {
            // The header first, then as much of the packet as is here.
            let want = self.wanted().unwrap_or(4);
            let take = (want - self.have).min(data.len() - at);
            self.held[self.have..self.have + take].copy_from_slice(&data[at..at + take]);
            self.have += take;
            at += take;
            match self.wanted() {
                Some(whole) if whole - 4 > ACL_DATA_MAX => {
                    self.drop(Dropped::TooLong);
                    dropped = Some(Dropped::TooLong);
                    self.skipping = true;
                }
                Some(whole) if self.have == whole => {
                    each(&self.held[..whole]);
                    self.have = 0;
                }
                _ => {}
            }
        }
        if ended {
            // The transfer is over: whatever packet is unfinished is the
            // radio's error, and the next transfer starts a new packet.
            if self.have > 0 {
                self.drop(Dropped::Unfinished);
                dropped = Some(Dropped::Unfinished);
            }
            self.skipping = false;
        }
        dropped
    }
}

/// One radio as the transport has it: its events put together from the
/// interrupt endpoint's packets, its ACL packets from the bulk IN's
/// stream.
pub struct Radio {
    pub events: Assembler,
    pub acl: AclStream,
}

impl Default for Radio {
    fn default() -> Self {
        Self::new()
    }
}

impl Radio {
    pub const fn new() -> Radio {
        Radio { events: Assembler::new(), acl: AclStream::new() }
    }

    /// Takes one event packet; the whole event, once it is there.
    pub fn event_packet(&mut self, packet: &[u8]) -> Option<&[u8]> {
        let n = self.events.push(&packet[..packet.len().min(PACKET_MAX)])?;
        self.events.bytes().filter(|b| b.len() == n && n <= EVENT_MAX)
    }
}
