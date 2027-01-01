//! Pieces: blocks of one size, cut from pieces of 64 KiB - malloc's
//! (libc/src/memory.rs) blocks of 8 KiB or less - and the cache each
//! thread keeps of them (J88).
//!
//! The heap (lib.rs) is a list of free blocks, O(n): fine for the
//! runtime's own few allocations, slow for a C or C++ program that takes
//! and frees small blocks by the million. So malloc keeps blocks of each
//! size class apart:
//!
//!   - a *class* is a size: 16, 32, ... 1024 in steps of 16 (64 classes),
//!     then four steps between each power of two up to 8 KiB (1280, 1536,
//!     1792, 2048, 2560, ... 8192: 12 more). A request gets the smallest
//!     class it fits - at most a quarter more than it asked for, above
//!     1 KiB.
//!   - a *piece* is 64 KiB taken from the heap on a multiple of 64 KiB, cut
//!     into blocks of one class. Its first 64 bytes say which (`Piece`),
//!     so the piece a block is in is the block's address with the low 16
//!     bits cleared: nothing has to be looked up.
//!   - `Pieces` keeps, for each class, the pieces with a block to give. A
//!     piece with none is on no list until one comes back; a piece whose
//!     blocks are all free goes back to the heap - unless it is the only
//!     one its class has, so a program that takes and frees one block
//!     over and over does not make and break a piece each time.
//!   - `Cache` is a thread's own: a short list of free blocks per class,
//!     taken without any lock. malloc fills it from the pieces some at a
//!     time, and free empties half of it back when it is full - one lock
//!     for many blocks, and no lock at all most of the time.
//!
//! A free block's first word holds the next free block's address, on a
//! piece's list or in a cache. Nothing else of it is touched here: malloc
//! keeps its own header in the block's first 16 bytes, and writes a mark
//! in the second word when it frees one (`FREED`), so freeing it again is
//! seen.
//!
//! Pure logic over addresses, like the heap: tested below, on the host,
//! with pieces from the host's allocator.

use core::ptr;

/// Every block starts on a multiple of this, and every class is one.
pub const ALIGNMENT: usize = 16;
/// The largest class in steps of 16.
pub const SMALL_MAX: usize = 1024;
/// The largest class of all: bigger blocks are the heap's.
pub const LARGEST: usize = 8192;
/// A piece's size, and its alignment.
pub const PIECE: usize = 64 * 1024;
/// Room for the Piece at the start of each, a multiple of 16.
pub const PIECE_HEADER: usize = 64;
/// How many classes, and one more: class 0 is never used.
pub const CLASSES: usize = SMALL_MAX / ALIGNMENT + 12 + 1;
/// A free block's second word, written there by free: a value no live
/// block of malloc's has there (it keeps an alignment, a power of two).
/// Written as a u64 and cut to the word (K175): its low half, 0xf8eed0d1,
/// on a 32-bit CPU - still odd, still no alignment.
pub const FREED: usize = 0xf8ee_d0d0_f8ee_d0d1_u64 as usize;

/// The class for a block of `whole` bytes (malloc's header included), or
/// None if it is bigger than the largest.
// Inlined into malloc's and free's fast paths (mem-fast-1): libc is
// built for size, and a call each cost more than the work.
#[inline(always)]
pub fn class_of(whole: usize) -> Option<usize> {
    if whole <= SMALL_MAX {
        return Some(whole.div_ceil(ALIGNMENT).max(1));
    }
    if whole > LARGEST {
        return None;
    }
    // The power of two just below, and which quarter above it.
    let power = 1usize << (usize::BITS - 1 - (whole - 1).leading_zeros());
    let quarter = (whole - power).div_ceil(power / 4);
    Some(SMALL_MAX / ALIGNMENT + 4 * (power.trailing_zeros() as usize - 10) + quarter)
}

/// The bytes in each block of `class`.
pub const fn class_size(class: usize) -> usize {
    if class <= SMALL_MAX / ALIGNMENT {
        return class * ALIGNMENT;
    }
    let step = class - SMALL_MAX / ALIGNMENT - 1;
    let power = SMALL_MAX << (step / 4);
    power + (step % 4 + 1) * (power / 4)
}

