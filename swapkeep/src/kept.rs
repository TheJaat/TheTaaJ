//! How many pages swapd keeps in its own memory (TheJat-WSL's review of
//! swap-limits-1, mail 492), as a state swapd's main loop and the host
//! tests both drive.
//!
//! Pages wait in swapd's memory while writes fail (tried again each
//! second) and, while the disk refuses for good, when a give-back fails
//! for want of memory (the program at its limit, or no frame): the kernel
//! sets no hold then (only a give-back it takes does), so reclaim goes on
//! sending that object's pages, and swapd, keeping each, grew without
//! end until it had no memory itself. A STORE has no answer - the kernel
//! freed the page's frame when it sent it, so swapd's copy is the only
//! one and cannot be refused - and FULL answers only a new piece. What
//! the kernel takes as "stop" is the pager's channel full: reclaim looks
//! (`can_store`) before it takes a page, sends nothing to a full one, and
//! counts itself held up (m5-swap-1); a toucher's FILL that finds it full
//! sleeps a tick and asks again, killable.
//!
//! So past `max` pages swapd reads no pager channel: each that comes
//! ready is set aside, not watched again, and its channel fills. Reading
//! starts again once the pages kept are down to half of `max` - given
//! back as memory comes free (the second's try), written once the disk
//! takes them, or dropped with a program that ended - not at one under
//! `max`, which would stop and start again with every page.

/// The most bytes of pages swapd keeps in its memory before it stops
/// reading: four batches, so a working disk, written at one
/// (`order::BATCHES_WAITING`), never meets it.
///
/// It was 16 MiB (mail 492), taken as the pages came, by a list that
/// doubled. swapd now takes it all at its start (`pending::Waiting`,
/// swap-margin-1), so it costs the machine always, and 16 MiB was a
/// twelfth of a 192 MiB one. Keeping more does not keep the machine
/// going while the file service restarts: each page kept is the memory
/// the program had in it, taken by a service, which does not wait where
/// programs do; stopped sooner, the kernel finds the pager's channels
/// full and the programs swapping wait for it (reclaim held up).
pub const MAX_BYTES: u64 = 1 << 20;

/// `MAX_BYTES` in pages of `page_size`: at least four batches of
/// `batch` pages (64 KiB pages: 256).
pub fn max_pages(page_size: u64, batch: usize) -> usize {
    let pages = MAX_BYTES / page_size.max(1);
    (pages as usize).max(4 * batch)
}

/// Whether swapd reads its pager channels.
#[derive(Clone, Copy, Debug)]
pub struct Kept {
    max: usize,
    stopped: bool,
}

impl Kept {
    pub fn new(max: usize) -> Kept {
        Kept { max: max.max(2), stopped: false }
    }

    pub fn max(&self) -> usize {
        self.max
    }

    /// Stopped: no pager channel is read.
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// Before a pager message is read, with `pending` pages kept: false
    /// stops reading (from `max` on); `Some(true)` the first time, to be
    /// said once.
    pub fn reads(&mut self, pending: usize) -> (bool, bool) {
        if self.stopped {
            return (false, false);
        }
        if pending >= self.max {
            self.stopped = true;
            return (false, true);
        }
        (true, false)
    }

    /// After pages kept went (written, given back, dropped), `pending`
    /// left: true if reading starts again now - the channels set aside
    /// are watched again, and that is said.
    pub fn resumes(&mut self, pending: usize) -> bool {
        if self.stopped && pending <= self.max / 2 {
            self.stopped = false;
            return true;
        }
        false
    }
}
