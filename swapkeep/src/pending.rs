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
        self.write_and_sync(page_size, go_on, write, || Ok(()), |_| false)
    }

    /// As `write`, and then, when it wrote any run (all of them, those
    /// `go_on` let it write, or those before a write that failed),
    /// `sync()` before their bytes are let go (write-batch-1): the file
    /// service answers a write before its commit, so a file service
    /// killed or crashed in between would lose these, the only copies
    /// (the kernel freed the pages' frames when it sent them). A page
    /// leaves only after a sync that covers its write succeeded - but
    /// for a file service that restarts inside a round and whose next
    /// one answers the later writes and the sync (nothing here can tell
    /// the two apart: a follow-up, write-batch-1's journal). A sync
    /// that fails keeps every page of the round, to be written again,
    /// and its error is returned - or the failed write's, if one failed:
    /// what the disk said first, which swapd judges the disk by.
    ///
    /// A write that failed because the file service may be gone (`gone`
    /// says so of its error: swapd's FileError::Unreachable, the service
    /// dead or not answering) is not followed by a sync, and the whole
    /// round is kept: the writes before it may have died with that
    /// service, uncommitted, and a sync would reach the next one, which
    /// never had them, and succeed. Only a refusal from a service that
    /// answered (busy, the disk full or failing, read-only) is followed
    /// by the sync of what was written before it.
    /// (batch2-swap-fix-1: a write that failed after others had been
    /// written was not followed by a sync, and those others were let go
    /// unsynced, whatever the failure.)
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
        gone: impl Fn(&E) -> bool,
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
        if failed.as_ref().is_some_and(&gone) {
            written = 0;
        } else if written > 0 {
            if let Err(error) = sync() {
                written = 0;
                failed = failed.or(Some(error));
            }
        }
        self.keep(|i, _| i >= written);
        failed.map_or(Ok(()), Err)
    }

    /// As `write_and_sync`, every write of the round and its sync made
    /// through one open file (swap-restart-1): `file`, or one `open`
    /// makes now if none is kept. A file service that restarts keeps an
    /// open file's channel in init's hold and owes it an error at its
    /// next sync for the writes the service before answered and never
    /// committed (write-batch-1's errseq), or, for a file it did not
    /// keep, closes the channel, so every request on it after fails.
    /// Either way the round fails and is kept, where by path the later
    /// writes and the sync went to the next service and passed.
    ///
    /// An error `gone` says of (swapd: the file service unreachable) at
    /// a write is followed by no sync, as in `write_and_sync`. An error
    /// `closed` says of (swapd: the file's channel closed - the service
    /// that had it ended, and the next did not keep it), from a write or
    /// the sync, lets the file go: the next round opens another. Not for
    /// a write that timed out: the service may still serve it, and a
    /// newer write of the same place on another channel could be served
    /// before it (the review of the design). A round is never written
    /// through two files, so a file opened on the next service never
    /// covers the last one's writes.
    /// An open that fails is the round's error, nothing written. Nothing
    /// waiting: nothing opened or asked.
    #[allow(clippy::too_many_arguments)]
    pub fn write_through<F, E>(
        &mut self,
        page_size: u64,
        file: &mut Option<F>,
        open: impl FnOnce() -> Result<F, E>,
        go_on: impl FnMut() -> bool,
        mut write: impl FnMut(&F, u64, &[u8]) -> Result<(), E>,
        sync: impl FnOnce(&F) -> Result<(), E>,
        gone: impl Fn(&E) -> bool,
        closed: impl Fn(&E) -> bool,
    ) -> Result<(), E> {
        if self.is_empty() {
            return Ok(());
        }
        let through = match file.take() {
            Some(through) => through,
            None => open()?,
        };
        let result = self.write_and_sync(page_size, go_on, |at, bytes| write(&through, at, bytes), || sync(&through), &gone);
        if !result.as_ref().is_err_and(closed) {
            *file = Some(through);
        }
        result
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
        }, |_| false);
        assert_eq!(done, Err("sync"));
        assert_eq!(synced_after, Some(3), "the sync after the last write");
        let kept: Vec<(u64, u8)> = (0..w.len()).map(|i| (w.pages[i].at / PAGE, w.bytes(i)[0])).collect();
        assert_eq!(kept, vec![(3, 1), (1, 2), (3, 3)], "every page kept, in the order they came");
        assert_eq!(w.latest(3 * PAGE), Some(&page(3)[..]));
        // Then a round whose sync passes lets them go; a failed write is
        // not followed by a sync; nothing waiting asks for none.
        assert_eq!(w.write_and_sync(PAGE, || true, |_, _| Ok(()), || Ok::<(), &str>(()), |_| false), Ok(()));
        assert!(w.is_empty());
        let mut synced = false;
        w.push(PAGE, &page(4));
        assert_eq!(w.write_and_sync(PAGE, || true, |_, _| Err("gone"), || { synced = true; Ok(()) }, |_| false), Err("gone"));
        assert!(!synced, "no sync after a first write that failed: nothing was written");
        assert_eq!(w.len(), 1);
        w.keep(|_, _| false);
        assert_eq!(w.write_and_sync(PAGE, || true, |_, _| Ok::<(), &str>(()), || { synced = true; Ok(()) }, |_| false), Ok(()));
        assert!(!synced, "no sync when nothing was written");
        same_memory(&w, p, d, r);
    }

    /// A file service as swapd sees it (batch2-swap-fix-1): a write is
    /// answered before its commit, a sync commits what was written, and
    /// a file service that dies loses what it had not committed.
    #[derive(Default)]
    struct Service {
        committed: BTreeMap<u64, u8>,
        written: BTreeMap<u64, u8>,
    }

    impl Service {
        fn write(&mut self, at: u64, bytes: &[u8]) {
            for (k, b) in bytes.chunks(SIZE).enumerate() {
                assert!(b.iter().all(|&x| x == b[0]), "a page's bytes mixed");
                self.written.insert(at + k as u64 * PAGE, b[0]);
            }
        }

        fn sync(&mut self) {
            self.committed.append(&mut self.written);
        }

        fn dies(&mut self) {
            self.written.clear();
        }
    }

    /// Every place's latest bytes, waiting or committed: what a FILL
    /// would find after the file service died.
    fn after_a_death(w: &Waiting, service: &Service, places: &BTreeMap<u64, u8>) {
        for (&at, &n) in places {
            assert_eq!(w.latest(at).map(|b| b[0]).or(service.committed.get(&at).copied()), Some(n), "place {at} lost");
        }
    }

    #[test]
    fn a_write_that_fails_after_others_syncs_them_before_they_go() {
        // Runs of one page: 1 and 2 written, 5 refused, 9 never tried.
        // The sync passes: 1 and 2 committed and let go; 5 and 9 wait,
        // and the file service dying then loses nothing.
        let mut w = Waiting::new(8, SIZE, 1);
        let (p, d, r) = (w.pages.capacity(), w.data.capacity(), w.run.capacity());
        let places: BTreeMap<u64, u8> = [(5, 1), (1, 2), (9, 3), (2, 4)].into_iter().map(|(at, n)| (at * PAGE, n)).collect();
        for (&at, &n) in &places {
            w.push(at, &page(n));
        }
        let service = core::cell::RefCell::new(Service::default());
        let syncs = core::cell::Cell::new(0);
        let done = w.write_and_sync(
            PAGE,
            || true,
            |at, bytes| {
                if at == 5 * PAGE {
                    return Err("refused");
                }
                service.borrow_mut().write(at, bytes);
                Ok(())
            },
            || {
                assert_eq!(service.borrow().written.len(), 2, "the sync after both writes");
                syncs.set(syncs.get() + 1);
                service.borrow_mut().sync();
                Ok(())
            },
            |error| *error == "gone",
        );
        assert_eq!(done, Err("refused"), "the write's error, which swapd judges the disk by");
        assert_eq!(syncs.get(), 1);
        let left: Vec<u64> = w.pages.iter().map(|page| page.at / PAGE).collect();
        assert_eq!(left, vec![5, 9], "only what a sync covered let go");
        let mut service = service.into_inner();
        service.dies();
        after_a_death(&w, &service, &places);
        same_memory(&w, p, d, r);
    }

    #[test]
    fn a_write_that_fails_after_others_and_a_sync_that_fails_keep_the_round() {
        // As above, and the sync fails too (the file service gone): every
        // page of the round kept, the write's error returned; the file
        // service dying loses the uncommitted writes and no page.
        for sync_error in ["sync failed", "gone"] {
            let mut w = Waiting::new(8, SIZE, 1);
            let places: BTreeMap<u64, u8> = [(5, 1), (1, 2), (9, 3), (2, 4)].into_iter().map(|(at, n)| (at * PAGE, n)).collect();
            for (&at, &n) in &places {
                w.push(at, &page(n));
            }
            let service = core::cell::RefCell::new(Service::default());
            let done = w.write_and_sync(
                PAGE,
                || true,
                |at, bytes| {
                    if at == 5 * PAGE {
                        return Err("refused");
                    }
                    service.borrow_mut().write(at, bytes);
                    Ok(())
                },
                || Err(sync_error),
                |error| *error == "gone",
            );
            assert_eq!(done, Err("refused"));
            let kept: Vec<(u64, u8)> = (0..w.len()).map(|i| (w.pages[i].at / PAGE, w.bytes(i)[0])).collect();
            assert_eq!(kept, vec![(1, 2), (2, 4), (5, 1), (9, 3)], "every page kept, in the order they came");
            let mut service = service.into_inner();
            service.dies();
            assert!(service.committed.is_empty());
            after_a_death(&w, &service, &places);
            // The next round, with a file service that works, writes and
            // commits them all.
            let mut fresh = Service::default();
            let fresh_cell = core::cell::RefCell::new(&mut fresh);
            assert_eq!(w.write_and_sync(PAGE, || true, |at, b| { fresh_cell.borrow_mut().write(at, b); Ok::<(), &str>(()) }, || { fresh_cell.borrow_mut().sync(); Ok(()) }, |_| false), Ok(()));
            assert!(w.is_empty());
            fresh.dies();
            after_a_death(&w, &fresh, &places);
        }
    }

    #[test]
    fn a_write_the_file_service_died_at_keeps_the_round_unsynced() {
        // 1 and 2 written to a service that then dies, uncommitted; the
        // write of 5 finds it gone. A sync now would reach the next
        // service, which never had 1 and 2, and succeed: none is asked,
        // and every page of the round stays.
        let mut w = Waiting::new(8, SIZE, 1);
        let places: BTreeMap<u64, u8> = [(5, 1), (1, 2), (9, 3), (2, 4)].into_iter().map(|(at, n)| (at * PAGE, n)).collect();
        for (&at, &n) in &places {
            w.push(at, &page(n));
        }
        let service = core::cell::RefCell::new(Service::default());
        let mut synced = false;
        let done = w.write_and_sync(
            PAGE,
            || true,
            |at, bytes| {
                if at == 5 * PAGE {
                    service.borrow_mut().dies();
                    return Err("gone");
                }
                service.borrow_mut().write(at, bytes);
                Ok(())
            },
            || {
                synced = true;
                Ok(())
            },
            |error| *error == "gone",
        );
        assert_eq!(done, Err("gone"));
        assert!(!synced, "no sync after the service was gone");
        assert_eq!(w.len(), 4, "every page of the round kept");
        after_a_death(&w, &service.into_inner(), &places);
    }

    /// Random pushes, drops and rounds through `write_and_sync` against
    /// a file service whose writes and syncs fail now and then and which
    /// dies now and then, losing what it had not committed: no place's
    /// latest bytes are ever lost, nor memory taken (batch2-swap-fix-1).
    #[test]
    fn against_a_dying_file_service_no_page_is_lost() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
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
            let mut service = Service::default();
            let mut model: BTreeMap<u64, u8> = BTreeMap::new();
            let mut stamp = 0u8;
            for _ in 0..200 {
                match next(5) {
                    0 | 1 if w.len() < most => {
                        let at = next(12) * PAGE;
                        stamp = stamp.wrapping_add(1);
                        w.push(at, &page(stamp));
                        model.insert(at, stamp);
                    }
                    2 => {
                        let at = next(12) * PAGE;
                        w.keep(|_, page| page.at != at);
                        service.committed.remove(&at);
                        service.written.remove(&at);
                        model.remove(&at);
                    }
                    3 => service.dies(),
                    _ => {
                        // A write refused by a service that answered,
                        // or one the service died at (`gone`: the
                        // service's uncommitted writes lost with it).
                        let fail_at = if next(3) == 0 { 1 + next(4) } else { u64::MAX };
                        let dies = next(2) == 0;
                        let sync_fails = next(3) == 0;
                        let mut runs = next(5) as usize;
                        let go_on = move || {
                            runs = runs.wrapping_sub(1);
                            runs != usize::MAX
                        };
                        let cell = core::cell::RefCell::new(&mut service);
                        let mut n = 0;
                        let _ = w.write_and_sync(
                            PAGE,
                            go_on,
                            |at, bytes| {
                                n += 1;
                                if n == fail_at && dies {
                                    cell.borrow_mut().dies();
                                    return Err("gone");
                                }
                                if n == fail_at {
                                    return Err("refused");
                                }
                                cell.borrow_mut().write(at, bytes);
                                Ok(())
                            },
                            || {
                                if sync_fails {
                                    return Err("sync");
                                }
                                cell.borrow_mut().sync();
                                Ok(())
                            },
                            |error| *error == "gone",
                        );
                    }
                }
                // Whenever the file service dies, nothing is lost.
                let mut dead = Service { committed: service.committed.clone(), written: BTreeMap::new() };
                dead.dies();
                after_a_death(&w, &dead, &model);
                same_memory(&w, p, d, r);
            }
        }
    }

    /// The errors of a file service reached through an open file
    /// (swap-restart-1): gone (the channel closed, or no answer), busy (a
    /// service starting), a disk error (or the error owed).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Fault {
        Gone,
        /// No answer in time: gone for the round, the file kept.
        Late,
        Busy,
        Disk,
    }

    /// How a file service restarts in the model.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Restart {
        /// Died holding: what it answered and had not committed is lost;
        /// the open files kept in init's hold are served again by the
        /// next one and each owed an error at its next sync - every one,
        /// whether it had lost a write or not, as the mark says.
        Kept,
        /// As `Kept`, but the open files were not in the hold (young, or
        /// a keep owed): their channels closed with the old one.
        Closed,
        /// Its intent log made again all it answered: nothing lost,
        /// nothing owed.
        Replayed,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Open {
        Live,
        Owed,
        Closed,
    }

    /// File services one after another, as swapd meets them through its
    /// open file: each answers writes before committing them; a restart
    /// (`Restart`) loses what was not committed, and keeps or closes
    /// every open file; the next answers its first `busy` requests Busy
    /// while it starts. `at` restarts it before the request of that
    /// number (counting every open, write and sync from 1).
    #[derive(Default)]
    struct Services {
        committed: BTreeMap<u64, u8>,
        written: BTreeMap<u64, u8>,
        files: Vec<Open>,
        busy: u32,
        calls: usize,
        at: Option<(usize, Restart, u32)>,
        /// Refuse the request of this number as a disk error.
        refuse: Option<usize>,
        /// The request of this number not answered in time: a write done
        /// all the same (served late), a sync not.
        late: Option<usize>,
    }

    impl Services {
        fn restart(&mut self, how: Restart, busy: u32) {
            if how == Restart::Replayed {
                self.committed.append(&mut self.written);
            }
            self.written.clear();
            for file in self.files.iter_mut() {
                *file = match (how, *file) {
                    (_, Open::Closed) | (Restart::Closed, _) => Open::Closed,
                    (Restart::Kept, _) => Open::Owed,
                    (_, kept) => kept,
                };
            }
            self.busy = busy;
        }

        /// The next request: a restart before it if one is due here, then
        /// Busy while the service starts, or a disk error if asked.
        fn request(&mut self) -> Result<(), Fault> {
            self.calls += 1;
            if let Some((at, how, busy)) = self.at {
                if at == self.calls {
                    self.restart(how, busy);
                }
            }
            if self.refuse == Some(self.calls) {
                return Err(Fault::Disk);
            }
            if self.busy > 0 {
                self.busy -= 1;
                return Err(Fault::Busy);
            }
            Ok(())
        }

        /// A request on open file `file`: gone if its channel is closed,
        /// before or by a restart now.
        fn on(&mut self, file: usize) -> Result<(), Fault> {
            let answer = self.request();
            if self.files[file] == Open::Closed {
                return Err(Fault::Gone);
            }
            answer
        }

        fn open(&mut self) -> Result<usize, Fault> {
            self.request()?;
            self.files.push(Open::Live);
            Ok(self.files.len() - 1)
        }

        fn write(&mut self, file: usize, at: u64, bytes: &[u8]) -> Result<(), Fault> {
            self.on(file)?;
            for (k, b) in bytes.chunks(SIZE).enumerate() {
                assert!(b.iter().all(|&x| x == b[0]), "a page's bytes mixed");
                self.written.insert(at + k as u64 * PAGE, b[0]);
            }
            if self.late == Some(self.calls) {
                return Err(Fault::Late);
            }
            Ok(())
        }

        fn sync(&mut self, file: usize) -> Result<(), Fault> {
            self.on(file)?;
            if self.late == Some(self.calls) {
                return Err(Fault::Late);
            }
            match self.files[file] {
                Open::Closed => unreachable!("answered on a closed file"),
                Open::Owed => {
                    self.files[file] = Open::Live;
                    Err(Fault::Disk)
                }
                Open::Live => {
                    self.committed.append(&mut self.written);
                    Ok(())
                }
            }
        }

        /// What a FILL would find if the service died now: each place's
        /// latest bytes waiting, or committed.
        fn holds_every_page(&self, w: &Waiting, places: &BTreeMap<u64, u8>) {
            for (&at, &n) in places {
                assert_eq!(w.latest(at).map(|b| b[0]).or(self.committed.get(&at).copied()), Some(n), "place {at} lost");
            }
        }
    }

    /// One round through `write_through`, against `services`.
    fn round_through(w: &mut Waiting, file: &mut Option<usize>, services: &mut Services, go_on: impl FnMut() -> bool) -> Result<(), Fault> {
        let cell = core::cell::RefCell::new(services);
        w.write_through(
            PAGE,
            file,
            || cell.borrow_mut().open(),
            go_on,
            |&f, at, bytes| cell.borrow_mut().write(f, at, bytes),
            |&f| cell.borrow_mut().sync(f),
            |error| matches!(error, Fault::Gone | Fault::Late),
            |error| *error == Fault::Gone,
        )
    }

    fn places_of(pairs: &[(u64, u8)]) -> BTreeMap<u64, u8> {
        pairs.iter().map(|&(at, n)| (at * PAGE, n)).collect()
    }

    /// A restart before each request of a round - each kind, with and
    /// without Busy after it - then rounds with no fault until nothing
    /// waits: after every round, no place's latest bytes are lost, and at
    /// the end the file holds them all (swap-restart-1).
    #[test]
    fn a_restart_at_any_point_of_a_round_loses_no_page() {
        let pairs = [(1, 1), (2, 2), (5, 3), (7, 4), (2, 5), (9, 6)];
        let places = places_of(&pairs);
        let mut cases = 0;
        for run in [1, 2] {
            for how in [Restart::Kept, Restart::Closed, Restart::Replayed] {
                for busy in [0, 1, 3] {
                    // Requests in a faultless round: an open, the writes,
                    // a sync - at most 8 here; one past them restarts
                    // between rounds.
                    for (at, cut) in (1..=9).flat_map(|at| [(at, usize::MAX), (at, 1), (at, 2)]) {
                        let mut w = Waiting::new(8, SIZE, run);
                        for &(p, n) in &pairs {
                            w.push(p * PAGE, &page(n));
                        }
                        let mut services = Services { at: Some((at, how, busy)), ..Services::default() };
                        let mut file = None;
                        let mut rounds = 0;
                        // The first round cut after `cut` writes (none:
                        // all), as `go_on` cuts swapd's.
                        let mut first = true;
                        while !w.is_empty() {
                            let mut left = if first { cut } else { usize::MAX };
                            first = false;
                            let _ = round_through(&mut w, &mut file, &mut services, move || {
                                left = left.wrapping_sub(1);
                                left != usize::MAX
                            });
                            services.holds_every_page(&w, &places);
                            rounds += 1;
                            assert!(rounds < 12, "never written: {how:?} at {at}, busy {busy}, cut {cut}");
                        }
                        // And a death after the last round loses nothing.
                        services.restart(Restart::Closed, 0);
                        services.holds_every_page(&w, &places);
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 2 * 3 * 3 * 9 * 3, "every case run");
    }

    /// The model catches the hole this branch closes: the same rounds by
    /// path, every request to whichever service is there and no error
    /// owed, lose pages when the service dies holding.
    #[test]
    fn by_path_the_model_loses_pages_across_a_restart() {
        let pairs = [(1, 1), (2, 2), (5, 3), (7, 4)];
        let places = places_of(&pairs);
        let mut lost = 0;
        for at in 1..=5 {
            let mut w = Waiting::new(8, SIZE, 1);
            for &(p, n) in &pairs {
                w.push(p * PAGE, &page(n));
            }
            let mut services = Services { at: Some((at, Restart::Kept, 0)), ..Services::default() };
            services.files.push(Open::Live);
            let cell = core::cell::RefCell::new(&mut services);
            let _ = w.write_and_sync(
                PAGE,
                || true,
                |at, bytes| {
                    let mut s = cell.borrow_mut();
                    s.files[0] = Open::Live;
                    s.write(0, at, bytes)
                },
                || {
                    let mut s = cell.borrow_mut();
                    s.request()?;
                    s.files[0] = Open::Live;
                    let s = &mut *s;
                    s.committed.append(&mut s.written);
                    Ok(())
                },
                |error| *error == Fault::Gone,
            );
            if places.iter().any(|(&p, &n)| w.latest(p).map(|b| b[0]).or(services.committed.get(&p).copied()) != Some(n)) {
                lost += 1;
            }
        }
        assert!(lost > 0, "the model would not have shown the hole");
    }

    #[test]
    fn a_round_keeps_its_file_and_lets_it_go_only_when_gone() {
        let mut w = Waiting::new(8, SIZE, 1);
        let mut services = Services::default();
        let mut file = None;
        // Nothing waiting: nothing opened.
        assert_eq!(round_through(&mut w, &mut file, &mut services, || true), Ok(()));
        assert_eq!((file, services.calls), (None, 0));
        // Opened once, kept for the next round.
        w.push(PAGE, &page(1));
        assert_eq!(round_through(&mut w, &mut file, &mut services, || true), Ok(()));
        assert_eq!(file, Some(0));
        w.push(2 * PAGE, &page(2));
        assert_eq!(round_through(&mut w, &mut file, &mut services, || true), Ok(()));
        assert_eq!((file, services.files.len()), (Some(0), 1), "the same file");
        // An open refused: the round's error, nothing written or kept.
        let mut fresh = Services { busy: 1, ..Services::default() };
        let mut none = None;
        w.push(3 * PAGE, &page(3));
        assert_eq!(round_through(&mut w, &mut none, &mut fresh, || true), Err(Fault::Busy));
        assert_eq!((none, w.len(), fresh.written.len()), (None, 1, 0));
        // A refusal (busy, a disk error, the error owed) keeps the file.
        let mut owed = Services::default();
        let mut file = None;
        assert_eq!(round_through(&mut w, &mut file, &mut owed, || true), Ok(()));
        w.push(4 * PAGE, &page(4));
        owed.restart(Restart::Kept, 0);
        owed.written.insert(99, 9);
        owed.restart(Restart::Kept, 0);
        assert_eq!(round_through(&mut w, &mut file, &mut owed, || true), Err(Fault::Disk), "the error owed, at the sync");
        assert_eq!((file, w.len()), (Some(0), 1), "the file kept, the page waits");
        assert_eq!(round_through(&mut w, &mut file, &mut owed, || true), Ok(()), "told once");
        assert!(w.is_empty());
        // No answer in time, at a write or the sync: the round kept, the
        // file too (it is not known to be gone).
        for late in [1, 2] {
            w.push(6 * PAGE, &page(6));
            assert_eq!(round_through(&mut w, &mut file, &mut owed, || true), Ok(()));
            let before = file.expect("a file kept");
            w.push(6 * PAGE, &page(7));
            owed.late = Some(owed.calls + late);
            assert_eq!(round_through(&mut w, &mut file, &mut owed, || true), Err(Fault::Late));
            assert_eq!((file, w.len()), (Some(before), 1), "kept; the page waits");
            owed.late = None;
            assert_eq!(round_through(&mut w, &mut file, &mut owed, || true), Ok(()));
            assert_eq!(owed.committed.get(&(6 * PAGE)), Some(&7));
        }
        // Gone at a write, or at the sync: let go, and the next round
        // opens another.
        for at_sync in [false, true] {
            w.push(5 * PAGE, &page(5));
            owed.restart(Restart::Closed, 0);
            if at_sync {
                // Closed after the write was answered.
                owed.at = Some((owed.calls + 2, Restart::Closed, 0));
                file = Some(owed.files.len());
                owed.files.push(Open::Live);
            }
            assert_eq!(round_through(&mut w, &mut file, &mut owed, || true), Err(Fault::Gone));
            assert_eq!((file, w.len()), (None, 1), "let go; the page waits");
            owed.at = None;
            assert_eq!(round_through(&mut w, &mut file, &mut owed, || true), Ok(()));
            assert_eq!(file, Some(owed.files.len() - 1), "a new one");
            assert!(w.is_empty());
        }
    }

    /// Random pushes, drops, restarts of every kind at random requests,
    /// and refusals, through `write_through`: no place's latest bytes are
    /// ever lost, nor memory taken (swap-restart-1).
    #[test]
    fn against_restarting_file_services_no_page_is_lost() {
        let mut seed = 0x51f1_5ee5_d00d_cafeu64;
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
            let mut services = Services::default();
            let mut file = None;
            let mut model: BTreeMap<u64, u8> = BTreeMap::new();
            let mut stamp = 0u8;
            for _ in 0..200 {
                match next(6) {
                    0 | 1 if w.len() < most => {
                        let at = next(12) * PAGE;
                        stamp = stamp.wrapping_add(1);
                        w.push(at, &page(stamp));
                        model.insert(at, stamp);
                    }
                    2 => {
                        let at = next(12) * PAGE;
                        w.keep(|_, page| page.at != at);
                        services.committed.remove(&at);
                        services.written.remove(&at);
                        model.remove(&at);
                    }
                    3 => {
                        let how = [Restart::Kept, Restart::Closed, Restart::Replayed][next(3) as usize];
                        services.restart(how, next(3) as u32);
                    }
                    _ => {
                        let how = [Restart::Kept, Restart::Closed, Restart::Replayed][next(3) as usize];
                        services.at = (next(2) == 0).then(|| (services.calls + 1 + next(6) as usize, how, next(3) as u32));
                        services.refuse = (next(4) == 0).then(|| services.calls + 1 + next(6) as usize);
                        services.late = (next(4) == 0).then(|| services.calls + 1 + next(6) as usize);
                        let mut runs = next(5) as usize;
                        let go_on = move || {
                            runs = runs.wrapping_sub(1);
                            runs != usize::MAX
                        };
                        let _ = round_through(&mut w, &mut file, &mut services, go_on);
                        services.at = None;
                        services.refuse = None;
                        services.late = None;
                    }
                }
                services.holds_every_page(&w, &model);
                same_memory(&w, p, d, r);
            }
            // With no more faults, everything is written in the end.
            services.busy = 0;
            for _ in 0..4 {
                let _ = round_through(&mut w, &mut file, &mut services, || true);
            }
            assert!(w.is_empty(), "left waiting with a working service");
            services.restart(Restart::Closed, 0);
            assert_eq!(services.committed.iter().filter(|(at, _)| model.contains_key(at)).count(), model.len());
            services.holds_every_page(&w, &model);
        }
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
