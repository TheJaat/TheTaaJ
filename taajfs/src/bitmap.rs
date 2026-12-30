//! Which blocks are in use: a bit a block, in pages that copies share.
//!
//! The bits are laid out as the free map on the disk lays them out (bit
//! n % 8 of byte n / 8, see `format::MAP_MAGIC8`), and cut where version
//! 8's is cut: page 0 is what the map's index block holds, page c its
//! chunk c. So the page in use, the one the last commit left, and the
//! block written to the disk are one piece of memory for as long as they
//! are the same.
//!
//! That is what keeps a commit's work to what it changed (big-mount-1).
//! Each commit works out the map as it will be beside the one that is,
//! and writes the chunks that differ. With all the bits in one `Vec`, it
//! copied and compared the whole map several times: 12 ms a commit on a
//! volume of 512 GiB, 86 ms on one of 2 TiB. A copy is now a pointer a
//! page, and pages that are the same memory need no comparing.

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
// (Shared by readers of the volume: a Cell they may hold `&` of, J78.)
use crate::sync::SyncCell as Cell;

use crate::format::{empty_block, Block, BLOCK_SIZE, INLINE8_BITS};

/// Bytes of bits in page 0; every other page is a whole block.
const FIRST: usize = INLINE8_BITS / 8;

/// A block number (or count) as an index of a `Bitmap`: one past what
/// `usize` holds is `usize::MAX`, past the end of any map - `get` says
/// None, `set` changes nothing - never a wrapped index.
pub(crate) fn index(number: u64) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

#[derive(Debug, Clone)]
pub(crate) struct Bitmap {
    pages: Vec<Arc<Block>>,
    /// The page with nothing in use: one piece of memory for every such
    /// page, as most are on a big volume.
    blank: Arc<Block>,
    /// How many blocks: bits. Those past it are always 0.
    len: usize,
    /// Every block below it is in use. Where a search from the start
    /// begins: the first free block of a half-full terabyte is 16 MiB of
    /// bits away, and every block given out was searched for from there.
    full_below: Cell<usize>,
    /// What searches for stretches learned (j115-files-1, `free_run`): a few
    /// (from, want, mark), each saying that no stretch of `want` free
    /// blocks starts at or past `from` and below `mark`. A commit's
    /// stretch (META_RUN, always from the start of the data) passed the
    /// same short holes again at every commit, up to RUN_TRIES of them:
    /// a third of a small file's commit on the CPU at 10000 files.
    runs: Cell<[RunMark; RUN_MARKS]>,
    /// The slot of `runs` the next new search takes.
    next_mark: Cell<usize>,
}

/// One search's lesson (`Bitmap::runs`); `want` 0: none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RunMark {
    from: usize,
    want: usize,
    mark: usize,
}

/// How many searches' lessons are kept: a commit's stretch, a file's
/// data from the start, and a file's data from where it ends.
const RUN_MARKS: usize = 4;

impl PartialEq for Bitmap {
    fn eq(&self, other: &Bitmap) -> bool {
        self.len == other.len && self.pages.iter().zip(&other.pages).all(|(a, b)| same(a, b))
    }
}

impl Eq for Bitmap {}

/// Whether two pages hold the same bits: at once if they are one.
pub(crate) fn same(a: &Arc<Block>, b: &Arc<Block>) -> bool {
    Arc::ptr_eq(a, b) || **a == **b
}

/// The page of byte `at`, and where in it.
const fn place(at: usize) -> (usize, usize) {
    if at < FIRST { (0, at) } else { (1 + (at - FIRST) / BLOCK_SIZE, (at - FIRST) % BLOCK_SIZE) }
}

/// The first byte of page `page`.
const fn start(page: usize) -> usize {
    if page == 0 { 0 } else { FIRST + (page - 1) * BLOCK_SIZE }
}