/// The start of every piece: which class its blocks are, how many are in
/// use, its own list of free blocks, where uncut room begins, and its
/// neighbours on its class's list of pieces with a block to spare.
#[repr(C)]
pub struct Piece {
    class: usize,
    in_use: usize,
    free: *mut u8,
    uncut: *mut u8,
    previous: *mut Piece,
    next: *mut Piece,
}

const _: () = assert!(core::mem::size_of::<Piece>() <= PIECE_HEADER);

/// The piece `block` is in.
pub fn piece_of(block: *mut u8) -> *mut Piece {
    (block as usize & !(PIECE - 1)) as *mut Piece
}

/// The class of a block that `Pieces::take` gave.
///
/// # Safety
/// `block` is in a live piece.
pub unsafe fn class_of_block(block: *mut u8) -> usize {
    // SAFETY: the caller's promise: its piece's header is there.
    unsafe { (*piece_of(block)).class }
}

/// Reads the address a free block holds in its first word.
///
/// # Safety
/// `block` is a free block: at least 16 bytes, aligned to 16.
// Inlined into malloc's and free's fast paths (mem-fast-1): libc is
// built for size, and a call each cost more than the work.
#[inline(always)]
unsafe fn next_of(block: *mut u8) -> *mut u8 {
    // SAFETY: the caller's promise.
    unsafe { block.cast::<*mut u8>().read() }
}

/// Writes it.
///
/// # Safety
/// As for `next_of`.
// Inlined into malloc's and free's fast paths (mem-fast-1): libc is
// built for size, and a call each cost more than the work.
#[inline(always)]
unsafe fn set_next(block: *mut u8, next: *mut u8) {
    // SAFETY: the caller's promise.
    unsafe { block.cast::<*mut u8>().write(next) }
}

/// For each class, the pieces with a block to give.
pub struct Pieces {
    lists: [*mut Piece; CLASSES],
}

// SAFETY: the pieces are reached only through the Pieces (behind the
// caller's lock), whichever thread holds it.
unsafe impl Send for Pieces {}

impl Default for Pieces {
    fn default() -> Self {
        Self::new()
    }
}

impl Pieces {
    pub const fn new() -> Pieces {
        Pieces { lists: [ptr::null_mut(); CLASSES] }
    }

    /// A block of `class`, from the first piece of its class with one to
    /// give - or from a new piece, `new_piece()`'s: PIECE bytes aligned to
    /// PIECE, or null when there is no memory (and then so is this).
    pub fn take(&mut self, class: usize, new_piece: impl FnOnce() -> *mut u8) -> *mut u8 {
        let mut piece = self.lists[class];
        if piece.is_null() {
            let memory = new_piece();
            if memory.is_null() {
                return ptr::null_mut();
            }
            piece = memory.cast::<Piece>();
            // SAFETY: PIECE bytes, aligned for a Piece, ours alone.
            unsafe {
                piece.write(Piece {
                    class,
                    in_use: 0,
                    free: ptr::null_mut(),
                    uncut: memory.add(PIECE_HEADER),
                    previous: ptr::null_mut(),
                    next: ptr::null_mut(),
                });
                self.push(piece);
            }
        }
        // SAFETY: a live piece on its list, so it has room (has_room).
        unsafe {
            let block = if (*piece).free.is_null() {
                let block = (*piece).uncut;
                (*piece).uncut = block.add(class_size(class));
                block
            } else {
                let block = (*piece).free;
                (*piece).free = next_of(block);
                block
            };
            (*piece).in_use += 1;
            if !has_room(piece) {
                self.unlink(piece);
            }
            block
        }
    }

    /// Gives `block` back to its piece - and, if that was the piece's last
    /// block in use and its class has another, the piece to
    /// `release(piece)`, to go back where `new_piece` got it.
    ///
    /// # Safety
    /// `block` was given by `take`, is not in use, and is not given twice.
    pub unsafe fn give(&mut self, block: *mut u8, release: impl FnOnce(*mut u8)) {
        // SAFETY: the caller's promise: the block is in a live piece.
        unsafe {
            let piece = piece_of(block);
            let class = (*piece).class;
            let was_full = !has_room(piece);
            set_next(block, (*piece).free);
            (*piece).free = block;
            (*piece).in_use -= 1;
            if was_full {
                self.push(piece);
            }
            let alone = self.lists[class] == piece && (*piece).next.is_null();
            if (*piece).in_use == 0 && !alone {
                self.unlink(piece);
                release(piece.cast());
            }
        }
    }

