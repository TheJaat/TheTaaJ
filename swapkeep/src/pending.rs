//! The pages swapd keeps until they are written, and their bytes
//! (swap-margin-1), as swapd's loop and the host tests both drive.
//!
//! swapd keeps them in memory it took at its start, never more: the
//! list and the bytes are made as big as `kept`'s cap allows, and every
//! change here is made in place. Before, each write that failed copied
//! what was left into new lists, each page dropped did the same, and the
//! bytes grew by doubling: up to 16 MiB kept took twice that and more at
//! the moment memory was shortest - while the file service was being
//! restarted, the only time writes fail for long. swapd, a service, took
//! it below the level programs wait at, out of the room left for the
//! file service to start in, and waited for memory itself; memd ended
//! the program whose pages it was keeping (MaK's round 5,
//! aarch64-swap-test under a loaded host: `77 "swapcheck" ended, which
//! had 95 MiB, for 65 "swapd" waiting`).
//!
//! The order is the order the bytes came in: a page kept twice waits
//! twice, and the later copy is the later in the list - what a FILL reads
//! (its last) and what a write writes last.

use alloc::vec::Vec;

/// A page waiting: its place in the file, and where its bytes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    pub at: u64,
    pub from: usize,
}

/// The pages waiting and their bytes, in memory taken once.
pub struct Waiting {
    pub pages: Vec<Pending>,
    pub data: Vec<u8>,
    /// A run of pages side by side in the file, gathered for one write.
    run: Vec<u8>,
    size: usize,
}

