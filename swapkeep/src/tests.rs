//! The bookkeeping against a simulated kernel and program: pages
//! touched, written, evicted (in two steps, as reclaim does them),
//! discarded and zero-filled, in random orders, while swapd reads its
//! channel, answers FILLs and gives pages back with a disk that takes
//! nothing. The kernel's half is as `Paged::give_back` and
//! `Paged::supply` (TheKernel's memory_object.rs). Since K291 a discard
//! also sends swapd a FORGET - sometimes at once, sometimes later, as the
//! kernel sends it after dropping the page - and a FILL's answer owed
//! from before a discard is passed over (`Pages::stale_answer`).

use super::*;
use std::collections::VecDeque;
use std::vec;
use std::vec::Vec;

#[test]
fn a_store_counts_and_clears_the_give_back_a_fill_then_is_answered() {
    let mut counts = Counts::new(130).unwrap();
    assert_eq!(counts.stores(129), 0);
    assert!(counts.fill_wanted(129));
    counts.stored(129);
    counts.stored(129);
    assert_eq!(counts.stores(129), 2);
    counts.given_back(129);
    assert!(!counts.fill_wanted(129), "given back: its next FILL was answered by it");
    assert!(counts.fill_wanted(128) && counts.fill_wanted(65), "one page's bit, not its word's");
    counts.stored(129);
    assert!(counts.fill_wanted(129));
    assert_eq!(counts.stores(129), 3);
    // Wrapping, as the kernel's u16.
    for _ in 0..u16::MAX {
        counts.stored(0);
    }
    counts.stored(0);
    assert_eq!(counts.stores(0), 0);
    // Out of range: nothing, no panic.
    counts.stored(500);
    counts.given_back(500);
    assert_eq!(counts.stores(500), 0);
    assert!(counts.fill_wanted(500));
}

#[test]
fn the_last_entry_of_each_place_is_asked_in_order_and_taken_drops_them_all() {
    let places = [8, 3, 8, 5, 3, 8];
    let mut asked = Vec::new();
    let drop = give_back(&places, |i| {
        asked.push(i);
        if places[i] == 5 { Answer::Stale } else { Answer::Taken }
    });
    assert_eq!(asked, vec![3, 4, 5], "5's, 3's last, 8's last - in the order they came");
    assert_eq!(drop, vec![true, true, true, false, true, true]);
    // Kept keeps; Unsupported stops.
    let mut asked = Vec::new();
    let drop = give_back(&places, |i| {
        asked.push(i);
        if places[i] == 5 { Answer::Unsupported } else { Answer::Kept }
    });
    assert_eq!(asked, vec![3]);
    assert_eq!(drop, vec![false; 6]);
    assert!(give_back(&[], |_| Answer::Taken).is_empty());
}

/// A page, as the kernel has it: its version is what the program last
/// wrote (0: zeros).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Fresh,
    Missing,
    Asked,
    Present(u32),
    /// Taken out of the mappings, its STORE sent; not yet missing.
    Evicting(u32),
}

enum Message {
    Store(usize, u32),
    Fill(usize),
    /// K291: a discarded page, its kernel STORE count when discarded.
    Forget(usize, u16),
}

struct World {
    pages: Vec<Page>,
    /// The kernel's STORE counts (`end_eviction`).
    kernel_stores: Vec<u16>,
    /// What the program last wrote to each page: what it must read.
    latest: Vec<u32>,
    next_version: u32,
    channel: VecDeque<Message>,
    // swapd's side.
    counts: Counts,
    /// Pages waiting (the disk takes nothing): place, version.
    pending: Vec<(usize, u32)>,
    stored: Vec<bool>,
    seed: u64,
    taken: u32,
    /// The kernel's answers owed to FILLs of pages a discard made Fresh
    /// (K291, `Pages::stale_answer`): passed over when they come.
    owed: Vec<u8>,
    /// Discards whose FORGET is not sent yet (K291): the kernel sends it
    /// after dropping the page, not under the lock - page, count.
    unsent: Vec<(usize, u16)>,
    /// Copies swapd dropped for a FORGET, and FORGETs that found a later
    /// STORE read (kept).
    forgot: u32,
    forget_kept: u32,
    /// swap-readahead-1: pages written to the file (the oldest waiting
    /// first, as `Waiting::write`), a version each; FILLs read ahead.
    file: Vec<u32>,
    ahead: bool,
    ahead_taken: u32,
}

impl World {
    fn new(pages: usize, seed: u64) -> World {
        World {
            pages: vec![Page::Fresh; pages],
            kernel_stores: vec![0; pages],
            latest: vec![0; pages],
            next_version: 1,
            channel: VecDeque::new(),
            counts: Counts::new(pages as u64).unwrap(),
            pending: Vec::new(),
            stored: vec![false; pages],
            seed,
            taken: 0,
            owed: vec![0; pages],
            unsent: Vec::new(),
            forgot: 0,
            forget_kept: 0,
            file: vec![0; pages],
            ahead: false,
            ahead_taken: 0,
        }
    }