    /// How many pieces `class` has with a block to give (for tests).
    pub fn pieces(&self, class: usize) -> usize {
        let mut count = 0;
        let mut piece = self.lists[class];
        while !piece.is_null() {
            count += 1;
            // SAFETY: the list holds live pieces.
            piece = unsafe { (*piece).next };
        }
        count
    }

    /// Puts `piece` at the front of its class's list.
    ///
    /// # Safety
    /// `piece` is a live piece of these, on no list.
    unsafe fn push(&mut self, piece: *mut Piece) {
        // SAFETY: the caller's promise.
        unsafe {
            let class = (*piece).class;
            (*piece).previous = ptr::null_mut();
            (*piece).next = self.lists[class];
            if !self.lists[class].is_null() {
                (*self.lists[class]).previous = piece;
            }
            self.lists[class] = piece;
        }
    }

    /// Takes `piece` off its class's list.
    ///
    /// # Safety
    /// `piece` is a live piece of these, on its list.
    unsafe fn unlink(&mut self, piece: *mut Piece) {
        // SAFETY: the caller's promise.
        unsafe {
            let (previous, next) = ((*piece).previous, (*piece).next);
            if previous.is_null() {
                self.lists[(*piece).class] = next;
            } else {
                (*previous).next = next;
            }
            if !next.is_null() {
                (*next).previous = previous;
            }
            (*piece).previous = ptr::null_mut();
            (*piece).next = ptr::null_mut();
        }
    }
}

/// Whether `piece` has a block to give: one free, or room for one more.
///
/// # Safety
/// `piece` is a live piece.
unsafe fn has_room(piece: *mut Piece) -> bool {
    // SAFETY: the caller's promise.
    unsafe {
        !(*piece).free.is_null() || (*piece).uncut as usize + class_size((*piece).class) <= piece as usize + PIECE
    }
}

/// How many free blocks of `class` a thread keeps: 16 KiB's worth, at
/// least 4 and at most 64.
// Inlined into malloc's and free's fast paths (mem-fast-1): libc is
// built for size, and a call each cost more than the work.
#[inline(always)]
pub const fn cache_limit(class: usize) -> usize {
    let blocks = 16 * 1024 / class_size(class);
    if blocks < 4 {
        4
    } else if blocks > 64 {
        64
    } else {
        blocks
    }
}

#[derive(Clone, Copy)]
struct List {
    first: *mut u8,
    count: usize,
}

/// One thread's free blocks, by class: taken and given with no lock, by
/// that thread alone. Blocks in a cache are still in use as far as their
/// pieces know.
pub struct Cache {
    lists: [List; CLASSES],
}

impl Default for Cache {
    fn default() -> Self {
        Self::new()
    }
}

impl Cache {
    pub const fn new() -> Cache {
        Cache { lists: [List { first: ptr::null_mut(), count: 0 }; CLASSES] }
    }

    /// A free block of `class`, or null if the cache has none.
    #[inline(always)] // (mem-fast-1, as class_of)
    pub fn pop(&mut self, class: usize) -> *mut u8 {
        let list = &mut self.lists[class];
        let block = list.first;
        if !block.is_null() {
            // SAFETY: a block on the list is free and holds the next.
            list.first = unsafe { next_of(block) };
            list.count -= 1;
        }
        block
    }

    /// Keeps `block`, free, if there is room for it; false if not.
    ///
    /// # Safety
    /// `block` is a free block of `class`, on no other list.
    #[inline(always)] // (mem-fast-1, as class_of)
    pub unsafe fn push(&mut self, class: usize, block: *mut u8) -> bool {
        let list = &mut self.lists[class];
        if list.count >= cache_limit(class) {
            return false;
        }
        // SAFETY: the caller's promise.
        unsafe { set_next(block, list.first) };
        list.first = block;
        list.count += 1;
        true
    }

    /// How many it keeps of `class`.
    pub fn count(&self, class: usize) -> usize {
        self.lists[class].count
    }