impl Bitmap {
    /// Every block free.
    pub(crate) fn new(len: usize) -> Bitmap {
        let pages = 1 + len.div_ceil(8).saturating_sub(FIRST).div_ceil(BLOCK_SIZE);
        let blank = Arc::new(empty_block());
        Bitmap { pages: vec![blank.clone(); pages], blank, len, full_below: Cell::new(0), runs: Cell::new([RunMark::default(); RUN_MARKS]), next_mark: Cell::new(0) }
    }

    /// Whether block `n` is in use; None past the end.
    pub(crate) fn get(&self, n: usize) -> Option<bool> {
        let (page, at) = place(n / 8);
        (n < self.len).then(|| self.pages[page][at] & (1 << (n % 8)) != 0)
    }

    /// Marks block `n` used or free; whether that changed it (never past
    /// the end).
    pub(crate) fn set(&mut self, n: usize, value: bool) -> bool {
        if self.get(n) != Some(!value) {
            return false;
        }
        let (page, at) = place(n / 8);
        Arc::make_mut(&mut self.pages[page])[at] ^= 1 << (n % 8);
        if !value {
            self.full_below.set(self.full_below.get().min(n));
            self.freed(n);
        }
        true
    }

    /// Block `n` is free now (`set`): a lesson may no longer pass the
    /// stretch of free blocks it joined, if that is now long enough.
    /// Only starts in that stretch changed; the longest of them, from
    /// its first block (or the lesson's `from`), is looked at - `want`
    /// blocks at most either way - and the mark goes back to that start
    /// if it is `want` long. Else the lesson holds as it was.
    fn freed(&self, n: usize) {
        let mut runs = self.runs.get();
        // Only a lesson whose `from` is at or below `n`, and whose mark is
        // past `n + 1 - want`, can pass a start that now leads to `want`.
        for run in runs.iter_mut().filter(|run| run.want > 0 && n >= run.from && n + 1 < run.mark + run.want) {
            // Back to the stretch's first block, or `from`, at most
            // `want - 1` blocks: if it began further back, it was `want`
            // long before `n` was freed, so it starts at or past the
            // mark (the lesson held), and `first` stops at the mark or
            // past it - nothing to change.
            let floor = (n + 1).saturating_sub(run.want).max(run.from);
            let mut first = n;
            while first > floor && self.get(first - 1) == Some(false) {
                first -= 1;
            }
            if first >= run.mark {
                continue;
            }
            let end = self.first_used_in(first, first + run.want).unwrap_or((first + run.want).min(self.len));
            if end - first >= run.want {
                run.mark = first;
            }
        }
        self.runs.set(runs);
    }

    /// Every lesson forgotten: bits changed wholesale (`set_page`).
    fn forget_runs(&self) {
        self.runs.set([RunMark::default(); RUN_MARKS]);
    }

    /// The lowest free block from `from` on.
    pub(crate) fn first_free(&self, from: usize) -> Option<usize> {
        let full = self.full_below.get();
        let found = self.search(from.max(full));
        if from <= full {
            // Nothing free before it, so nothing below what was found.
            self.full_below.set(found.unwrap_or(self.len));
        }
        found
    }

    /// The same, looking at every bit from `from`: whole bytes of used
    /// blocks are passed over eight at a time.
    fn search(&self, from: usize) -> Option<usize> {
        if from >= self.len {
            return None;
        }
        // The byte `from` is in, the blocks before it taken for used.
        let (mut page, mut at) = place(from / 8);
        let mut before = (1u8 << (from % 8)) - 1;
        while page < self.pages.len() {
            let bytes = if page == 0 { FIRST } else { BLOCK_SIZE };
            let found = self.pages[page][at..bytes].iter().position(|&byte| {
                let used = byte | core::mem::take(&mut before);
                used != 0xFF
            });
            if let Some(n) = found {
                let byte = start(page) + at + n;
                let low = if byte == from / 8 { (1u8 << (from % 8)) - 1 } else { 0 };
                let block = byte * 8 + (self.pages[page][at + n] | low).trailing_ones() as usize;
                return (block < self.len).then_some(block);
            }
            (page, at) = (page + 1, 0);
        }
        None
    }

