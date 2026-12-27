//! Where a keyboard's driver sends its keys - and the keys that found
//! their reader's queue full, kept for the next try (K?-lost-key).
//!
//! Every keyboard driver (kbd for PS/2, hid for virtio, usb) sends each
//! key twice: its code to the display (abi::display::KEY, K42), and the
//! bytes it makes to the shell - or to the display, which drops them and
//! makes its own (K116). They used to drop a key whose reader's queue
//! was full - the likeliest way a test typing under `make test64`'s load
//! twice lost an Enter, two commands running together (`rm notescat
//! notes`); nothing then said where a key went.
//!
//! Now a key that does not fit is held (`input::held`), in order, and
//! the driver tries again on its next turn - within a tick, while it
//! holds any (`waiting`). Only a reader that has stopped loses keys:
//! more than KEYS_HELD of them, and the driver says how many.

use input::held::{Held, Sent};

use crate::{println, Error, Handle};

/// Keys held for each reader: more than a lagging reader needs to catch
/// up (a channel holds 32 messages); past it the reader has stopped.
pub const KEYS_HELD: usize = 64;

/// The bytes one key makes, at most (an escape sequence: "\x1b[1;5A").
const BYTES_MAX: usize = 16;

pub struct Out {
    /// The driver's name, for what it says.
    name: &'static str,
    /// Where the bytes go: the shell, or the display.
    bytes_to: Handle,
    /// Where the key codes go: the display - if there is one.
    codes_to: Option<Handle>,
    /// The driver's number, sent with each key (`abi::display::KEY_FROM_*`,
    /// K285): the display lets go of this driver's keys alone when it
    /// starts again.
    source: u8,
    codes: Held<KEYS_HELD, { abi::display::KEY_FROM_SIZE }>,
    bytes: Held<KEYS_HELD, BYTES_MAX>,
    /// The bytes' reader is gone for good (its end closed).
    gone: bool,
}

/// A send's result, as `Held` wants it; `gone` set if the reader's end
/// is closed.
fn sent(result: Result<(), Error>, gone: &mut bool) -> Sent {
    match result {
        Ok(()) => Sent::Sent,
        Err(Error::QueueFull) => Sent::Full,
        Err(Error::PeerClosed) => {
            *gone = true;
            Sent::Failed
        }
        Err(_) => Sent::Failed,
    }
}

impl Out {
    pub const fn new(name: &'static str, source: u8, bytes_to: Handle, codes_to: Option<Handle>) -> Out {
        Out { name, bytes_to, codes_to, source, codes: Held::new(), bytes: Held::new(), gone: false }
    }

    /// A key going down or up: its code, to the display (K42).
    pub fn code(&mut self, code: u16, pressed: bool) {
        let Some(channel) = self.codes_to else { return };
        let mut ignored = false;
        self.codes.send(&abi::display::key_from_message(code, pressed, self.source), |message| sent(crate::send(channel, message, &[]), &mut ignored));
    }

    /// This driver has just started (K285): every key this driver said
    /// was down is up (`abi::display::KEYS_UP`, with its number). Called once, before the
    /// driver's first key, so that what a life before this one left
    /// held down - its ups lost with it - stops repeating. Held, as a
    /// key is, if the display's queue is full: it goes before the keys
    /// typed after it.
    pub fn keys_up(&mut self) {
        let Some(channel) = self.codes_to else { return };
        let mut ignored = false;
        self.codes.send(&abi::display::keys_up_from_message(self.source), |message| sent(crate::send(channel, message, &[]), &mut ignored));
    }

    /// The bytes a key makes, for a terminal.
    pub fn bytes(&mut self, bytes: &[u8]) {
        let channel = self.bytes_to;
        let gone = &mut self.gone;
        self.bytes.send(bytes, |message| sent(crate::send(channel, message, &[]), gone));
    }

    /// What is held, tried again - first thing on each turn of the
    /// driver's loop, so that older keys go before newer ones. Says so if
    /// keys were dropped since the last time (a reader that stopped).
    pub fn flush(&mut self) {
        if let Some(channel) = self.codes_to {
            let mut ignored = false;
            self.codes.flush(|message| sent(crate::send(channel, message, &[]), &mut ignored));
        }
        let channel = self.bytes_to;
        let gone = &mut self.gone;
        self.bytes.flush(|message| sent(crate::send(channel, message, &[]), gone));
        let dropped = self.codes.take_dropped() + self.bytes.take_dropped();
        if dropped > 0 {
            println!("[{}] {dropped} keys dropped: their reader has taken nothing for a while", self.name);
        }
    }

    /// Whether keys are held: the driver should look again at the next
    /// tick, not wait for the next key.
    pub fn waiting(&self) -> bool {
        !self.codes.is_empty() || !self.bytes.is_empty()
    }

    /// Whether the bytes' reader is gone for good - nobody to type to.
    pub fn gone(&self) -> bool {
        self.gone
    }
}