    /// Fills the cache for `class` with half its limit from `pieces`, and
    /// returns one more: the block malloc wanted. Null if there was no
    /// memory even for that one.
    pub fn refill(&mut self, pieces: &mut Pieces, class: usize, mut new_piece: impl FnMut() -> *mut u8) -> *mut u8 {
        let wanted = pieces.take(class, &mut new_piece);
        if wanted.is_null() {
            return wanted;
        }
        for _ in 0..cache_limit(class) / 2 {
            let block = pieces.take(class, &mut new_piece);
            // SAFETY: a block just taken: free, on no list.
            if block.is_null() || !unsafe { self.push(class, block) } {
                if !block.is_null() {
                    // SAFETY: just taken, given back once.
                    unsafe { pieces.give(block, |_| {}) };
                }
                break;
            }
        }
        wanted
    }

    /// Gives `count` blocks of `class` (or all it has, if fewer) back to
    /// `pieces`; a piece left with none in use goes to `release`.
    pub fn drain(&mut self, pieces: &mut Pieces, class: usize, count: usize, mut release: impl FnMut(*mut u8)) {
        for _ in 0..count {
            let block = self.pop(class);
            if block.is_null() {
                break;
            }
            // SAFETY: a block from the cache: free, of a live piece, on
            // no other list.
            unsafe { pieces.give(block, &mut release) };
        }
    }