    /// The first block in use from `from` up to `to` (not included);
    /// None if every one is free. It looks at no more than those blocks'
    /// bits, so asking about a short stretch of a vast empty volume is
    /// cheap (alloc-runs-1).
    pub(crate) fn first_used_in(&self, from: usize, to: usize) -> Option<usize> {
        let to = to.min(self.len);
        let mut n = from;
        while n < to {
            let (page, at) = place(n / 8);
            // The byte's bits from `n` on.
            let byte = self.pages[page][at] & !((1u8 << (n % 8)) - 1);
            if byte != 0 {
                let block = (n / 8) * 8 + byte.trailing_zeros() as usize;
                return (block < to).then_some(block);
            }
            n = (n / 8 + 1) * 8;
        }
        None
    }

    /// A stretch of free blocks for a file's data (alloc-runs-1): the
    /// first of `want` free blocks in a row from `from`, below `below` -
    /// as (its first block, `want`). Each stretch of free blocks met on
    /// the way is looked at, at most `tries` of them; if none is long
    /// enough, the longest of those (shorter than `want`). None if
    /// nothing is free there.
    ///
    /// j115-files-1: what a search from `from` for `want` passed is kept
    /// (`runs`): every stretch it found shorter than `want` and ended by
    /// a block in use - not by `below`, which another search may set
    /// further on. The next search from the same place for as many starts
    /// where that one stopped. It finds what the search from `from`
    /// would have: the stretches passed are shorter than asked, and none
    /// grew since (a block freed takes the mark back, `freed`). Only if
    /// none long enough is found within `tries` may the answer differ:
    /// a stretch long enough past the full search's `tries`, or the
    /// longest of the shorter ones from the mark on (from `from` again
    /// if there are none past the mark) - which block, never anything
    /// else.
    pub(crate) fn free_run(&self, from: usize, below: usize, want: usize, tries: usize) -> Option<(usize, usize)> {
        let below = below.min(self.len);
        let mut runs = self.runs.get();
        let slot = runs.iter().position(|run| run.want == want && run.from == from && want > 0);
        let skipped = slot.map_or(from, |slot| runs[slot].mark.max(from));
        let (found, best, passed) = self.scan(skipped, below, want, tries);
        if want > 0 {
            let slot = slot.unwrap_or_else(|| {
                let next = self.next_mark.get();
                self.next_mark.set((next + 1) % RUN_MARKS);
                next
            });
            runs[slot] = RunMark { from, want, mark: passed };
            self.runs.set(runs);
        }
        match (found, best) {
            (Some(found), _) => Some(found),
            (None, Some(best)) => Some(best),
            // Nothing free past the mark: the shorter stretches it passed
            // are all there is, as a full search finds them.
            (None, None) if skipped > from => {
                let (_, best, _) = self.scan(from, below, want, tries);
                best
            }
            (None, None) => None,
        }
    }

    /// `free_run`'s walk from `at`: the first stretch of `want` (and so
    /// where everything passed ends), else the longest seen and how far
    /// the walk can be skipped - past every stretch it saw that was
    /// shorter than `want` and ended by a block in use, not by `below`
    /// (it may be longer past it, for another search).
    fn scan(&self, at: usize, below: usize, want: usize, tries: usize) -> (Option<(usize, usize)>, Option<(usize, usize)>, usize) {
        let mut best: Option<(usize, usize)> = None;
        let (mut at, mut passed) = (at, at);
        for _ in 0..tries {
            let Some(start) = self.first_free(at).filter(|&start| start < below) else { break };
            let limit = start.saturating_add(want).min(below);
            let used = self.first_used_in(start, limit);
            let end = used.unwrap_or(limit);
            if end - start >= want {
                return (Some((start, want)), best, start);
            }
            if best.is_none_or(|(_, longest)| end - start > longest) {
                best = Some((start, end - start));
            }
            if used.is_none() {
                break;
            }
            (passed, at) = (end, end);
        }
        (None, best, passed)
    }

