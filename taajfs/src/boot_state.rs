//! An installed disk's two kernels, A and B (K132), as `kernels` reads
//! and changes them, and an update's kernel tried among them (J102,
//! j102-kernel-1). Text and decisions only, no I/O: the program reads
//! and writes the EFI system partition (user/src/bin/kernels.rs).
//!
//! ```text
//!   \kernel\boot.state   "good=a try=b left=1", 32 bytes (the loaders'
//!                        abstate.h: what each field means)
//!   \kernel\tried        "b\n": the slot `kernels try` or `kernels back`
//!                        put up to be tried, until a start of it came up
//! ```
//!
//! Why `tried`: a loader that gives up on a kernel - none of its tries
//! left, or not signed under Secure Boot - writes `try=-` before it boots
//! the good one (uefi/main.c, stage2/fat.c). boot.state then reads as if
//! nothing had been tried, and the start that fell back could not tell.
//! `tried` is TheTaaJ's own file, which no loader writes: at that start
//! it still names the slot, so `kernels good` knows a try failed, and the
//! keyring's TPM copy sealed for the failed kernel's start (j102-reseal-1)
//! is let go - a kernel that did not come up no longer unlocks the ring.

/// boot.state's path on the EFI system partition, and its size.
pub const STATE: &str = "kernel/boot.state";
pub const STATE_SIZE: usize = 32;
/// The slot put up to be tried, kept until a start of it came up.
pub const TRIED: &str = "kernel/tried";

/// The file of kernel `slot` ('a' or 'b').
pub fn slot_path(slot: u8) -> &'static str {
    if slot == b'b' { "kernel/kernel-b.elf" } else { "kernel/kernel.elf" }
}

/// boot.state, as abstate.h reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub good: u8,
    pub trying: u8,
    pub left: u8,
}

/// What a start found, at `kernels good SLOT` (init, once it is up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The kernel being tried came up: this state written makes it the
    /// good one. `tried` goes.
    CameUp(State),
    /// The good kernel, and an update's kernel was put up to be tried
    /// (`tried` names it) but the loader gave up on it: it never came up.
    /// Holds the slot tried; boot.state needs no change (the loader wrote
    /// `try=-`), `tried` goes.
    FellBack(u8),
    /// The good kernel, nothing tried since. `stale` if `tried` names
    /// this slot (a start that came up was cut off before removing it):
    /// it goes, with nothing said.
    Good { stale: bool },
    /// Neither good nor tried: booted by its file's name from the menu.
    Neither,
}

/// Why `back` will not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackRefused {
    /// The other kernel is already being tried at the next start.
    AlreadyTrying,
}

impl State {
    pub fn parse(text: &[u8]) -> Option<State> {
        let field = |key: &[u8]| {
            (0..text.len().saturating_sub(key.len()))
                .find(|&at| text[at..].starts_with(key) && (at == 0 || text[at - 1] == b' '))
                .map(|at| text[at + key.len()])
        };
        let (good, trying, left) = (field(b"good=")?, field(b"try=")?, field(b"left=")?);
        (matches!(good, b'a' | b'b') && matches!(trying, b'a' | b'b' | b'-') && left.is_ascii_digit())
            .then_some(State { good, trying, left: left - b'0' })
    }

    /// The 32 bytes, as AbFormat writes them.
    pub fn text(&self) -> [u8; STATE_SIZE] {
        let mut out = [b' '; STATE_SIZE];
        let line = alloc::format!("good={} try={} left={}", self.good as char, self.trying as char, self.left);
        out[..line.len()].copy_from_slice(line.as_bytes());
        out[STATE_SIZE - 1] = b'\n';
        out
    }

    /// The slot that is not the good one: where a new kernel goes, and
    /// where the kernel before it stays after it is marked good.
    pub fn other(&self) -> u8 {
        if self.good == b'a' { b'b' } else { b'a' }
    }

    /// Nothing tried: before the other slot's file is replaced.
    pub fn untried(&self) -> State {
        State { good: self.good, trying: b'-', left: 0 }
    }

    /// The other slot tried once at the next start (`kernels try`).
    pub fn tried(&self) -> State {
        State { good: self.good, trying: self.other(), left: 1 }
    }

    /// The kernel before, still in the other slot, tried once again at
    /// the next start (`kernels back`, J102): an update's kernel that
    /// came up and was marked good, but is found wanting later.
    pub fn back(&self) -> Result<State, BackRefused> {
        if self.trying == self.other() && self.left > 0 {
            return Err(BackRefused::AlreadyTrying);
        }
        Ok(self.tried())
    }

    /// At a start that came up, running kernel `running` ("slot=" on the
    /// command line), with `tried` as the file says (None: no file).
    pub fn at_start(&self, running: u8, tried: Option<u8>) -> Start {
        if self.trying == running {
            return Start::CameUp(State { good: running, trying: b'-', left: 0 });
        }
        if self.good != running {
            return Start::Neither;
        }
        match tried {
            // Put up to be tried and not being tried any more: the loader
            // gave up on it. Still pending (try= names it, tries left):
            // put up during this start, after the loader ran.
            Some(slot) if slot != running && self.trying != slot => Start::FellBack(slot),
            Some(slot) => Start::Good { stale: slot == running },
            None => Start::Good { stale: false },
        }
    }
}

/// `tried`'s text for `slot`.
pub fn tried_text(slot: u8) -> [u8; 2] {
    [slot, b'\n']
}

/// `tried` read: the slot it names, None if it names none.
pub fn parse_tried(text: &[u8]) -> Option<u8> {
    match text {
        [slot @ (b'a' | b'b'), b'\n'] => Some(*slot),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
