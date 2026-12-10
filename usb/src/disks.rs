//! The names sticks are served under (K78's rest): every stick but the
//! system's disk is a disk of its own, registered as `usb.disk`, then
//! `usb.disk.2`, `usb.disk.3`, ... - each with a channel that may write
//! and one that only reads, as `disk` and `disk.look` are.
//!
//! A name is held by a stick (its USB slot) while it is in. Pulled out,
//! the stick gives its name back: what was asked of it and not yet
//! answered is answered "nothing in the drive", its channels are closed
//! (a client's later requests fail at once, never wait) and the name is
//! withdrawn. Put back - in any port - it is given the lowest name free,
//! as a new stick is. Kept here, apart from the driver, so the rules are
//! tested on the host.

/// Names at once: one stick in each of usbstorage's places but the
/// system disk's.
pub const NAMES: usize = 7;

/// The name with number `n` (0: `usb.disk`, 1: `usb.disk.2`, ...).
pub const fn name(n: usize) -> &'static str {
    match n {
        0 => "usb.disk",
        1 => "usb.disk.2",
        2 => "usb.disk.3",
        3 => "usb.disk.4",
        4 => "usb.disk.5",
        5 => "usb.disk.6",
        _ => "usb.disk.7",
    }
}

/// The read-only channel's name beside it: `usb.disk.look`, ...
pub const fn look_name(n: usize) -> &'static str {
    match n {
        0 => "usb.disk.look",
        1 => "usb.disk.2.look",
        2 => "usb.disk.3.look",
        3 => "usb.disk.4.look",
        4 => "usb.disk.5.look",
        5 => "usb.disk.6.look",
        _ => "usb.disk.7.look",
    }
}

/// Which stick (by USB slot) holds which name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    held: [Option<u8>; NAMES],
}

impl Names {
    pub const fn new() -> Names {
        Names { held: [None; NAMES] }
    }

    /// A name for the stick in `slot`: the lowest free one, or the one it
    /// already has. None when all are held.
    pub fn give(&mut self, slot: u8) -> Option<usize> {
        if let Some(n) = self.of(slot) {
            return Some(n);
        }
        let n = self.held.iter().position(Option::is_none)?;
        self.held[n] = Some(slot);
        Some(n)
    }

    /// The stick in `slot` is gone: its name, now free, if it had one.
    pub fn take_back(&mut self, slot: u8) -> Option<usize> {
        let n = self.of(slot)?;
        self.held[n] = None;
        Some(n)
    }

    /// The name the stick in `slot` holds.
    pub fn of(&self, slot: u8) -> Option<usize> {
        self.held.iter().position(|&s| s == Some(slot))
    }

    /// Every name given up at once (usb started again: every slot it had
    /// handed out is gone).
    pub fn clear(&mut self) -> impl Iterator<Item = usize> + '_ {
        self.held.iter_mut().enumerate().filter_map(|(n, held)| held.take().map(|_| n))
    }
}

/// What a request to a named stick is answered, by where the stick is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// In, and answering.
    In,
    /// Pulled out: every request still to be answered gets "nothing in
    /// the drive", then the channels are closed.
    Gone,
}