    /// The same bits for a volume of `len` blocks: those past the old
    /// end free, those past the new one gone.
    pub(crate) fn resized(&self, len: usize) -> Bitmap {
        let mut bitmap = Bitmap::new(len);
        for (mine, old) in bitmap.pages.iter_mut().zip(&self.pages) {
            *mine = old.clone();
        }
        // What a page held past the new end.
        let (page, at) = place(len / 8);
        if let Some(last) = bitmap.pages.get_mut(page) {
            let last = Arc::make_mut(last);
            last[at] &= (1u8 << (len % 8)) - 1;
            last[at + 1..].fill(0);
        }
        bitmap.full_below.set(self.full_below.get().min(self.len).min(len));
        bitmap
    }

    /// How many blocks are in use.
    pub(crate) fn count(&self) -> u64 {
        self.pages.iter().flat_map(|page| page.iter()).map(|b| u64::from(b.count_ones())).sum()
    }

    /// Page `page`: version 8's chunk `page` of the map, to be kept or
    /// written (and, page 0, the bits of its index block).
    pub(crate) fn page(&self, page: usize) -> &Arc<Block> {
        &self.pages[page]
    }

    /// Page `page` as a chunk read from the disk holds it, whatever it
    /// held; Err, and as it was, if a block past the end is marked.
    pub(crate) fn set_page(&mut self, page: usize, bits: Arc<Block>) -> core::result::Result<(), ()> {
        if self.marks_past_end(start(page), &bits[..if page == 0 { FIRST } else { BLOCK_SIZE }]) {
            return Err(());
        }
        self.pages[page] = if same(&bits, &self.blank) { self.blank.clone() } else { bits };
        self.full_below.set(0);
        self.forget_runs();
        Ok(())
    }

    /// Whether `bits`, the bytes from `first` on, mark a block past the
    /// end.
    fn marks_past_end(&self, first: usize, bits: &[u8]) -> bool {
        let whole = self.len / 8;
        let past = bits.iter().enumerate().skip(whole.saturating_sub(first));
        past.into_iter().any(|(i, &byte)| {
            let inside = if first + i == whole { (1u8 << (self.len % 8)) - 1 } else { 0 };
            byte & !inside != 0
        })
    }

    /// The bits of `count` blocks from `first` on (whole bytes both),
    /// into `out`: 1 if in use, 0 past the end. For the map's layout
    /// before version 8's, whose chunks are not pages.
    pub(crate) fn bits_of(&self, (first, count): (usize, usize), out: &mut [u8]) {
        debug_assert!(first % 8 == 0 && count % 8 == 0);
        out.fill(0);
        for (i, byte) in out[..count / 8].iter_mut().enumerate() {
            let (page, at) = place(first / 8 + i);
            *byte = self.pages.get(page).map_or(0, |page| page[at]);
        }
    }

    /// Marks used the blocks whose bits in a chunk are 1. Err if one is
    /// past the end of the volume.
    pub(crate) fn read_bits(&mut self, (first, count): (usize, usize), bits: &[u8]) -> core::result::Result<(), ()> {
        debug_assert!(first % 8 == 0 && count % 8 == 0);
        let bits = &bits[..count / 8];
        if self.marks_past_end(first / 8, bits) {
            return Err(());
        }
        for (i, &byte) in bits.iter().enumerate().filter(|(_, &b)| b != 0) {
            let (page, at) = place(first / 8 + i);
            Arc::make_mut(&mut self.pages[page])[at] |= byte;
        }
        Ok(())
    }

    /// Marks used what `other` has in use, as far as this one reaches.
    pub(crate) fn add(&mut self, other: &Bitmap) {
        let len = self.len;
        for (page, theirs) in other.pages.iter().enumerate().take(self.pages.len()) {
            if Arc::ptr_eq(&self.pages[page], theirs) {
                continue;
            }
            let mine = Arc::make_mut(&mut self.pages[page]);
            for (at, (mine, theirs)) in mine.iter_mut().zip(theirs.iter()).enumerate() {
                let first = (start(page) + at) * 8;
                let inside = if first + 8 <= len { 0xFF } else { (1u16 << len.saturating_sub(first)).wrapping_sub(1) as u8 };
                *mine |= theirs & inside;
            }
        }
    }