impl Waiting {
    /// Room for `most` pages of `size` bytes, and runs of up to `run`
    /// pages: taken now, and touched, so that it is there when memory is
    /// short - the kernel gives a page its frame when it is first
    /// written, and this is written with ones, not zeros, which an
    /// allocator may take as already there.
    pub fn new(most: usize, size: usize, run: usize) -> Waiting {
        let mut pages = Vec::with_capacity(most);
        pages.resize(most, Pending { at: u64::MAX, from: usize::MAX });
        pages.clear();
        let mut data = Vec::with_capacity(most * size);
        data.resize(most * size, 0xff);
        core::hint::black_box(&mut data[..]);
        data.clear();
        let mut bytes = Vec::with_capacity(run.max(1) * size);
        bytes.resize(run.max(1) * size, 0xff);
        core::hint::black_box(&mut bytes[..]);
        bytes.clear();
        Waiting { pages, data, run: bytes, size }
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// The bytes of the `i`th page waiting.
    pub fn bytes(&self, i: usize) -> &[u8] {
        let from = self.pages[i].from;
        &self.data[from..from + self.size]
    }

    /// A page's bytes, to keep for `at`.
    pub fn push(&mut self, at: u64, bytes: &[u8]) {
        self.pages.push(Pending { at, from: self.data.len() });
        self.data.extend_from_slice(bytes);
    }

    /// The latest bytes waiting for `at`, if any.
    pub fn latest(&self, at: u64) -> Option<&[u8]> {
        self.pages.iter().rposition(|page| page.at == at).map(|i| self.bytes(i))
    }

    /// Keeps the pages `keep` says (given each one's place in the list),
    /// the others dropped: in place, their bytes moved down over the
    /// dropped ones' in the order they came.
    pub fn keep(&mut self, mut keep: impl FnMut(usize, &Pending) -> bool) {
        let mut i = 0;
        self.pages.retain(|page| {
            let kept = keep(i, page);
            i += 1;
            kept
        });
        // Each page's bytes move down, and only over bytes already moved
        // or dropped: never over a page's not yet moved.
        self.pages.sort_unstable_by_key(|page| page.from);
        let mut to = 0;
        for page in self.pages.iter_mut() {
            if page.from != to {
                self.data.copy_within(page.from..page.from + self.size, to);
            }
            page.from = to;
            to += self.size;
        }
        self.data.truncate(to);
    }

    /// Writes the pages waiting, with `write(at, bytes)`: sorted by where
    /// they go, each run of pages side by side in the file (up to the
    /// run's room) in one write, a page kept twice in the order its copies
    /// came. At the first write that fails, it and the rest stay
    /// waiting - the file service that refused one run would refuse the
    /// next (swapd-safe-1) - and its error is returned.
    ///
    /// Each write is made only if `go_on()` says so, asked before it:
    /// the rest wait for the next call, and swapd reads its pager
    /// channels in between, so the kernel sees pages taken while a slow
    /// file service works through them. Writing all of them first, a run
    /// at a time, the kernel saw nothing taken for as long as that took -
    /// past a minute (HELD_UP_TICKS) it called reclaim stalled, and the
    /// program swapping took every frame down to the reserve
    /// (swap-margin-1: MaK's L2, a file service slow to write after its
    /// restart). swapd's `go_on` is time, not a count: a bound on pages
    /// or writes would hold back a fast disk with scattered pages.
    pub fn write<E>(&mut self, page_size: u64, go_on: impl FnMut() -> bool, write: impl FnMut(u64, &[u8]) -> Result<(), E>) -> Result<(), E> {
        self.write_and_sync(page_size, go_on, write, || Ok(()))
    }

    /// As `write`, and then, when every run it wrote was written (all of
    /// them, or those `go_on` let it write), `sync()` before their bytes
    /// are let go (write-batch-1): the file service answers a write
    /// before its commit, so a file service killed or crashed in between
    /// would lose these, the only copies (the kernel freed the pages'
    /// frames when it sent them). A sync that fails keeps every page of
    /// the round, to be written again, and its error is returned.
    /// (Carried here from swapd's `write_pending` when swap-margin-1 moved
    /// that into this module: stack-batch-1; and joined with
    /// swap-margin-1's round 2 `go_on` in stack-batch-2: a round cut
    /// short by `go_on` syncs what it wrote, and the rest wait.)
    pub fn write_and_sync<E>(
        &mut self,
        page_size: u64,
        mut go_on: impl FnMut() -> bool,
        mut write: impl FnMut(u64, &[u8]) -> Result<(), E>,
        sync: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        let most = (self.run.capacity() / self.size).max(1);
        self.pages.sort_unstable_by_key(|page| (page.at, page.from));
        let mut written = 0;
        let mut failed = None;
        while written < self.pages.len() && go_on() {
            let first = written;
            let mut last = first;
            while last + 1 < self.pages.len() && last + 1 - first < most && self.pages[last + 1].at == self.pages[last].at + page_size {
                last += 1;
            }
            self.run.clear();
            for page in &self.pages[first..=last] {
                self.run.extend_from_slice(&self.data[page.from..page.from + self.size]);
            }
            if let Err(error) = write(self.pages[first].at, &self.run) {
                failed = Some(error);
                break;
            }
            written = last + 1;
        }
        if failed.is_none() && written > 0 {
            if let Err(error) = sync() {
                written = 0;
                failed = Some(error);
            }
        }
        self.keep(|i, _| i >= written);
        failed.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::vec;
    use std::vec::Vec;

    const SIZE: usize = 16;
    const PAGE: u64 = SIZE as u64;

    fn page(n: u8) -> [u8; SIZE] {
        [n; SIZE]
    }

    /// The memory taken at the start is all it ever uses.
    fn same_memory(w: &Waiting, pages: usize, data: usize, run: usize) {
        assert_eq!((w.pages.capacity(), w.data.capacity(), w.run.capacity()), (pages, data, run), "memory taken after the start");
    }

    #[test]
    fn its_memory_is_taken_and_touched_at_the_start() {
        let w = Waiting::new(8, SIZE, 2);
        assert!(w.is_empty() && w.data.is_empty());
        assert!(w.pages.capacity() >= 8 && w.data.capacity() >= 8 * SIZE && w.run.capacity() >= 2 * SIZE);
        // Touched: written, so every byte under the capacity is ones.
        let data = unsafe { core::slice::from_raw_parts(w.data.as_ptr(), 8 * SIZE) };
        assert!(data.iter().all(|&b| b == 0xff));
        let run = unsafe { core::slice::from_raw_parts(w.run.as_ptr(), 2 * SIZE) };
        assert!(run.iter().all(|&b| b == 0xff));
    }

    #[test]
    fn keep_drops_in_place_and_keeps_the_order_the_bytes_came_in() {
        let mut w = Waiting::new(8, SIZE, 2);
        let (p, d, r) = (w.pages.capacity(), w.data.capacity(), w.run.capacity());
        for (at, n) in [(5, 1), (2, 2), (7, 3), (5, 4), (1, 5)] {
            w.push(at * PAGE, &page(n));
        }
        w.keep(|i, page| i != 1 && page.at != 7 * PAGE);
        let kept: Vec<(u64, u8)> = (0..w.len()).map(|i| (w.pages[i].at / PAGE, w.bytes(i)[0])).collect();
        assert_eq!(kept, vec![(5, 1), (5, 4), (1, 5)]);
        assert_eq!(w.data.len(), 3 * SIZE);
        assert_eq!(w.latest(5 * PAGE), Some(&page(4)[..]), "the later copy is the later in the list");
        same_memory(&w, p, d, r);
    }

    #[test]
    fn a_write_sends_runs_side_by_side_and_the_later_copy_last() {
        let mut w = Waiting::new(8, SIZE, 2);
        let (p, d, r) = (w.pages.capacity(), w.data.capacity(), w.run.capacity());
        for (at, n) in [(3, 1), (1, 2), (2, 3), (3, 4), (4, 5)] {
            w.push(at * PAGE, &page(n));
        }
        let mut writes = Vec::new();
        let done: Result<(), ()> = w.write(PAGE, || true, |at, bytes| {
            writes.push((at / PAGE, bytes.chunks(SIZE).map(|b| b[0]).collect::<Vec<u8>>()));
            Ok(())
        });
        assert_eq!(done, Ok(()));
        assert!(w.is_empty() && w.data.is_empty());
        // Runs of two at most (the run's room): 1-2, then 3 (its first
        // copy), then 3 again (the later) with 4.
        assert_eq!(writes, vec![(1, vec![2, 3]), (3, vec![1]), (3, vec![4, 5])]);
        same_memory(&w, p, d, r);
    }

    #[test]
    fn a_failed_write_keeps_its_run_and_the_rest_and_drops_what_was_written() {
        let mut w = Waiting::new(8, SIZE, 4);
        let (p, d, r) = (w.pages.capacity(), w.data.capacity(), w.run.capacity());
        for (at, n) in [(9, 1), (1, 2), (2, 3), (5, 4), (9, 5)] {
            w.push(at * PAGE, &page(n));
        }
        let mut calls = 0;
        let done = w.write(PAGE, || true, |at, _| {
            calls += 1;
            if at == 5 * PAGE {
                Err("gone")
            } else {
                Ok(())
            }
        });
        assert_eq!(done, Err("gone"));
        assert_eq!(calls, 2, "nothing more asked after the failure");
        let kept: Vec<(u64, u8)> = (0..w.len()).map(|i| (w.pages[i].at / PAGE, w.bytes(i)[0])).collect();
        assert_eq!(kept, vec![(9, 1), (5, 4), (9, 5)], "1 and 2 written; 5, and both copies of 9, in the order they came");
        assert_eq!(w.latest(9 * PAGE), Some(&page(5)[..]));
        same_memory(&w, p, d, r);
    }

    #[test]
    fn a_sync_comes_after_every_write_and_one_that_fails_keeps_the_round() {
        let mut w = Waiting::new(8, SIZE, 4);
        let (p, d, r) = (w.pages.capacity(), w.data.capacity(), w.run.capacity());
        for (at, n) in [(3, 1), (1, 2), (3, 3)] {
            w.push(at * PAGE, &page(n));
        }
        let writes = core::cell::Cell::new(0);
        let mut synced_after = None;
        let done = w.write_and_sync(PAGE, || true, |_, _| {
            writes.set(writes.get() + 1);
            Ok(())
        }, || {
            synced_after = Some(writes.get());
            Err("sync")
        });
        assert_eq!(done, Err("sync"));
        assert_eq!(synced_after, Some(3), "the sync after the last write");
        let kept: Vec<(u64, u8)> = (0..w.len()).map(|i| (w.pages[i].at / PAGE, w.bytes(i)[0])).collect();
        assert_eq!(kept, vec![(3, 1), (1, 2), (3, 3)], "every page kept, in the order they came");
        assert_eq!(w.latest(3 * PAGE), Some(&page(3)[..]));
        // Then a round whose sync passes lets them go; a failed write is
        // not followed by a sync; nothing waiting asks for none.
        assert_eq!(w.write_and_sync(PAGE, || true, |_, _| Ok(()), || Ok::<(), &str>(())), Ok(()));
        assert!(w.is_empty());
        let mut synced = false;
        w.push(PAGE, &page(4));
        assert_eq!(w.write_and_sync(PAGE, || true, |_, _| Err("gone"), || { synced = true; Ok(()) }), Err("gone"));
        assert!(!synced, "no sync after a failed write");
        assert_eq!(w.len(), 1);
        w.keep(|_, _| false);
        assert_eq!(w.write_and_sync(PAGE, || true, |_, _| Ok::<(), &str>(()), || { synced = true; Ok(()) }), Ok(()));
        assert!(!synced, "no sync when nothing was written");
        same_memory(&w, p, d, r);
    }

    #[test]
    fn a_write_asks_before_each_and_keeps_the_rest() {
        let mut w = Waiting::new(8, SIZE, 2);
        for at in [4, 1, 3, 2, 9, 6] {
            w.push(at * PAGE, &page(at as u8));
        }
        let mut writes = Vec::new();
        let mut asked = 0;
        let done = w.write(
            PAGE,
            || {
                asked += 1;
                asked <= 2
            },
            |at, b| {
                writes.push((at / PAGE, b.len() / SIZE));
                Ok::<(), ()>(())
            },
        );
        assert_eq!(done, Ok(()));
        assert_eq!(writes, vec![(1, 2), (3, 2)], "two writes, a run of two each");
        assert_eq!(asked, 3, "asked before each, and once more");
        let left: Vec<u64> = w.pages.iter().map(|page| page.at / PAGE).collect();
        assert_eq!(left, vec![9, 6], "the rest kept, in the order they came");
        assert_eq!(w.latest(9 * PAGE), Some(&page(9)[..]));
        // Told no at once: nothing written, nothing lost.
        writes.clear();
        assert_eq!(w.write(PAGE, || false, |at, b| { writes.push((at / PAGE, b.len() / SIZE)); Ok::<(), ()>(()) }), Ok(()));
        assert!(writes.is_empty());
        assert_eq!(w.len(), 2);
        // A failure is a failure.
        assert_eq!(w.write(PAGE, || true, |_, _| Err("gone")), Err("gone"));
        assert_eq!(w.len(), 2);
        // Nothing waiting: never asked.
        let mut e = Waiting::new(2, SIZE, 1);
        assert_eq!(e.write(PAGE, || panic!("asked with nothing to write"), |_, _| Ok::<(), ()>(())), Ok(()));
    }

    /// Random pushes, drops and writes that fail now and then, against a
    /// model: what the file holds at the end is each place's latest
    /// bytes, and no step takes memory.
    #[test]
    fn against_a_model_nothing_is_lost_reordered_or_allocated() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..300 {
            let most = 1 + next(24) as usize;
            let mut w = Waiting::new(most, SIZE, 1 + next(6) as usize);
            let (p, d, r) = (w.pages.capacity(), w.data.capacity(), w.run.capacity());
            let mut file: BTreeMap<u64, u8> = BTreeMap::new();
            // The latest bytes swapd has for each place: the file's, or a
            // copy waiting.
            let mut model: BTreeMap<u64, u8> = BTreeMap::new();
            let mut stamp = 0u8;
            for _ in 0..200 {
                match next(4) {
                    0 | 1 if w.len() < most => {
                        let at = next(12) * PAGE;
                        stamp = stamp.wrapping_add(1);
                        w.push(at, &page(stamp));
                        model.insert(at, stamp);
                    }
                    2 => {
                        // A place dropped (FORGET, or its object gone).
                        let at = next(12) * PAGE;
                        w.keep(|_, page| page.at != at);
                        file.remove(&at);
                        model.remove(&at);
                    }
                    _ => {
                        let fail = next(3) == 0;
                        let mut runs = next(4) as usize;
                        let mut n = 0;
                        let go_on = move || {
                            runs = runs.wrapping_sub(1);
                            runs != usize::MAX
                        };
                        let _ = w.write(PAGE, go_on, |at, bytes| {
                            n += 1;
                            if fail && n > 1 {
                                return Err(());
                            }
                            for (k, b) in bytes.chunks(SIZE).enumerate() {
                                assert!(b.iter().all(|&x| x == b[0]), "a page's bytes mixed");
                                file.insert(at + k as u64 * PAGE, b[0]);
                            }
                            Ok(())
                        });
                    }
                }
                for (&at, &n) in &model {
                    assert_eq!(w.latest(at).map(|b| b[0]).or(file.get(&at).copied()), Some(n), "place {at}");
                }
                same_memory(&w, p, d, r);
            }
            while !w.is_empty() {
                let _ = w.write(PAGE, || true, |at, bytes| {
                    for (k, b) in bytes.chunks(SIZE).enumerate() {
                        file.insert(at + k as u64 * PAGE, b[0]);
                    }
                    Ok::<(), ()>(())
                });
            }
            assert_eq!(file.iter().filter(|(at, _)| model.contains_key(at)).count(), model.len());
            for (at, n) in &model {
                assert_eq!(file.get(at), Some(n));
            }
        }
    }
}
