//! swapd's bookkeeping for giving pages back (K288): what it must know
//! to hand a page it cannot write back to its object, without ever
//! making the object's page older than it was.
//!
//! When the file service refuses swapd's writes for good (the disk full,
//! a disk error, read-only), the pages swapd was sent wait in its memory
//! (swapd-safe-1). They cost what they did as the programs' own, and the
//! kernel gains nothing by sending more. So swapd gives them back to
//! their objects (MEMORY_SUPPLY with `abi::pager::give_back_word`), and
//! the kernel has the memory it had before.
//!
//! A page given back must be the page's latest bytes. Two things can make
//! swapd's copy older than the kernel's, both while swapd holds it:
//!
//! - the page was asked for (FILL) and answered from swapd's copy, then
//!   written by its program and sent again: a later STORE is on its way;
//! - the page was discarded (MEMORY_DISCARD, K291), touched again - zero,
//!   from the kernel - written, and sent again: the same.
//!
//! swapd cannot see either until it reads that later STORE. The kernel
//! can: it counts each page's STOREs, and swapd counts those it reads
//! (`Counts::stored`). A STORE is read in the order it was sent, on one
//! channel, so the two counts agree only when no later STORE is on its
//! way. The kernel takes the page only then, and only if the page is
//! not there; otherwise it answers Stale and changes nothing. swapd then
//! keeps its copy: the later STORE, when it comes, takes its place.
//!
//! One more thing follows from a page given back while its toucher's
//! FILL is already in swapd's channel. The kernel had sent the FILL for
//! the page when it was missing, and the give-back answered it. When
//! swapd reads that FILL, its answer would be a second one. If the page
//! has been sent again since, that second answer lands on a missing page
//! and makes it old. So a page given back is not answered at its next
//! FILL (`Counts::fill_wanted`). Any FILL after the give-back comes after
//! a STORE, which clears that (`stored`).
//!
//! The same counts make the kernel's FORGET safe (K291): a page
//! discarded is named with the count it had then, and swapd drops its
//! copy only if it has read no STORE since (`Counts::forget_wanted`).

#![no_std]

extern crate alloc;

pub mod budget;
pub mod disk;
pub mod kept;
pub mod order;
pub mod pending;
#[cfg(test)]
extern crate std;

use alloc::vec::Vec;

/// An object's pages, as swapd has heard of them.
pub struct Counts {
    /// The STOREs of each page read, wrapping: the kernel's count, when
    /// nothing is on its way (`abi::pager::give_back_word`).
    stores: Vec<u16>,
    /// The pages given back since their last STORE, a bit each.
    back: Vec<u64>,
}

impl Counts {
    /// For an object of `pages` pages; None if there is no room.
    pub fn new(pages: u64) -> Option<Counts> {
        let pages = usize::try_from(pages).ok()?;
        let mut stores = Vec::new();
        stores.try_reserve_exact(pages).ok()?;
        stores.resize(pages, 0);
        let mut back = Vec::new();
        back.try_reserve_exact(pages.div_ceil(64)).ok()?;
        back.resize(pages.div_ceil(64), 0);
        Some(Counts { stores, back })
    }

    /// A STORE of page `n` read.
    pub fn stored(&mut self, n: u64) {
        if let Some(count) = self.stores.get_mut(n as usize) {
            *count = count.wrapping_add(1);
            self.set_back(n, false);
        }
    }

    /// The STOREs of page `n` read: what a give-back of it says.
    pub fn stores(&self, n: u64) -> u16 {
        self.stores.get(n as usize).copied().unwrap_or(0)
    }

    /// Whether a FORGET of page `n` (K291, `abi::pager::FORGET`) drops
    /// swapd's copy: only if swapd has read as many STOREs of it as the
    /// kernel had sent when the page was discarded - the copy is then
    /// from before the discard. More read: the page was written and
    /// stored again after the discard, ahead of the FORGET on the
    /// channel, and that copy is its latest - kept.
    pub fn forget_wanted(&self, n: u64, kernel_stores: u16) -> bool {
        (n as usize) < self.stores.len() && self.stores(n) == kernel_stores
    }

    /// Page `n` given back, and taken.
    pub fn given_back(&mut self, n: u64) {
        self.set_back(n, true);
    }

    /// Whether a FILL of page `n` is to be answered: not if the page was
    /// given back since its last STORE. That FILL was sent before the
    /// give-back, which answered it.
    pub fn fill_wanted(&self, n: u64) -> bool {
        self.back.get((n / 64) as usize).is_none_or(|word| word & (1 << (n % 64)) == 0)
    }

    fn set_back(&mut self, n: u64, on: bool) {
        if let Some(word) = self.back.get_mut((n / 64) as usize) {
            if on {
                *word |= 1 << (n % 64);
            } else {
                *word &= !(1 << (n % 64));
            }
        }
    }
}

/// Pages a FILL reads ahead at most (swap-readahead-1): its page's
/// neighbours after it, read with it in one go - a heap is mostly
/// touched in order, and a swapped one came back one read per page.
pub const AHEAD_MOST: u64 = 8;

/// How many pages after page `n` of an object of `pages` pages a FILL of
/// it reads with it (swap-readahead-1): the run of pages from `n + 1`
/// on, at most `most`, while `wanted` says each is one to read ahead -
/// its latest bytes in the file, written (none waiting), and not given
/// back since. The first that is not ends the run: one read, no gap.
pub fn ahead(n: u64, pages: u64, most: u64, wanted: impl Fn(u64) -> bool) -> u64 {
    let end = n.saturating_add(1).saturating_add(most).min(pages);
    (n.saturating_add(1)..end).take_while(|&m| wanted(m)).count() as u64
}

/// What the kernel said to a page given back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    /// The page is its object's again: swapd's copy is dropped.
    Taken,
    /// A later STORE is on its way, or the page is there: kept, for that
    /// STORE to take its place.
    Stale,
    /// Not taken now - the program at its limit, no frame free, or the
    /// copy failed its check: kept, tried again later.
    Kept,
    /// The kernel does not take pages given back (older than K288):
    /// kept, and none of the rest asked.
    Unsupported,
}

/// The waiting pages to give back, in the order they came: their places
/// in the file, a page each. `give` is asked for the last entry of each
/// place - the one whose bytes the latest STORE brought - in the order
/// they came. Each answer counts for every entry of its place. Returns,
/// for each entry, whether it is to be dropped: the entries of a place
/// that was Taken. It stops at the first Unsupported.
pub fn give_back(places: &[u64], mut give: impl FnMut(usize) -> Answer) -> Vec<bool> {
    let mut drop = alloc::vec![false; places.len()];
    // The entries by place, each place's in the order they came: its
    // last is the one asked, and a Taken drops the whole run. Sorted, not
    // searched: thousands of pages may wait on a full disk.
    let mut by_place: Vec<usize> = (0..places.len()).collect();
    by_place.sort_by_key(|&i| (places[i], i));
    let mut last_of_place: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    while start < by_place.len() {
        let mut end = start + 1;
        while end < by_place.len() && places[by_place[end]] == places[by_place[start]] {
            end += 1;
        }
        last_of_place.push((start, end));
        start = end;
    }
    // Asked in the order the pages came.
    last_of_place.sort_by_key(|&(_, end)| by_place[end - 1]);
    for (start, end) in last_of_place {
        match give(by_place[end - 1]) {
            Answer::Taken => {
                for &i in &by_place[start..end] {
                    drop[i] = true;
                }
            }
            Answer::Stale | Answer::Kept => {}
            Answer::Unsupported => break,
        }
    }
    drop
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod limits_tests;