    /// The blocks in use in `before` and free here, in order.
    pub(crate) fn freed_since(&self, before: &Bitmap) -> Vec<u64> {
        let mut freed = Vec::new();
        for (page, (old, new)) in before.pages.iter().zip(&self.pages).enumerate() {
            if Arc::ptr_eq(old, new) {
                continue;
            }
            for (at, (&old, &new)) in old.iter().zip(new.iter()).enumerate() {
                let gone = old & !new;
                for bit in (0..8).filter(|bit| gone & (1 << bit) != 0) {
                    freed.push(((start(page) + at) * 8 + bit) as u64);
                }
            }
        }
        freed
    }

    /// Whether every block in use here is in use in `other`.
    #[cfg(test)]
    pub(crate) fn within(&self, other: &Bitmap) -> bool {
        self.pages.iter().zip(&other.pages).all(|(a, b)| a.iter().zip(b.iter()).all(|(a, b)| a & !b == 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every number of blocks at which something ends: a byte, page 0, a
    /// page after it - and one either side.
    fn ends() -> Vec<usize> {
        let edges = [8, INLINE8_BITS, INLINE8_BITS + BLOCK_SIZE * 8, INLINE8_BITS + 2 * BLOCK_SIZE * 8];
        edges.into_iter().flat_map(|e| [e - 1, e, e + 1, e + 9]).collect()
    }

    /// Numbers from a seed (xorshift): the same on every run.
    fn random(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        (*state >> 11) as usize
    }

    #[test]
    fn a_free_run_is_the_first_long_enough_or_the_longest_seen() {
        // Against a model, at random: across byte and page edges.
        let len = INLINE8_BITS + 2 * BLOCK_SIZE * 8 + 77;
        let mut state = 0x5eed_u64;
        for round in 0..300 {
            let mut map = Bitmap::new(len);
            let mut model = vec![false; len];
            // Used blocks in clumps, so free stretches of every length.
            let density = 1 + random(&mut state) % 60;
            let mut n = 0;
            while n < len {
                if random(&mut state) % 100 < density {
                    let clump = 1 + random(&mut state) % 40;
                    for m in n..(n + clump).min(len) {
                        map.set(m, true);
                        model[m] = true;
                    }
                    n += clump;
                } else {
                    n += 1 + random(&mut state) % 30;
                }
            }
            for _ in 0..20 {
                let from = random(&mut state) % len;
                let to = from + random(&mut state) % 600;
                let expected = (from..to.min(len)).find(|&m| model[m]);
                assert_eq!(map.first_used_in(from, to), expected, "round {round}: used in {from}..{to}");
                let below = from + random(&mut state) % (len + 50 - from);
                let want = 1 + random(&mut state) % 300;
                let tries = 1 + random(&mut state) % 8;
                // The model: the free stretches from `from`, cut at
                // `below` and at `want`, the first `tries` of them.
                let below_ = below.min(len);
                let mut seen = Vec::new();
                let mut m = from;
                while seen.len() < tries && m < below_ {
                    if model[m] {
                        m += 1;
                        continue;
                    }
                    let start = m;
                    while m < below_ && !model[m] && m - start < want {
                        m += 1;
                    }
                    seen.push((start, m - start));
                    if m - start >= want {
                        break;
                    }
                }
                let expected = match seen.iter().find(|&&(_, l)| l >= want) {
                    Some(&found) => Some(found),
                    None => seen.iter().copied().fold(None, |best: Option<(usize, usize)>, run| match best {
                        Some(b) if b.1 >= run.1 => Some(b),
                        _ => Some(run),
                    }),
                };
                assert_eq!(map.free_run(from, below, want, tries), expected, "round {round}: from {from} below {below} want {want} tries {tries}");
            }
        }
        // A vast empty map: the first stretch at once, its bits only.
        let map = Bitmap::new(1 << 28);
        assert_eq!(map.free_run(5, usize::MAX, 256, 64), Some((5, 256)));
        assert_eq!(map.first_used_in(0, 1 << 28), None);
    }

    #[test]
    fn a_search_that_starts_where_the_last_one_stopped_finds_what_a_full_one_would() {
        // j115-files-1: the same few searches again and again (a commit's
        // stretch from the start of the data, files' data), with blocks
        // taken and freed between them - singly, in clumps, and the bits
        // of a page replaced. Each answer against the model's full
        // search: the same stretch whenever that finds one long enough;
        // else none only if it finds none, and a free stretch no longer
        // than asked.
        let len = INLINE8_BITS + 2 * BLOCK_SIZE * 8 + 77;
        let mut state = 0x7115_u64;
        for round in 0..200 {
            let mut map = Bitmap::new(len);
            let mut model = vec![false; len];
            let mark = |map: &mut Bitmap, model: &mut [bool], n: usize, used: bool| {
                map.set(n, used);
                model[n] = used;
            };
            let density = 30 + random(&mut state) % 60;
            for n in 0..len {
                if random(&mut state) % 100 < density {
                    mark(&mut map, &mut model, n, true);
                }
            }
            // Three places to search from, wants of 1 to 20, a few of
            // them each: memos are kept, reused, and pushed out.
            let froms = [random(&mut state) % 64, random(&mut state) % len, random(&mut state) % len];
            for step in 0..300 {
                let from = froms[random(&mut state) % 3];
                let want = 1 + random(&mut state) % 20;
                let want = if step % 3 == 0 { 16 } else { want };
                let below = if random(&mut state) % 4 == 0 { from + random(&mut state) % (len + 50 - from) } else { len };
                let tries = 1 + random(&mut state) % 40;
                // The full search, on the model.
                let below_ = below.min(len);
                let (mut seen, mut m) = (Vec::new(), from);
                while seen.len() < tries && m < below_ {
                    if model[m] {
                        m += 1;
                        continue;
                    }
                    let start = m;
                    while m < below_ && !model[m] && m - start < want {
                        m += 1;
                    }
                    seen.push((start, m - start));
                    if m - start >= want {
                        break;
                    }
                }
                let got = map.free_run(from, below, want, tries);
                let what = alloc::format!("round {round} step {step}: from {from} below {below} want {want} tries {tries}");
                match seen.iter().find(|&&(_, l)| l >= want) {
                    Some(&full) => assert_eq!(got, Some(full), "{what}"),
                    None if seen.is_empty() => assert_eq!(got, None, "{what}"),
                    None => {
                        let (start, l) = got.unwrap_or_else(|| panic!("{what}: none found, the full search found {seen:?}"));
                        assert!(l >= 1 && l <= want && start >= from && start + l <= below_, "{what}: {got:?}");
                        assert!((start..start + l).all(|n| !model[n]), "{what}: {got:?} is not free");
                    }
                }
                // Take the stretch found (as a commit does), sometimes.
                if let (Some((start, l)), true) = (got, random(&mut state) % 2 == 0) {
                    for n in start..start + l {
                        mark(&mut map, &mut model, n, true);
                    }
                }
                // Free some blocks: one, or a clump (a commit's old blocks).
                match random(&mut state) % 4 {
                    0 => {
                        let n = random(&mut state) % len;
                        mark(&mut map, &mut model, n, false);
                    }
                    1 => {
                        let first = random(&mut state) % len;
                        for n in first..(first + 1 + random(&mut state) % 24).min(len) {
                            mark(&mut map, &mut model, n, false);
                        }
                    }
                    2 if step % 50 == 49 => {
                        // A page's bits as a chunk read from the disk.
                        let page = random(&mut state) % 2;
                        let mut bits = empty_block();
                        let room = if page == 0 { FIRST } else { BLOCK_SIZE };
                        for byte in bits.iter_mut().take(room) {
                            *byte = (random(&mut state) & 0xFF) as u8 & (random(&mut state) & 0xFF) as u8;
                        }
                        // Within the volume (page 0 and 1 are whole).
                        map.set_page(page, Arc::new(bits)).unwrap();
                        for n in start(page) * 8..(start(page) + room) * 8 {
                            model[n] = bits[n / 8 - start(page)] & (1 << (n % 8)) != 0;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn a_stretch_cut_short_by_below_is_looked_at_again_by_a_search_that_goes_further() {
        // j115-files-1: blocks 10 to 29 free, the rest in use. A search below
        // 20 sees 10 of them, cut by `below` - not passed: a search for
        // as many from the same place, below the end, finds all 16 from
        // block 10.
        let mut map = Bitmap::new(64);
        for n in (0..10).chain(30..64) {
            map.set(n, true);
        }
        assert_eq!(map.free_run(0, 20, 16, 8), Some((10, 10)));
        assert_eq!(map.free_run(0, 64, 16, 8), Some((10, 16)));
        // Block 25 taken: 15 free from 10, 4 from 26 - none of 16. The
        // longest, twice: the second search starts past both (each ended
        // by a block in use), finds nothing there, and looks again from
        // the start for the longest.
        map.set(25, true);
        assert_eq!(map.free_run(0, 64, 16, 8), Some((10, 15)));
        assert_eq!(map.free_run(0, 64, 16, 8), Some((10, 15)));
        // Freed again: 20 in a row from 10, found from there.
        map.set(25, false);
        assert_eq!(map.free_run(0, 64, 16, 8), Some((10, 16)));
    }

    fn holds(map: &Bitmap, model: &[bool]) {
        assert_eq!(map.count() as usize, model.iter().filter(|&&b| b).count());
        assert!((0..model.len()).all(|n| map.get(n) == Some(model[n])));
        assert_eq!(map.get(model.len()), None);
        let total = model.len().div_ceil(8) * 8 + 64;
        let mut bits = vec![0u8; total / 8];
        map.bits_of((0, total), &mut bits);
        assert!((0..total).all(|n| (bits[n / 8] & 1 << (n % 8) != 0) == model.get(n).copied().unwrap_or(false)));
    }

    #[test]
    fn the_bitmap_is_what_a_list_of_blocks_is() {
        let mut seed = 0x5EED_1234_5678_9ABC;
        for len in ends() {
            let (mut map, mut model) = (Bitmap::new(len), vec![false; len]);
            holds(&map, &model);
            // Mostly full, as the searches find hardest: long runs marked,
            // some let go, single ones either way.
            for round in 0..60 {
                let first = random(&mut seed) % len;
                let count = [1, 7, 300, len][random(&mut seed) % 4];
                let value = random(&mut seed) % 4 != 0;
                for n in first..(first + count).min(len) {
                    assert_eq!(map.set(n, value), model[n] != value);
                    model[n] = value;
                }
                assert!(!map.set(len + round, true), "past the end");
                let from = random(&mut seed) % (len + 10);
                for from in [0, from, 0, len, from / 2] {
                    let expected = (from..len).find(|&n| !model[n]);
                    assert_eq!(map.first_free(from), expected, "{len} blocks, from {from}");
                }
            }
            holds(&map, &model);
        }
    }

    #[test]
    fn a_copy_shares_what_is_not_changed() {
        let len = INLINE8_BITS + 3 * BLOCK_SIZE * 8;
        let mut map = Bitmap::new(len);
        (0..len).filter(|n| n % 3 == 0).for_each(|n| assert!(map.set(n, true)));
        let before = map.clone();
        assert!(map == before && map.freed_since(&before).is_empty());
        let there = INLINE8_BITS + BLOCK_SIZE * 8 + 3;
        let there = there - there % 3;
        assert!(map.set(there, false) && map.set(there + 1, true) && map.set(0, false));
        assert_eq!(before.get(there), Some(true), "the copy is as it was");
        assert_eq!(map.freed_since(&before), [0, there as u64]);
        assert!(before != map && !before.within(&map));
        let shared: Vec<bool> = (0..4).map(|p| Arc::ptr_eq(map.page(p), before.page(p))).collect();
        assert_eq!(shared, [false, true, false, true], "only the pages changed are the map's own");
        // Changed back: the same bits, in another place.
        assert!(map.set(there, true) && map.set(there + 1, false) && map.set(0, true));
        assert!(map == before && same(map.page(2), before.page(2)) && !Arc::ptr_eq(map.page(2), before.page(2)));
    }

    #[test]
    fn a_map_read_from_the_disk_is_taken_page_by_page() {
        for len in ends().into_iter().filter(|&len| len > INLINE8_BITS) {
            let mut map = Bitmap::new(len);
            (0..len).filter(|n| n % 5 < 3).for_each(|n| assert!(map.set(n, true)));
            let pages = 1 + (len - INLINE8_BITS).div_ceil(BLOCK_SIZE * 8);
            let mut read = Bitmap::new(len);
            // Found full from its own pages, not from what it was before.
            assert_eq!(read.first_free(0), Some(0));
            for page in 0..pages {
                read.set_page(page, map.page(page).clone()).unwrap();
            }
            assert!(read == map);
            assert_eq!(read.first_free(0), Some(3));
            // A block past the end marked: refused, and nothing changed.
            let inside = (len - INLINE8_BITS) - (pages - 2) * BLOCK_SIZE * 8;
            if inside < BLOCK_SIZE * 8 {
                let mut bits = **map.page(pages - 1);
                bits[inside / 8] |= 1 << (inside % 8);
                assert!(read.set_page(pages - 1, Arc::new(bits)).is_err());
                assert!(read.read_bits((INLINE8_BITS + (pages - 2) * BLOCK_SIZE * 8, BLOCK_SIZE * 8), &bits).is_err());
                assert!(read == map);
            }
        }
        // Blank pages of a big, empty volume are one page of memory.
        let mut empty = Bitmap::new(INLINE8_BITS + 5 * BLOCK_SIZE * 8);
        for page in 1..6 {
            empty.set_page(page, Arc::new(empty_block())).unwrap();
        }
        assert!((2..6).all(|page| Arc::ptr_eq(empty.page(page), empty.page(1))));
    }

    #[test]
    fn a_map_grows_shrinks_and_takes_anothers_blocks() {
        let mut seed = 0x0DD5_EED5;
        for from in ends() {
            for to in ends() {
                let (mut map, mut model) = (Bitmap::new(from), vec![false; from]);
                for _ in 0..200 {
                    let n = random(&mut seed) % from;
                    map.set(n, true);
                    model[n] = true;
                }
                (0..from.min(9)).for_each(|n| (_, model[n]) = (map.set(n, true), true));
                let _ = map.first_free(0);
                let resized = map.resized(to);
                let mut kept = model.clone();
                kept.resize(to, false);
                holds(&resized, &kept);
                assert_eq!(resized.first_free(0), (0..to).find(|&n| !kept[n]));
                // Another volume's blocks, as far as this one reaches.
                let mut sum = Bitmap::new(to);
                sum.set(to - 1, true);
                sum.add(&map);
                kept[to - 1] = true;
                holds(&sum, &kept);
            }
        }
    }

    #[test]
    fn the_bitmap_counts_and_finds() {
        let mut map = Bitmap::new(21);
        for n in 0..17 {
            assert!(map.set(n, true));
        }
        assert!(!map.set(3, true), "already");
        assert!(!map.set(21, true), "past the end");
        assert_eq!((map.count(), map.first_free(0), map.first_free(18)), (17, Some(17), Some(18)));
        assert!(map.set(5, false));
        assert_eq!(map.first_free(2), Some(5));
        let mut bits = [0u8; 8];
        map.bits_of((0, 64), &mut bits);
        assert_eq!(bits[..3], [0xDF, 0xFF, 0x01]);
        let mut back = Bitmap::new(21);
        back.read_bits((0, 64), &bits).unwrap();
        assert_eq!(back, map);
        assert!(back.read_bits((0, 64), &[0, 0, 0x20, 0, 0, 0, 0, 0]).is_err(), "block 21 is past the end");
    }
}