    /// With writes to the file and FILLs reading ahead (swap-readahead-1).
    fn reading_ahead(pages: usize, seed: u64) -> World {
        World { ahead: true, ..World::new(pages, seed) }
    }

    /// The disk takes the oldest page waiting.
    fn disk_write(&mut self) {
        if !self.pending.is_empty() {
            let (n, version) = self.pending.remove(0);
            self.file[n] = version;
        }
    }

    fn random(&mut self, below: u64) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed % below
    }

    /// The kernel's supply (a FILL's answer): passed over if the page is
    /// there, being evicted, or Fresh (a ZERO object's, discarded) - or
    /// if it answers a FILL sent before a discard (K291), whatever the
    /// page is now.
    fn supply(&mut self, n: usize, version: u32) {
        if self.owed[n] > 0 {
            self.owed[n] -= 1;
            return;
        }
        if matches!(self.pages[n], Page::Missing | Page::Asked) {
            self.pages[n] = Page::Present(version);
        }
    }

    /// The kernel's give_back: an eviction waited out (here: ended),
    /// then taken only if the counts agree and the page is not there.
    fn kernel_give_back(&mut self, n: usize, version: u32, stores: u16) -> Answer {
        if let Page::Evicting(_) = self.pages[n] {
            self.end_eviction(n);
        }
        if matches!(self.pages[n], Page::Missing | Page::Asked) && self.kernel_stores[n] == stores {
            self.pages[n] = Page::Present(version);
            Answer::Taken
        } else {
            Answer::Stale
        }
    }

    fn end_eviction(&mut self, n: usize) {
        if let Page::Evicting(_) = self.pages[n] {
            self.pages[n] = Page::Missing;
            self.kernel_stores[n] = self.kernel_stores[n].wrapping_add(1);
        }
    }

    /// One thing done by the program, the kernel or swapd.
    fn step(&mut self) {
        let n = self.random(self.pages.len() as u64) as usize;
        match self.random(7) {
            // The program touches it: written if there, zero-filled if
            // Fresh, asked for if missing.
            0 | 1 => match self.pages[n] {
                Page::Present(_) => {
                    self.latest[n] = self.next_version;
                    self.pages[n] = Page::Present(self.next_version);
                    self.next_version += 1;
                }
                Page::Fresh => self.pages[n] = Page::Present(self.latest[n]),
                Page::Missing => {
                    self.pages[n] = Page::Asked;
                    self.channel.push_back(Message::Fill(n));
                }
                Page::Asked | Page::Evicting(_) => {}
            },
            // Reclaim: begins (the STORE sent), or ends.
            2 => match self.pages[n] {
                Page::Present(version) => {
                    self.pages[n] = Page::Evicting(version);
                    self.channel.push_back(Message::Store(n, version));
                }
                Page::Evicting(_) => self.end_eviction(n),
                _ => {}
            },
            // A discard (K291): zero at the next touch. An eviction is
            // waited out first, as the kernel does.
            // Its FORGET (K291) is sent at once, or left for later, with
            // the count the page had when it was dropped.
            3 if self.random(4) == 0 => {
                self.end_eviction(n);
                if self.pages[n] == Page::Asked {
                    self.owed[n] += 1;
                }
                self.pages[n] = Page::Fresh;
                self.latest[n] = 0;
                self.unsent.push((n, self.kernel_stores[n]));
            }
            3 if !self.unsent.is_empty() && self.random(2) == 0 => {
                let (n, count) = self.unsent.remove(0);
                self.channel.push_back(Message::Forget(n, count));
            }
            // swapd reads its channel.
            3 | 4 | 5 => self.swapd_read(),
            // The disk takes a page, when there is one (swap-readahead-1).
            _ if self.ahead && self.random(2) == 0 => self.disk_write(),
            // swapd gives back what waits.
            _ => self.swapd_give_back(),
        }
        self.check();
    }

    fn swapd_read(&mut self) {
        let Some(message) = self.channel.pop_front() else { return };
        match message {
            Message::Store(n, version) => {
                self.counts.stored(n as u64);
                self.pending.push((n, version));
                self.stored[n] = true;
            }
            Message::Forget(n, count) => {
                if self.stored[n] && self.counts.forget_wanted(n as u64, count) {
                    self.stored[n] = false;
                    self.pending.retain(|&(at, _)| at != n);
                    self.forgot += 1;
                } else if self.stored[n] {
                    self.forget_kept += 1;
                }
            }
            Message::Fill(n) => {
                if !self.counts.fill_wanted(n as u64) {
                    return;
                }
                let version = match self.pending.iter().rev().find(|&&(at, _)| at == n) {
                    Some(&(_, version)) if self.stored[n] => version,
                    // Written: read back from the file.
                    None if self.stored[n] => self.file[n],
                    // Never stored (or given back): zeros.
                    _ => 0,
                };
                self.supply(n, version);
                if self.ahead {
                    self.read_ahead(n);
                }
            }
        }
    }

    /// swapd's read-ahead (swap-readahead-1): the run of written pages
    /// after `n`, nothing of theirs waiting, given back from the file
    /// with the STOREs swapd has read of each - as `fill_ahead`.
    fn read_ahead(&mut self, n: usize) {
        let run = ahead(n as u64, self.pages.len() as u64, AHEAD_MOST, |m| {
            let m = m as usize;
            self.stored[m] && self.counts.fill_wanted(m as u64) && !self.pending.iter().any(|&(at, _)| at == m)
        });
        for m in n + 1..=n + run as usize {
            if self.kernel_give_back(m, self.file[m], self.counts.stores(m as u64)) == Answer::Taken {
                self.counts.given_back(m as u64);
                self.stored[m] = false;
                self.ahead_taken += 1;
            }
        }
    }

    fn swapd_give_back(&mut self) {
        let places: Vec<u64> = self.pending.iter().map(|&(at, _)| at as u64).collect();
        let pending = self.pending.clone();
        let mut taken = Vec::new();
        let drop = give_back(&places, |i| {
            let (n, version) = pending[i];
            let answer = self.kernel_give_back(n, version, self.counts.stores(n as u64));
            if answer == Answer::Taken {
                taken.push(n);
            }
            answer
        });
        for n in taken {
            self.counts.given_back(n as u64);
            self.stored[n] = false;
            self.taken += 1;
        }
        let mut kept = drop.iter();
        self.pending.retain(|_| !*kept.next().unwrap());
    }

    /// Never an old page; never a lost one.
    fn check(&self) {
        for n in 0..self.pages.len() {
            match self.pages[n] {
                Page::Present(version) | Page::Evicting(version) => {
                    assert_eq!(version, self.latest[n], "page {n} is older than its program wrote (seed {})", self.seed);
                }
                // Missing: its latest bytes on their way, or waiting.
                Page::Missing | Page::Asked => {
                    let sent = self.channel.iter().any(|m| matches!(m, Message::Store(at, v) if *at == n && *v == self.latest[n]));
                    let waiting = self.stored[n] && self.pending.iter().rev().find(|&&(at, _)| at == n).is_some_and(|&(_, v)| v == self.latest[n]);
                    let written = self.stored[n] && !self.pending.iter().any(|&(at, _)| at == n) && self.file[n] == self.latest[n];
                    assert!(sent || waiting || written, "page {n}'s latest bytes are nowhere (seed {})", self.seed);
                }
                Page::Fresh => assert_eq!(self.latest[n], 0),
            }
        }
    }
}

