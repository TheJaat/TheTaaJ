//! Which blocks are in use: a bit a block, in pages that copies share.
//!
//! The bits are laid out as the free map on the disk lays them out (bit
//! n % 8 of byte n / 8, see `format::MAP_MAGIC8`), and cut where version
//! 8's is cut: page 0 is what the map's index block holds, page c its
//! chunk c (and a JAMA map's leaf c, `format::MAP_MAGICA`). So the page
//! in use, the one the last commit left, and the block written to the
//! disk are one piece of memory for as long as they are the same.
//!
//! That is what keeps a commit's work to what it changed (big-mount-1).
//! Each commit works out the map as it will be beside the one that is,
//! and writes the chunks that differ. With all the bits in one `Vec`, it
//! copied and compared the whole map several times: 12 ms a commit on a
//! volume of 512 GiB, 86 ms on one of 2 TiB. A copy is now a pointer a
//! page, and pages that are the same memory need no comparing.
//!
//! The pages are sparse (fs-pool-1, docs/design/taajfs-pools.md): a page
//! directory keyed by number, in tables of `TABLE` pages, and a page that
//! is not there has nothing in use. A page whose last block is freed is
//! dropped. Each page keeps how many of its blocks are in use, and each
//! table the sum of its pages, so a search passes full pages and tables
//! without reading their bits, and `count` is a sum of tables. So the
//! memory a map takes is what is used, 4 KiB for each 128 MiB region that
//! holds anything, whatever the volume's size: an empty volume of 8 EiB
//! is a table and a page.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
// (Shared by readers of the volume: a Cell they may hold `&` of, J78.)
use crate::sync::SyncCell as Cell;

use crate::format::{empty_block, Block, BLOCK_SIZE, INLINE8_BITS};

/// Bytes of bits in page 0; every other page is a whole block.
const FIRST: usize = INLINE8_BITS / 8;
/// Blocks page 0 covers.
const FIRST_BITS: u64 = INLINE8_BITS as u64;
/// Blocks every page after page 0 covers.
const PAGE_BITS: u64 = (BLOCK_SIZE * 8) as u64;
/// Pages a table of the page directory holds: 64 GiB of the volume.
const TABLE: usize = 512;

/// Page `page` of a map, and how many of its blocks are in use: a
/// page that is there has at least one.
#[derive(Debug, Clone)]
struct Table {
    pages: [Option<Arc<Block>>; TABLE],
    /// Blocks in use in each page (at most PAGE_BITS: a u16 holds it).
    counts: [u16; TABLE],
    /// Their sum.
    used: u64,
    /// How many pages are there.
    present: u16,
}