    /// Gives every block back: a thread's end.
    pub fn drain_all(&mut self, pieces: &mut Pieces, mut release: impl FnMut(*mut u8)) {
        for class in 1..CLASSES {
            self.drain(pieces, class, usize::MAX, &mut release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{alloc, dealloc, Layout};
    use std::collections::HashSet;

    fn layout() -> Layout {
        Layout::from_size_align(PIECE, PIECE).unwrap()
    }

    /// Pieces from the host's allocator, counted, and given back.
    struct Source {
        live: HashSet<usize>,
        made: usize,
    }

    impl Source {
        fn new() -> Source {
            Source { live: HashSet::new(), made: 0 }
        }
        fn get(&mut self) -> *mut u8 {
            // SAFETY: a non-zero size.
            let piece = unsafe { alloc(layout()) };
            self.live.insert(piece as usize);
            self.made += 1;
            piece
        }
        fn put(&mut self, piece: *mut u8) {
            assert!(self.live.remove(&(piece as usize)), "a piece given back twice, or never made");
            // SAFETY: made by get with this layout.
            unsafe { dealloc(piece, layout()) };
        }
    }

    impl Drop for Source {
        fn drop(&mut self) {
            for &piece in &self.live {
                // SAFETY: made by get, not yet given back.
                unsafe { dealloc(piece as *mut u8, layout()) };
            }
        }
    }

    #[test]
    fn classes_fit_and_waste_at_most_a_quarter() {
        let mut last = 0;
        for class in 1..CLASSES {
            let size = class_size(class);
            assert!(size > last, "classes grow");
            assert_eq!(size % ALIGNMENT, 0);
            assert_eq!(class_of(size), Some(class), "a class's own size is that class");
            last = size;
        }
        assert_eq!(last, LARGEST);
        assert_eq!(class_of(LARGEST + 1), None);
        for whole in 1..=LARGEST {
            let class = class_of(whole).unwrap();
            let size = class_size(class);
            assert!(size >= whole, "{whole} fits");
            assert!(class == 1 || class_size(class - 1) < whole, "{whole}: the smallest that fits");
            if whole > SMALL_MAX {
                assert!(size * 4 <= whole * 5 + 4 * ALIGNMENT, "{whole} in {size}: a quarter at most");
            }
        }
        assert_eq!(class_size(class_of(1025).unwrap()), 1280);
        assert_eq!(class_size(class_of(2049).unwrap()), 2560);
        assert_eq!(CLASSES, 77);
    }

    #[test]
    fn a_piece_holds_its_blocks_apart_and_whole() {
        let mut source = Source::new();
        let mut pieces = Pieces::new();
        for class in [1, 7, 64, 65, 70, 76] {
            let size = class_size(class);
            let per_piece = (PIECE - PIECE_HEADER) / size;
            let mut blocks = Vec::new();
            for _ in 0..per_piece * 2 + 1 {
                let block = pieces.take(class, || source.get());
                assert!(!block.is_null());
                assert_eq!(block as usize % ALIGNMENT, 0);
                // SAFETY: the block just taken.
                unsafe {
                    assert_eq!(class_of_block(block), class);
                    block.write_bytes(class as u8, size);
                }
                blocks.push(block as usize);
            }
            let mut sorted = blocks.clone();
            sorted.sort();
            for pair in sorted.windows(2) {
                assert!(pair[0] + size <= pair[1] || piece_of(pair[0] as *mut u8) != piece_of(pair[1] as *mut u8));
            }
            for &block in &blocks {
                let block = block as *mut u8;
                let piece = piece_of(block) as usize;
                assert!(block as usize >= piece + PIECE_HEADER && block as usize + size <= piece + PIECE);
                // SAFETY: nothing else wrote it.
                assert!(unsafe { core::slice::from_raw_parts(block, size) }.iter().all(|&b| b == class as u8));
            }
            for &block in &blocks {
                // SAFETY: taken above, given once.
                unsafe { pieces.give(block as *mut u8, |piece| source.put(piece)) };
            }
            assert_eq!(pieces.pieces(class), 1, "class {class}: one piece kept, the rest given back");
        }
        assert_eq!(source.live.len(), 6);
    }

    #[test]
    fn a_freed_block_is_the_next_taken() {
        let mut source = Source::new();
        let mut pieces = Pieces::new();
        let a = pieces.take(3, || source.get());
        let b = pieces.take(3, || source.get());
        // SAFETY: taken above, given once.
        unsafe { pieces.give(a, |piece| source.put(piece)) };
        assert_eq!(pieces.take(3, || source.get()), a);
        assert_ne!(pieces.take(3, || source.get()), b);
        assert_eq!(source.made, 1);
    }

    #[test]
    fn take_and_free_one_block_over_and_over_keeps_its_piece() {
        let mut source = Source::new();
        let mut pieces = Pieces::new();
        for _ in 0..1000 {
            let block = pieces.take(10, || source.get());
            // SAFETY: taken just now, given once.
            unsafe { pieces.give(block, |piece| source.put(piece)) };
        }
        assert_eq!(source.made, 1);
    }

    #[test]
    fn no_memory_is_null() {
        let mut pieces = Pieces::new();
        assert!(pieces.take(5, ptr::null_mut).is_null());
        let mut cache = Cache::new();
        assert!(cache.refill(&mut pieces, 5, ptr::null_mut).is_null());
        assert_eq!(cache.count(5), 0);
    }

    #[test]
    fn the_cache_fills_by_half_and_drains_back() {
        let mut source = Source::new();
        let mut pieces = Pieces::new();
        let mut cache = Cache::new();
        let class = 2;
        let limit = cache_limit(class);
        assert_eq!(limit, 64);
        let first = cache.refill(&mut pieces, class, || source.get());
        assert!(!first.is_null());
        assert_eq!(cache.count(class), limit / 2);
        let mut taken = vec![first];
        while cache.count(class) > 0 {
            taken.push(cache.pop(class));
        }
        assert_eq!(taken.len(), limit / 2 + 1);
        assert!(cache.pop(class).is_null());
        for &block in &taken {
            // SAFETY: free blocks of the class, each pushed once.
            assert!(unsafe { cache.push(class, block) });
        }
        // Full: the next one is refused, and free gives half back.
        let extra = pieces.take(class, || source.get());
        for _ in cache.count(class)..limit {
            // SAFETY: as above.
            assert!(unsafe { cache.push(class, pieces.take(class, || source.get())) });
        }
        // SAFETY: as above.
        assert!(!unsafe { cache.push(class, extra) });
        cache.drain(&mut pieces, class, limit / 2, |piece| source.put(piece));
        assert_eq!(cache.count(class), limit / 2);
        // SAFETY: as above.
        assert!(unsafe { cache.push(class, extra) });
        cache.drain_all(&mut pieces, |piece| source.put(piece));
        assert_eq!(cache.count(class), 0);
        // Every block back: the piece has none in use - kept, as its
        // class's only one.
        // SAFETY: the piece is live.
        assert_eq!(unsafe { (*piece_of(first)).in_use }, 0);
        assert_eq!(source.live.len(), 1);
    }

    #[test]
    fn caches_of_two_threads_share_the_pieces() {
        // Blocks taken by one cache and freed into another go back to
        // their own pieces when it drains.
        let mut source = Source::new();
        let mut pieces = Pieces::new();
        let (mut one, mut two) = (Cache::new(), Cache::new());
        let class = class_of(3000).unwrap();
        let mut blocks = Vec::new();
        for _ in 0..40 {
            let block = match one.pop(class) {
                block if !block.is_null() => block,
                _ => one.refill(&mut pieces, class, || source.get()),
            };
            blocks.push(block);
        }
        for block in blocks {
            // SAFETY: taken above, freed once.
            if !unsafe { two.push(class, block) } {
                two.drain(&mut pieces, class, cache_limit(class) / 2, |piece| source.put(piece));
                // SAFETY: as above.
                assert!(unsafe { two.push(class, block) });
            }
        }
        one.drain_all(&mut pieces, |piece| source.put(piece));
        two.drain_all(&mut pieces, |piece| source.put(piece));
        let mut in_use = 0;
        for &piece in &source.live {
            // SAFETY: a live piece.
            in_use += unsafe { (*(piece as *mut Piece)).in_use };
        }
        assert_eq!(in_use, 0);
        assert_eq!(source.live.len(), 1);
    }

    #[test]
    fn new_and_default_are_empty() {
        let pieces = Pieces::default();
        let cache = Cache::default();
        for class in 1..CLASSES {
            assert_eq!(pieces.pieces(class), 0);
            assert_eq!(cache.count(class), 0);
        }
    }

    #[test]
    fn a_cache_keeps_4_to_64_blocks() {
        // 16 KiB's worth, bounded: 64 of the small classes, and 4 of the
        // largest, of which 16 KiB is only two.
        assert_eq!(class_size(CLASSES - 1), LARGEST);
        assert_eq!(cache_limit(1), 64);
        assert_eq!(cache_limit(CLASSES - 1), 4);
        for class in 1..CLASSES {
            assert!((4..=64).contains(&cache_limit(class)));
        }
    }

    #[test]
    fn a_piece_emptied_behind_another_goes_back() {
        // Two pieces of a class, the second taken off the list behind the
        // first: the list stays whole, and only the emptied piece goes.
        let mut source = Source::new();
        let mut pieces = Pieces::new();
        let class = CLASSES - 1;
        let per_piece = (PIECE - PIECE_HEADER) / LARGEST;
        let first: Vec<*mut u8> = (0..per_piece).map(|_| pieces.take(class, || source.get())).collect();
        assert_eq!(pieces.pieces(class), 0, "a full piece is on no list");
        let second = pieces.take(class, || source.get());
        assert_eq!(source.made, 2);
        assert_ne!(piece_of(second), piece_of(first[0]));
        // SAFETY: taken above, given once.
        unsafe { pieces.give(first[0], |piece| source.put(piece)) };
        assert_eq!(pieces.pieces(class), 2, "the first piece in front of the second");
        let mut released = ptr::null_mut();
        // SAFETY: as above.
        unsafe { pieces.give(second, |piece| released = piece) };
        assert_eq!(released, piece_of(second).cast());
        source.put(released);
        assert_eq!(pieces.pieces(class), 1);
        assert_eq!(pieces.take(class, || source.get()), first[0]);
        assert_eq!(source.live.len(), 1);
    }

    #[test]
    fn a_refill_stops_at_a_full_cache_or_the_end_of_memory() {
        let mut source = Source::new();
        let mut pieces = Pieces::new();
        let mut cache = Cache::new();
        let class = CLASSES - 1;
        let limit = cache_limit(class);
        // A full cache: the block for malloc, and the one more taken for
        // the cache goes back to its piece.
        for _ in 0..limit {
            // SAFETY: just taken, pushed once.
            assert!(unsafe { cache.push(class, pieces.take(class, || source.get())) });
        }
        let wanted = cache.refill(&mut pieces, class, || source.get());
        assert!(!wanted.is_null());
        assert_eq!(cache.count(class), limit);
        // SAFETY: the piece is live; limit + 1 in use, the extra one back.
        assert_eq!(unsafe { (*piece_of(wanted)).in_use }, limit + 1);
        // The memory ends during a refill: the piece's last two blocks are
        // malloc's and one for the cache, and no new piece comes.
        let mut empty = Cache::new();
        let per_piece = (PIECE - PIECE_HEADER) / LARGEST;
        assert_eq!(per_piece - (limit + 1), 2);
        let got = empty.refill(&mut pieces, class, ptr::null_mut);
        assert!(!got.is_null());
        assert_eq!(empty.count(class), 1);
        assert_eq!(pieces.pieces(class), 0, "the piece is full");
        assert_eq!(source.made, 1);
        assert!(empty.refill(&mut pieces, class, ptr::null_mut).is_null());
    }
}
