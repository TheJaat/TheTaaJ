//! Whether the disk takes swapd's pages (swapd-safe-1, K288), as a state
//! that swapd's main loop and the host tests both drive.
//!
//! - A write that fails is kept waiting and tried again each second
//!   (`failing`): the file service restarting, or busy, passes.
//! - A write refused for good - the disk full, a disk error, read-only -
//!   makes swap full (`refusing`): what waits is given back to its
//!   programs' memory at once and after every STORE read meanwhile, no
//!   new piece is taken, and nothing waits for the disk. A program that
//!   asks for swap is answered FULL and its heap takes reserved memory;
//!   one whose pages could not be given back (at its limit, or no frame)
//!   meets the kernel's answer for want of memory, never a hang.
//! - It ends when a write succeeds, or, with nothing waiting to write,
//!   when the volume says it has room again (asked each second).

/// The least free room, in bytes, that ends a refusal with nothing
/// waiting to write: a page or two would fill it again at once.
pub const ROOM_AGAIN: u64 = 1 << 20;

/// What a write of the pages waiting came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrote {
    /// Taken: everything asked written (a write may leave the rest of
    /// the pages for the next turn, swap-margin-1).
    All,
    /// Refused by a file service that may yet answer (restarting, busy).
    Passing,
    /// Refused for good (the disk full, a disk error, read-only).
    Lasting,
}

/// What swapd says or does after a write or a look at the volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Then {
    /// "N pages not written ... tried again each second": the first
    /// failure.
    pub say_failing: bool,
    /// "the disk will not take pages": the refusal begins.
    pub say_refusing: bool,
    /// "the file service takes pages again" (or "the disk has room
    /// again"): the refusal, or the failing, ends.
    pub say_again: bool,
    /// Give back what waits now.
    pub give_back: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Disk {
    failing: bool,
    refusing: bool,
    /// A sync was refused after every write of its round was answered,
    /// and no round has been written whole since (`sync_refused`).
    sync_refused: bool,
}

impl Disk {
    /// Writes fail: pages wait, tried again each second.
    pub fn failing(&self) -> bool {
        self.failing
    }

    /// Swap is full: no new piece, what waits is given back.
    pub fn refusing(&self) -> bool {
        self.refusing
    }

    /// Whether `main` must be woken each second: to try a write again,
    /// or to look at the volume's room.
    pub fn wants_timer(&self) -> bool {
        self.failing || self.refusing
    }

    /// Whether a STORE batch is written as it comes: not while writes
    /// fail (then only the timer tries again, swapd-safe-1).
    pub fn writes_now(&self) -> bool {
        !self.failing
    }

    /// A write of the pages waiting came to `wrote`.
    pub fn wrote(&mut self, wrote: Wrote) -> Then {
        let mut then = Then::default();
        match wrote {
            Wrote::All => {
                then.say_again = self.failing || self.refusing;
                self.failing = false;
                self.refusing = false;
                self.sync_refused = false;
            }
            Wrote::Passing | Wrote::Lasting => {
                then.say_failing = !self.failing;
                self.failing = true;
                if wrote == Wrote::Lasting {
                    then.say_refusing = !self.refusing;
                    self.refusing = true;
                }
                // While swap is full, whatever the try came to: a file
                // service restarting during a refusal does not make the
                // disk any less full.
                then.give_back = self.refusing;
            }
        }
        then
    }

    /// What a round whose writes were all answered and whose sync was
    /// refused for good (a disk error) came to (swap-restart-1): passing
    /// the first time, lasting if it happens again before a round is
    /// written whole. A file service that restarted owes swapd's open
    /// file that error once for the writes the last one never committed
    /// (write-batch-1's errseq): the pages wait and are written again a
    /// second later, where taken as lasting they would all have been
    /// given back and new swap refused (K288) for a disk that is fine.
    /// A disk that is failing is refused again at the next try.
    pub fn sync_refused(&mut self) -> Wrote {
        if self.sync_refused {
            Wrote::Lasting
        } else {
            self.sync_refused = true;
            Wrote::Passing
        }
    }

    /// Nothing waits to be written: no write can say whether the disk
    /// takes pages again, so the volume's room (`room`: None if it could
    /// not be asked, else whether it is writable with ROOM_AGAIN free)
    /// is looked at, while the refusal lasts.
    pub fn nothing_waits(&mut self, room: Option<bool>) -> Then {
        let mut then = Then::default();
        self.failing = false;
        // Nothing waits that a refused sync kept: the next refusal is
        // a new one (the review: dropped or given back, the pages left
        // the flag set until a later restart's owed error was taken for
        // the disk's).
        self.sync_refused = false;
        if self.refusing && room == Some(true) {
            self.refusing = false;
            then.say_again = true;
        }
        then
    }

    /// STOREs were read while the refusal lasts: given back at once,
    /// not at the next second's try (K288, swap-limits-1). Until then
    /// the kernel counts their frames as freed while swapd's heap holds
    /// the same bytes: memory looks found that is only moved, and the
    /// memory manager's answer to a real shortage comes a second late
    /// for each batch. `short`: the last give-back left pages for want
    /// of memory - then giving more back now would only be refused too,
    /// and each costs a call: they wait for the second's try.
    pub fn give_back_after_stores(&self, short: bool) -> bool {
        self.refusing && !short
    }

    /// Whether a new piece may be taken.
    pub fn takes_pieces(&self) -> bool {
        !self.refusing
    }
}