impl Table {
    fn new() -> Table {
        Table { pages: [const { None }; TABLE], counts: [0; TABLE], used: 0, present: 0 }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Bitmap {
    /// The page directory: table t holds pages t * TABLE and on. A
    /// table copied is shared until one of the copies changes it.
    tables: BTreeMap<u64, Arc<Table>>,
    /// The page with nothing in use, which every page not there reads
    /// as (`page`): one piece of memory.
    blank: Arc<Block>,
    /// How many blocks: bits. Those past it are always 0.
    len: u64,
    /// How many pages are there, the sum of the tables' `present`: kept
    /// as pages come and go, so `pages_there` - which every allocation
    /// asks, through the reserve of a JAMA map - costs no visit of the
    /// tables (about 1,600 of them at 100 TiB used).
    present: u64,
    /// Every block below it is in use. Where a search from the start
    /// begins: the first free block of a half-full terabyte is 16 MiB of
    /// bits away, and every block given out was searched for from there.
    full_below: Cell<u64>,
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
    from: u64,
    want: u64,
    mark: u64,
}

// The test build's count of walks over the whole page directory
// (`every_table`): an allocation must make none, whatever the
// volume's size (`whole_walks`). Each thread has its own, as tests run
// in threads.
#[cfg(test)]
std::thread_local! {
    static WHOLE_WALKS: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// The test build: how many walks over a whole page directory this
/// thread has made.
#[cfg(test)]
pub(crate) fn whole_walks() -> u64 {
    WHOLE_WALKS.get()
}

/// How many searches' lessons are kept: a commit's stretch, a file's
/// data from the start, and a file's data from where it ends.
const RUN_MARKS: usize = 4;

impl PartialEq for Bitmap {
    fn eq(&self, other: &Bitmap) -> bool {
        // A page that is there has a block in use, so the same bits are
        // the same pages, each the same.
        self.len == other.len
            && self.tables.len() == other.tables.len()
            && self.every_table().zip(other.every_table()).all(|((t, a), (u, b))| {
                t == u && (Arc::ptr_eq(a, b) || a.pages.iter().zip(&b.pages).all(|pair| match pair {
                    (Some(a), Some(b)) => same(a, b),
                    (None, None) => true,
                    _ => false,
                }))
            })
    }
}

impl Eq for Bitmap {}

/// Whether two pages hold the same bits: at once if they are one.
pub(crate) fn same(a: &Arc<Block>, b: &Arc<Block>) -> bool {
    Arc::ptr_eq(a, b) || **a == **b
}

/// The page block `n` is in, and its bit there.
pub(crate) const fn page_of(n: u64) -> (u64, u64) {
    if n < FIRST_BITS { (0, n) } else { (1 + (n - FIRST_BITS) / PAGE_BITS, (n - FIRST_BITS) % PAGE_BITS) }
}

/// The first block page `page` covers. (A page past what a u64 of
/// blocks reaches is past every map: u64::MAX.)
pub(crate) const fn page_start(page: u64) -> u64 {
    if page == 0 {
        0
    } else {
        match (page - 1).checked_mul(PAGE_BITS) {
            Some(n) => n.saturating_add(FIRST_BITS),
            None => u64::MAX,
        }
    }
}

/// How many blocks page `page` covers.
pub(crate) const fn page_size(page: u64) -> u64 {
    if page == 0 { FIRST_BITS } else { PAGE_BITS }
}

/// Bytes of bits page `page` holds.
const fn page_bytes(page: u64) -> usize {
    if page == 0 { FIRST } else { BLOCK_SIZE }
}

/// The table of page `page`, and its place in it.
const fn table_of(page: u64) -> (u64, usize) {
    (page / TABLE as u64, (page % TABLE as u64) as usize)
}

/// How many bits of a page are 1: its first `bytes` bytes.
fn ones(bits: &Block, bytes: usize) -> u64 {
    let (words, rest) = bits[..bytes].as_chunks::<8>();
    debug_assert!(rest.is_empty(), "a page is whole words");
    words.iter().map(|&word| u64::from(u64::from_le_bytes(word).count_ones())).sum()
}

impl Bitmap {
    /// Every block free: no page at all.
    pub(crate) fn new(len: u64) -> Bitmap {
        Bitmap {
            tables: BTreeMap::new(),
            blank: Arc::new(empty_block()),
            len,
            present: 0,
            full_below: Cell::new(0),
            runs: Cell::new([RunMark::default(); RUN_MARKS]),
            next_mark: Cell::new(0),
        }
    }

    /// How many blocks it has bits for.
    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    /// How many pages a map of `len` blocks has (absent or not).
    pub(crate) fn pages_of(len: u64) -> u64 {
        if len == 0 { 0 } else { page_of(len - 1).0 + 1 }
    }

    /// How many blocks of page `page` are inside the map.
    fn inside(&self, page: u64) -> u64 {
        let start = page_start(page);
        if start >= self.len { 0 } else { (self.len - start).min(page_size(page)) }
    }

    /// Whether block `n` is in use; None past the end.
    pub(crate) fn get(&self, n: u64) -> Option<bool> {
        if n >= self.len {
            return None;
        }
        let (page, bit) = page_of(n);
        let (table, at) = table_of(page);
        let used = self.tables.get(&table).and_then(|t| t.pages[at].as_ref()).is_some_and(|bits| bits[(bit / 8) as usize] & (1 << (bit % 8)) != 0);
        Some(used)
    }

    /// Marks block `n` used or free; whether that changed it (never past
    /// the end).
    pub(crate) fn set(&mut self, n: u64, value: bool) -> bool {
        if self.get(n) != Some(!value) {
            return false;
        }
        let (page, bit) = page_of(n);
        let (key, at) = table_of(page);
        let table = Arc::make_mut(self.tables.entry(key).or_insert_with(|| Arc::new(Table::new())));
        if table.pages[at].is_none() {
            table.pages[at] = Some(self.blank.clone());
            table.present += 1;
            self.present += 1;
        }
        let bits = table.pages[at].as_mut().expect("just put there");
        Arc::make_mut(bits)[(bit / 8) as usize] ^= 1 << (bit % 8);
        if value {
            table.counts[at] += 1;
            table.used += 1;
        } else {
            table.counts[at] -= 1;
            table.used -= 1;
            if table.counts[at] == 0 {
                table.pages[at] = None;
                table.present -= 1;
                self.present -= 1;
                if table.present == 0 {
                    self.tables.remove(&key);
                }
            }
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
    fn freed(&self, n: u64) {
        let mut runs = self.runs.get();
        // Only a lesson whose `from` is at or below `n`, and whose mark is
        // past `n + 1 - want`, can pass a start that now leads to `want`.
        for run in runs.iter_mut().filter(|run| run.want > 0 && n >= run.from && n + 1 < run.mark.saturating_add(run.want)) {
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
            let reach = first.saturating_add(run.want);
            let end = self.first_used_in(first, reach).unwrap_or(reach.min(self.len));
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
    pub(crate) fn first_free(&self, from: u64) -> Option<u64> {
        let full = self.full_below.get();
        let found = self.search(from.max(full));
        if from <= full {
            // Nothing free before it, so nothing below what was found.
            self.full_below.set(found.unwrap_or(self.len));
        }
        found
    }

    /// The same, from `from`: a page or a table that is not there is
    /// free from its start, and full ones are passed by their counts;
    /// in the rest, whole bytes of used blocks are passed eight at a
    /// time.
    fn search(&self, from: u64) -> Option<u64> {
        let found = |block: u64| (block < self.len).then_some(block);
        let (mut page, mut bit) = page_of(from);
        loop {
            let start = page_start(page);
            if start >= self.len {
                return None;
            }
            let (key, at) = table_of(page);
            let Some(table) = self.tables.get(&key) else { return found(start + bit) };
            // A table whose every page inside the map is full.
            let last = page_start((key + 1).saturating_mul(TABLE as u64)).min(self.len);
            if table.used == last - page_start(key * TABLE as u64) {
                (page, bit) = ((key + 1) * TABLE as u64, 0);
                continue;
            }
            let Some(bits) = &table.pages[at] else { return found(start + bit) };
            if u64::from(table.counts[at]) < self.inside(page) {
                // The byte `bit` is in, the blocks before it taken for used.
                let mut before = (1u8 << (bit % 8)) - 1;
                let byte = (bit / 8) as usize;
                let hit = bits[byte..page_bytes(page)].iter().position(|&b| {
                    let used = b | core::mem::take(&mut before);
                    used != 0xFF
                });
                if let Some(n) = hit {
                    let low = if n == 0 { (1u8 << (bit % 8)) - 1 } else { 0 };
                    let at = (byte + n) as u64 * 8 + u64::from((bits[byte + n] | low).trailing_ones());
                    return found(start + at);
                }
            }
            (page, bit) = (page + 1, 0);
        }
    }

    /// The first page at or past `page` that is there.
    pub(crate) fn next_page(&self, page: u64) -> Option<u64> {
        let (key, at) = table_of(page);
        for (&t, table) in self.tables.range(key..) {
            let from = if t == key { at } else { 0 };
            if let Some(i) = table.pages[from..].iter().position(Option::is_some) {
                return Some(t * TABLE as u64 + (from + i) as u64);
            }
        }
        None
    }

    /// The first block in use from `from` up to `to` (not included);
    /// None if every one is free. It looks at no more than those blocks'
    /// bits, and passes pages that are not there by the directory, so
    /// asking about a stretch of a vast empty volume is cheap
    /// (alloc-runs-1).
    pub(crate) fn first_used_in(&self, from: u64, to: u64) -> Option<u64> {
        let to = to.min(self.len);
        let mut n = from;
        while n < to {
            let (page, bit) = page_of(n);
            let (key, at) = table_of(page);
            let Some(bits) = self.tables.get(&key).and_then(|t| t.pages[at].as_ref()) else {
                n = page_start(self.next_page(page + 1)?);
                continue;
            };
            let end = (page_start(page) + page_size(page)).min(to);
            let mut b = bit;
            while page_start(page) + b < end {
                // The byte's bits from `b` on.
                let byte = bits[(b / 8) as usize] & !((1u8 << (b % 8)) - 1);
                if byte != 0 {
                    let block = page_start(page) + (b / 8) * 8 + u64::from(byte.trailing_zeros());
                    return (block < to).then_some(block);
                }
                b = (b / 8 + 1) * 8;
            }
            n = end;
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
    pub(crate) fn free_run(&self, from: u64, below: u64, want: u64, tries: usize) -> Option<(u64, u64)> {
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
    fn scan(&self, at: u64, below: u64, want: u64, tries: usize) -> (Option<(u64, u64)>, Option<(u64, u64)>, u64) {
        let mut best: Option<(u64, u64)> = None;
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
    pub(crate) fn resized(&self, len: u64) -> Bitmap {
        let mut map = Bitmap::new(len);
        let pages = Bitmap::pages_of(len);
        map.tables = self.tables.range(..pages.div_ceil(TABLE as u64)).map(|(&t, table)| (t, table.clone())).collect();
        map.present = map.tables.values().map(|table| u64::from(table.present)).sum();
        // What the last page, and the pages after it in its table, held
        // past the new end.
        if pages > 0 {
            let last = pages - 1;
            let there: Vec<u64> = (last..(last / TABLE as u64 + 1) * TABLE as u64).filter(|&p| map.page_is_there(p)).collect();
            for page in there {
                let keep = map.inside(page);
                let bits: Block = **map.page(page);
                let mut cut = bits;
                let whole = (keep / 8) as usize;
                if whole < page_bytes(page) {
                    cut[whole] &= (1u8 << (keep % 8)) - 1;
                    cut[whole + 1..].fill(0);
                }
                if cut != bits {
                    map.put_page(page, Arc::new(cut));
                }
            }
        }
        map.full_below.set(self.full_below.get().min(self.len).min(len));
        map
    }

    /// Whether page `page` is there (has a block in use).
    fn page_is_there(&self, page: u64) -> bool {
        let (key, at) = table_of(page);
        self.tables.get(&key).is_some_and(|t| t.pages[at].is_some())
    }

    /// How many blocks are in use.
    pub(crate) fn count(&self) -> u64 {
        self.every_table().map(|(_, table)| table.used).sum()
    }

    /// How many blocks from `from` up to `to` (not included) are in use:
    /// whole pages by their counts, the pages at either end by their
    /// bits, pages that are not there passed by the directory.
    pub(crate) fn used_in(&self, from: u64, to: u64) -> u64 {
        let to = to.min(self.len);
        if from >= to {
            return 0;
        }
        let (first, last) = (page_of(from).0, page_of(to - 1).0);
        let mut used = 0;
        for (&t, table) in self.tables.range(first / TABLE as u64..=last / TABLE as u64) {
            for (at, bits) in table.pages.iter().enumerate().filter_map(|(at, p)| p.as_ref().map(|p| (at, p))) {
                let page = t * TABLE as u64 + at as u64;
                if page < first || page > last {
                    continue;
                }
                let start = page_start(page);
                if from <= start && start + page_size(page) <= to {
                    used += u64::from(table.counts[at]);
                    continue;
                }
                let bit = |n: u64| bits[((n - start) / 8) as usize] & (1 << ((n - start) % 8)) != 0;
                used += (from.max(start)..to.min(start + page_size(page))).filter(|&n| bit(n)).count() as u64;
            }
        }
        used
    }

    /// How many blocks of page `page` are in use.
    pub(crate) fn page_used(&self, page: u64) -> u64 {
        let (key, at) = table_of(page);
        self.tables.get(&key).map_or(0, |t| u64::from(t.counts[at]))
    }

    /// The pages that are there - those with a block in use - in order.
    pub(crate) fn pages(&self) -> impl Iterator<Item = u64> + '_ {
        self.every_table().flat_map(|(&t, table)| table.pages.iter().enumerate().filter(|(_, p)| p.is_some()).map(move |(at, _)| t * TABLE as u64 + at as u64))
    }

    /// How many pages are there: the map's memory, a block each. Kept
    /// as they come and go (`present`): no visit of the tables.
    pub(crate) fn pages_there(&self) -> u64 {
        self.present
    }

    /// The test build: the pages there, counted table by table - what
    /// `present` must always be.
    #[cfg(test)]
    pub(crate) fn pages_counted(&self) -> u64 {
        self.every_table().map(|(_, table)| u64::from(table.present)).sum()
    }

    /// Every table of the page directory, in order: the one way the
    /// whole directory is walked, counted in the test build
    /// (`whole_walks`).
    fn every_table(&self) -> alloc::collections::btree_map::Iter<'_, u64, Arc<Table>> {
        #[cfg(test)]
        WHOLE_WALKS.set(WHOLE_WALKS.get() + 1);
        self.tables.iter()
    }

    /// How many tables the page directory has.
    #[cfg(test)]
    pub(crate) fn tables_there(&self) -> usize {
        self.tables.len()
    }

    /// Page `page`: version 8's chunk `page` of the map (or JAMA's leaf),
    /// to be kept or written (and, page 0, the bits of its index block).
    /// A page that is not there is the blank one.
    pub(crate) fn page(&self, page: u64) -> &Arc<Block> {
        let (key, at) = table_of(page);
        self.tables.get(&key).and_then(|t| t.pages[at].as_ref()).unwrap_or(&self.blank)
    }

    /// Puts `bits` as page `page`, its count from them: dropped if none
    /// is in use. (Within the map: the caller checked.)
    fn put_page(&mut self, page: u64, bits: Arc<Block>) {
        let used = ones(&bits, page_bytes(page));
        let (key, at) = table_of(page);
        let table = Arc::make_mut(self.tables.entry(key).or_insert_with(|| Arc::new(Table::new())));
        let before = u64::from(table.counts[at]);
        let was = table.pages[at].is_some();
        table.used = table.used - before + used;
        table.counts[at] = u16::try_from(used).expect("a page's bits fit a u16");
        table.pages[at] = (used > 0).then_some(bits);
        match (was, used > 0) {
            (false, true) => {
                table.present += 1;
                self.present += 1;
            }
            (true, false) => {
                table.present -= 1;
                self.present -= 1;
            }
            _ => {}
        }
        if table.present == 0 {
            self.tables.remove(&key);
        }
    }

    /// Page `page` as a chunk read from the disk holds it, whatever it
    /// held; Err, and as it was, if a block past the end is marked, or
    /// (page 0) a byte past its bits is not 0.
    pub(crate) fn set_page(&mut self, page: u64, bits: Arc<Block>) -> core::result::Result<(), ()> {
        if page_start(page) >= self.len || self.marks_past_end(page, &bits[..page_bytes(page)]) || bits[page_bytes(page)..].iter().any(|&b| b != 0) {
            return Err(());
        }
        self.put_page(page, bits);
        self.full_below.set(0);
        self.forget_runs();
        Ok(())
    }

    /// Whether `bits`, page `page`'s bytes, mark a block past the end.
    fn marks_past_end(&self, page: u64, bits: &[u8]) -> bool {
        let inside = self.inside(page);
        let whole = (inside / 8) as usize;
        bits.iter().enumerate().skip(whole).any(|(i, &byte)| {
            let kept = if i == whole { (1u8 << (inside % 8)) - 1 } else { 0 };
            byte & !kept != 0
        })
    }

    /// The bits of `count` blocks from `first` on (whole bytes both),
    /// into `out`: 1 if in use, 0 past the end. For the map's layout
    /// before version 8's, whose chunks are not pages.
    pub(crate) fn bits_of(&self, (first, count): (u64, u64), out: &mut [u8]) {
        debug_assert!(first % 8 == 0 && count % 8 == 0);
        out.fill(0);
        for (i, byte) in out[..(count / 8) as usize].iter_mut().enumerate() {
            let (page, bit) = page_of(first + i as u64 * 8);
            *byte = self.page(page)[(bit / 8) as usize];
        }
    }

    /// Marks used the blocks whose bits in a chunk are 1. Err if one is
    /// past the end of the volume.
    pub(crate) fn read_bits(&mut self, (first, count): (u64, u64), bits: &[u8]) -> core::result::Result<(), ()> {
        debug_assert!(first % 8 == 0 && count % 8 == 0);
        let bits = &bits[..(count / 8) as usize];
        let past = bits.iter().enumerate().any(|(i, &byte)| {
            let n = first + i as u64 * 8;
            let kept = if n >= self.len { 0 } else if self.len - n >= 8 { 0xFF } else { (1u8 << (self.len - n)) - 1 };
            byte & !kept != 0
        });
        if past {
            return Err(());
        }
        for (i, &byte) in bits.iter().enumerate().filter(|(_, &b)| b != 0) {
            for bit in (0..8).filter(|bit| byte & (1 << bit) != 0) {
                self.set(first + i as u64 * 8 + bit, true);
            }
        }
        Ok(())
    }

    /// Marks used what `other` has in use, as far as this one reaches.
    pub(crate) fn add(&mut self, other: &Bitmap) {
        for page in other.pages().collect::<Vec<u64>>() {
            let inside = self.inside(page);
            if inside == 0 {
                break;
            }
            let theirs = other.page(page);
            let mine = self.page(page);
            if Arc::ptr_eq(mine, theirs) {
                continue;
            }
            let mut sum = **mine;
            for (at, (mine, theirs)) in sum.iter_mut().zip(theirs.iter()).enumerate().take(page_bytes(page)) {
                let first = at as u64 * 8;
                let kept = if first + 8 <= inside { 0xFF } else if first >= inside { 0 } else { (1u8 << (inside - first)) - 1 };
                *mine |= theirs & kept;
            }
            if sum != **mine {
                self.put_page(page, Arc::new(sum));
            }
        }
    }

    /// The blocks in use in `before` and free here, in order.
    pub(crate) fn freed_since(&self, before: &Bitmap) -> Vec<u64> {
        let mut freed = Vec::new();
        for page in before.pages() {
            let (old, new) = (before.page(page), self.page(page));
            if Arc::ptr_eq(old, new) {
                continue;
            }
            for (at, (&old, &new)) in old.iter().zip(new.iter()).enumerate().take(page_bytes(page)) {
                let gone = old & !new;
                for bit in (0..8).filter(|bit| gone & (1 << bit) != 0) {
                    freed.push(page_start(page) + at as u64 * 8 + bit);
                }
            }
        }
        freed
    }

    /// Whether every block in use here is in use in `other`.
    #[cfg(test)]
    pub(crate) fn within(&self, other: &Bitmap) -> bool {
        self.pages().all(|page| self.page(page).iter().zip(other.page(page).iter()).all(|(a, b)| a & !b == 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Every number of blocks at which something ends: a byte, page 0, a
    /// page after it - and one either side.
    fn ends() -> Vec<u64> {
        let edges = [8, FIRST_BITS, FIRST_BITS + PAGE_BITS, FIRST_BITS + 2 * PAGE_BITS];
        edges.into_iter().flat_map(|e| [e - 1, e, e + 1, e + 9]).collect()
    }

    /// Numbers from a seed (xorshift): the same on every run.
    fn random(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state >> 11
    }

    /// A random index below `n`.
    fn pick(state: &mut u64, n: u64) -> usize {
        (random(state) % n) as usize
    }

    #[test]
    fn a_free_run_is_the_first_long_enough_or_the_longest_seen() {
        // Against a model, at random: across byte and page edges.
        let len = FIRST_BITS + 2 * PAGE_BITS + 77;
        let mut state = 0x5eed_u64;
        for round in 0..300 {
            let mut map = Bitmap::new(len);
            let mut model = vec![false; len as usize];
            // Used blocks in clumps, so free stretches of every length.
            let density = 1 + random(&mut state) % 60;
            let mut n = 0;
            while n < len {
                if random(&mut state) % 100 < density {
                    let clump = 1 + random(&mut state) % 40;
                    for m in n..(n + clump).min(len) {
                        map.set(m, true);
                        model[m as usize] = true;
                    }
                    n += clump;
                } else {
                    n += 1 + random(&mut state) % 30;
                }
            }
            for _ in 0..20 {
                let from = random(&mut state) % len;
                let to = from + random(&mut state) % 600;
                let expected = (from..to.min(len)).find(|&m| model[m as usize]);
                assert_eq!(map.first_used_in(from, to), expected, "round {round}: used in {from}..{to}");
                let below = from + random(&mut state) % (len + 50 - from);
                let want = 1 + random(&mut state) % 300;
                let tries = 1 + pick(&mut state, 8);
                // The model: the free stretches from `from`, cut at
                // `below` and at `want`, the first `tries` of them.
                let below_ = below.min(len);
                let mut seen = Vec::new();
                let mut m = from;
                while seen.len() < tries && m < below_ {
                    if model[m as usize] {
                        m += 1;
                        continue;
                    }
                    let start = m;
                    while m < below_ && !model[m as usize] && m - start < want {
                        m += 1;
                    }
                    seen.push((start, m - start));
                    if m - start >= want {
                        break;
                    }
                }
                let expected = match seen.iter().find(|&&(_, l)| l >= want) {
                    Some(&found) => Some(found),
                    None => seen.iter().copied().fold(None, |best: Option<(u64, u64)>, run| match best {
                        Some(b) if b.1 >= run.1 => Some(b),
                        _ => Some(run),
                    }),
                };
                assert_eq!(map.free_run(from, below, want, tries), expected, "round {round}: from {from} below {below} want {want} tries {tries}");
            }
        }
        // A vast empty map: the first stretch at once, its bits only.
        let map = Bitmap::new(1 << 28);
        assert_eq!(map.free_run(5, u64::MAX, 256, 64), Some((5, 256)));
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
        let len = FIRST_BITS + 2 * PAGE_BITS + 77;
        let mut state = 0x7115_u64;
        for round in 0..200 {
            let mut map = Bitmap::new(len);
            let mut model = vec![false; len as usize];
            let mark = |map: &mut Bitmap, model: &mut [bool], n: u64, used: bool| {
                map.set(n, used);
                model[n as usize] = used;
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
                let from = froms[pick(&mut state, 3)];
                let want = 1 + random(&mut state) % 20;
                let want = if step % 3 == 0 { 16 } else { want };
                let below = if random(&mut state) % 4 == 0 { from + random(&mut state) % (len + 50 - from) } else { len };
                let tries = 1 + pick(&mut state, 40);
                // The full search, on the model.
                let below_ = below.min(len);
                let (mut seen, mut m) = (Vec::new(), from);
                while seen.len() < tries && m < below_ {
                    if model[m as usize] {
                        m += 1;
                        continue;
                    }
                    let start = m;
                    while m < below_ && !model[m as usize] && m - start < want {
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
                        assert!((start..start + l).all(|n| !model[n as usize]), "{what}: {got:?} is not free");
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
                        let room = page_bytes(page);
                        for byte in bits.iter_mut().take(room) {
                            *byte = (random(&mut state) & 0xFF) as u8 & (random(&mut state) & 0xFF) as u8;
                        }
                        // Within the volume (page 0 and 1 are whole).
                        map.set_page(page, Arc::new(bits)).unwrap();
                        for n in page_start(page)..page_start(page) + page_size(page) {
                            let at = n - page_start(page);
                            model[n as usize] = bits[(at / 8) as usize] & (1 << (at % 8)) != 0;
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
        assert!((0..model.len()).all(|n| map.get(n as u64) == Some(model[n])));
        assert_eq!(map.get(model.len() as u64), None);
        let total = model.len().div_ceil(8) * 8 + 64;
        let mut bits = vec![0u8; total / 8];
        map.bits_of((0, total as u64), &mut bits);
        assert!((0..total).all(|n| (bits[n / 8] & 1 << (n % 8) != 0) == model.get(n).copied().unwrap_or(false)));
        // Pages there: those with a block in use, each counted.
        for page in 0..Bitmap::pages_of(map.len) {
            let used = (page_start(page)..page_start(page) + map.inside(page)).filter(|&n| model[n as usize]).count() as u64;
            assert_eq!((map.page_used(page), map.page_is_there(page)), (used, used > 0), "page {page}");
        }
        assert_eq!(map.pages().count() as u64, map.pages_there());
        let len = model.len() as u64;
        for (from, to) in [(0, len), (1, len / 2), (len / 3, len + 5), (FIRST_BITS - 3, FIRST_BITS + PAGE_BITS + 3)] {
            let expected = (from..to.min(len)).filter(|&n| model[n as usize]).count() as u64;
            assert_eq!(map.used_in(from, to), expected, "used in {from}..{to}");
        }
    }

    #[test]
    fn the_bitmap_is_what_a_list_of_blocks_is() {
        let mut seed = 0x5EED_1234_5678_9ABC;
        for len in ends() {
            let (mut map, mut model) = (Bitmap::new(len), vec![false; len as usize]);
            holds(&map, &model);
            // Mostly full, as the searches find hardest: long runs marked,
            // some let go, single ones either way.
            for round in 0..60 {
                let first = random(&mut seed) % len;
                let count = [1, 7, 300, len][pick(&mut seed, 4)];
                let value = random(&mut seed) % 4 != 0;
                for n in first..(first + count).min(len) {
                    assert_eq!(map.set(n, value), model[n as usize] != value);
                    model[n as usize] = value;
                }
                assert!(!map.set(len + round, true), "past the end");
                let from = random(&mut seed) % (len + 10);
                for from in [0, from, 0, len, from / 2] {
                    let expected = (from..len).find(|&n| !model[n as usize]);
                    assert_eq!(map.first_free(from), expected, "{len} blocks, from {from}");
                }
            }
            holds(&map, &model);
        }
    }

    #[test]
    fn a_copy_shares_what_is_not_changed() {
        let len = FIRST_BITS + 3 * PAGE_BITS;
        let mut map = Bitmap::new(len);
        (0..len).filter(|n| n % 3 == 0).for_each(|n| assert!(map.set(n, true)));
        let before = map.clone();
        assert!(map == before && map.freed_since(&before).is_empty());
        let there = FIRST_BITS + PAGE_BITS + 3;
        let there = there - there % 3;
        assert!(map.set(there, false) && map.set(there + 1, true) && map.set(0, false));
        assert_eq!(before.get(there), Some(true), "the copy is as it was");
        assert_eq!(map.freed_since(&before), [0, there]);
        assert!(before != map && !before.within(&map));
        let shared: Vec<bool> = (0..4).map(|p| Arc::ptr_eq(map.page(p), before.page(p))).collect();
        assert_eq!(shared, [false, true, false, true], "only the pages changed are the map's own");
        // Changed back: the same bits, in another place.
        assert!(map.set(there, true) && map.set(there + 1, false) && map.set(0, true));
        assert!(map == before && same(map.page(2), before.page(2)) && !Arc::ptr_eq(map.page(2), before.page(2)));
    }

    #[test]
    fn a_map_read_from_the_disk_is_taken_page_by_page() {
        for len in ends().into_iter().filter(|&len| len > FIRST_BITS) {
            let mut map = Bitmap::new(len);
            (0..len).filter(|n| n % 5 < 3).for_each(|n| assert!(map.set(n, true)));
            let pages = Bitmap::pages_of(len);
            let mut read = Bitmap::new(len);
            // Found full from its own pages, not from what it was before.
            assert_eq!(read.first_free(0), Some(0));
            for page in 0..pages {
                read.set_page(page, map.page(page).clone()).unwrap();
            }
            assert!(read == map);
            assert_eq!(read.first_free(0), Some(3));
            // A block past the end marked: refused, and nothing changed.
            let inside = map.inside(pages - 1);
            if inside < PAGE_BITS {
                let mut bits = **map.page(pages - 1);
                bits[(inside / 8) as usize] |= 1 << (inside % 8);
                assert!(read.set_page(pages - 1, Arc::new(bits)).is_err());
                assert!(read.read_bits((page_start(pages - 1), PAGE_BITS), &bits).is_err());
                assert!(read == map);
            }
            // Page 0 with a byte past its bits: refused.
            let mut bits = **map.page(0);
            bits[FIRST] = 1;
            assert!(read.set_page(0, Arc::new(bits)).is_err());
            assert!(read.set_page(pages, map.page(1).clone()).is_err(), "a page past the end");
        }
        // Blank pages of a big, empty volume are no memory at all.
        let mut empty = Bitmap::new(FIRST_BITS + 5 * PAGE_BITS);
        for page in 1..6 {
            empty.set_page(page, Arc::new(empty_block())).unwrap();
        }
        assert!((0..6).all(|page| Arc::ptr_eq(empty.page(page), &empty.blank)));
        assert_eq!((empty.pages_there(), empty.tables_there()), (0, 0));
    }

    #[test]
    fn a_map_grows_shrinks_and_takes_anothers_blocks() {
        let mut seed = 0x0DD5_EED5;
        for from in ends() {
            for to in ends() {
                let (mut map, mut model) = (Bitmap::new(from), vec![false; from as usize]);
                for _ in 0..200 {
                    let n = random(&mut seed) % from;
                    map.set(n, true);
                    model[n as usize] = true;
                }
                (0..from.min(9)).for_each(|n| (_, model[n as usize]) = (map.set(n, true), true));
                let _ = map.first_free(0);
                let resized = map.resized(to);
                let mut kept = model.clone();
                kept.resize(to as usize, false);
                holds(&resized, &kept);
                assert_eq!(resized.first_free(0), (0..to).find(|&n| !kept[n as usize]));
                // Another volume's blocks, as far as this one reaches.
                let mut sum = Bitmap::new(to);
                sum.set(to - 1, true);
                sum.add(&map);
                kept[to as usize - 1] = true;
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

    #[test]
    fn a_vast_map_takes_memory_for_what_is_used_only() {
        // 2^51 blocks, 8 EiB: nothing there until something is used.
        let len = 1u64 << 51;
        let mut map = Bitmap::new(len);
        assert_eq!((map.first_free(0), map.count(), map.pages_there()), (Some(0), 0, 0));
        // Blocks far apart, each its own page and table.
        let far = [0, 5, 1 << 32, (1 << 32) + 1, 1 << 40, (1 << 48) + 77, len - 1];
        for &n in &far {
            assert!(map.set(n, true));
        }
        assert_eq!((map.count(), map.pages_there()), (far.len() as u64, 5));
        assert_eq!(map.tables_there(), 5);
        assert_eq!(map.first_used_in(6, len), Some(1 << 32));
        assert_eq!(map.first_used_in((1 << 32) + 2, len), Some(1 << 40));
        assert_eq!(map.first_used_in((1 << 48) + 78, len - 1), None);
        assert_eq!(map.first_free(1 << 32), Some((1 << 32) + 2));
        assert_eq!(map.free_run(1 << 40, len, 1000, 4), Some(((1 << 40) + 1, 1000)));
        // A page filled is passed by its count; a table filled by its sum.
        let mut full = Bitmap::new(len);
        for n in 0..FIRST_BITS + 2 * PAGE_BITS {
            full.set(n, true);
        }
        assert_eq!(full.first_free(0), Some(FIRST_BITS + 2 * PAGE_BITS));
        // The pages it held freed: dropped, and the copy keeps its own.
        let copy = map.clone();
        for &n in &far {
            assert!(map.set(n, false));
        }
        assert_eq!((map.pages_there(), map.tables_there(), map.count()), (0, 0, 0));
        assert_eq!(copy.count(), far.len() as u64);
        assert_eq!(map.freed_since(&copy), far);
        assert_eq!(copy.used_in(0, len), far.len() as u64);
        assert_eq!(copy.used_in(5, 1 << 40), 3);
        assert_eq!(copy.used_in(6, (1 << 32) + 1), 1);
        assert_eq!(copy.used_in(len - 1, u64::MAX), 1);
        // Shrunk: what was past the end gone.
        let small = copy.resized(1 << 40);
        assert_eq!((small.count(), small.pages_there()), (4, 2));
        assert_eq!(small.get(1 << 40), None);
    }

    #[test]
    fn the_pages_kept_count_is_the_tables_and_costs_no_walk() {
        // Every way a page comes or goes - a bit set or cleared, a page
        // put whole or emptied, a map added, shrunk or grown - against a
        // count table by table, at random across many tables.
        let len = 1u64 << 51;
        let mut state = 0x9a9e_u64;
        let mut map = Bitmap::new(len);
        for round in 0..2000 {
            let n = match round % 3 {
                0 => random(&mut state) % len,
                1 => random(&mut state) % (FIRST_BITS + 4 * PAGE_BITS),
                _ => (random(&mut state) % 3000) * PAGE_BITS * TABLE as u64 / 3 + random(&mut state) % 9,
            };
            let n = n.min(len - 1);
            map.set(n, !random(&mut state).is_multiple_of(4));
            if round % 97 == 0 {
                let page = page_of(n).0;
                let mut bits = empty_block();
                if random(&mut state).is_multiple_of(2) {
                    bits[1] = 0x81;
                }
                map.set_page(page, Arc::new(bits)).unwrap();
            }
            assert_eq!(map.pages_there(), map.pages_counted(), "round {round}");
        }
        let mut sum = Bitmap::new(len);
        sum.set(3, true);
        sum.add(&map);
        assert_eq!(sum.pages_there(), sum.pages_counted());
        for to in [1 << 40, FIRST_BITS + PAGE_BITS + 5, 9, len] {
            let cut = map.resized(to);
            assert_eq!(cut.pages_there(), cut.pages_counted(), "resized to {to}");
        }
        // Asked of a map with thousands of tables, it walks none of them
        // (a count of them does).
        for t in 0..2000 {
            map.set(t * PAGE_BITS * TABLE as u64 + 7, true);
        }
        assert_eq!(map.pages_there(), map.pages_counted());
        assert!(map.tables_there() > 1000, "{} tables", map.tables_there());
        let walks = whole_walks();
        for _ in 0..1000 {
            core::hint::black_box(map.pages_there());
        }
        assert_eq!(whole_walks(), walks);
        map.pages_counted();
        assert_eq!(whole_walks(), walks + 1);
    }
}