/// K291: everything sent and read at the end, a page whose last change
/// was a discard leaves swapd nothing - its copy freed.
fn drain(world: &mut World) {
    for (n, count) in core::mem::take(&mut world.unsent) {
        world.channel.push_back(Message::Forget(n, count));
    }
    while !world.channel.is_empty() {
        world.swapd_read();
        world.check();
    }
    for n in 0..world.pages.len() {
        if world.pages[n] == Page::Fresh {
            assert!(!world.stored[n] && !world.pending.iter().any(|&(at, _)| at == n), "page {n} discarded, its copy kept (seed {})", world.seed);
        }
    }
}

#[test]
fn a_forget_frees_a_discarded_copy_and_never_a_later_one() {
    let (mut forgot, mut kept) = (0, 0);
    for seed in 1..=2000u64 {
        let mut world = World::new(4, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..2000 {
            world.step();
        }
        drain(&mut world);
        forgot += world.forgot;
        kept += world.forget_kept;
    }
    // Both happened, many times: copies freed, and FORGETs that came
    // after a later STORE (the race the counts are for).
    assert!(forgot > 10_000 && kept > 500, "{forgot} forgotten, {kept} kept");
}

#[test]
fn pages_given_back_in_any_order_are_never_old_and_never_lost() {
    let mut taken = 0;
    for seed in 1..=400u64 {
        let mut world = World::new(4, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..2000 {
            world.step();
        }
        taken += world.taken;
    }
    // The give-back really happened, many times: not a test of nothing.
    assert!(taken > 10_000, "only {taken} pages given back");
}

#[test]
fn the_run_read_ahead_stops_at_the_first_page_not_wanted_and_the_object_s_end() {
    assert_eq!(ahead(0, 100, 8, |_| true), 8);
    assert_eq!(ahead(95, 100, 8, |_| true), 4);
    assert_eq!(ahead(99, 100, 8, |_| true), 0);
    assert_eq!(ahead(10, 100, 8, |m| m != 13), 2);
    assert_eq!(ahead(10, 100, 8, |m| m != 11), 0);
    assert_eq!(ahead(u64::MAX - 1, u64::MAX, 8, |_| true), 0);
    assert_eq!(ahead(0, 100, 0, |_| true), 0);
}

#[test]
fn pages_read_ahead_are_never_old_and_never_lost() {
    let (mut ahead_taken, mut taken) = (0, 0);
    for seed in 1..=400u64 {
        let mut world = World::reading_ahead(12, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..3000 {
            world.step();
        }
        drain(&mut world);
        ahead_taken += world.ahead_taken;
        taken += world.taken;
    }
    // Read ahead and given back, many times, beside the full disk's
    // give-back: not a test of nothing.
    assert!(ahead_taken > 3_000 && taken > 1_000, "{ahead_taken} read ahead, {taken} given back");
}
