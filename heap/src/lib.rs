//! A heap: the memory behind `Box`, `Vec` and `String`.
//!
//! The same allocator serves the kernel and every user program. It does
//! not know where its memory comes from - it is handed regions with
//! `add_region` and carves them up:
//!
//!   - the kernel maps fresh frames at the end of its heap area (mm.rs)
//!   - a user program creates a memory object and maps it (the `taaj`
//!     runtime)
//!
//! Pure logic over addresses, so it is tested here, on the host.
//!
//! A linked-list allocator. The free memory is a list of blocks, each
//! storing its own size and a pointer to the next one *inside the free
//! memory itself*, so the list costs nothing beyond the memory it
//! describes:
//!
//!   free block:  [ size | next | ...unused... ]
//!
//! - allocate: walk the list, take the first block big enough (first
//!   fit), and give back whatever is left over at either end.
//! - deallocate: put the block back in address order, and merge it with
//!   the blocks just before and after it if they touch. Without merging,
//!   the heap would end up as many small blocks no larger request fits.
//!
//! Everything is in 16-byte units, and no block is smaller than 16
//! bytes, the size of the header. So any leftover is 0 bytes or big
//! enough to be a block of its own - there are no unusable slivers.
//!
//! Simple and fully understandable, at the cost of O(n) operations. A
//! slab allocator for the kernel's common fixed-size objects can sit on
//! top later; this remains the general-purpose fallback.

#![cfg_attr(not(test), no_std)]

pub mod fresh;
pub mod magazines;
pub mod pieces;

use core::alloc::Layout;
use core::ptr;

/// Allocation granularity, and the smallest block.
pub const UNIT: usize = 16;

#[repr(C)]
struct FreeBlock {
    size: usize,
    next: *mut FreeBlock,
}

const _: () = assert!(core::mem::size_of::<FreeBlock>() <= UNIT);

const fn round_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

/// The bytes a block of `layout` really takes in the heap (for
/// `fresh::Fresh::take`, malloc-large-1).
pub fn block_bytes(layout: &Layout) -> usize {
    block_size(layout)
}

/// The size a request really takes, so `allocate` and `deallocate`
/// always agree on it.
fn block_size(layout: &Layout) -> usize {
    round_up(layout.size().max(UNIT), UNIT)
}

/// The whole pages of a free block that a freed range lets go of:
/// those inside `merged` (the free block `deallocate` returned) less its
/// first UNIT bytes - the free list's header, which stays - that the
/// freed range `freed` covers at least partly. (start, length), or None
/// if there is not one whole page. Only what was just freed is looked
/// at: the rest of the block was given back when it was freed, so a big
/// free block is not walked again on every free beside it.
pub fn pages_to_give_back(merged: (usize, usize), freed: (usize, usize), page: usize) -> Option<(usize, usize)> {
    let inside_start = round_up(merged.0 + UNIT, page);
    let inside_end = (merged.0 + merged.1) & !(page - 1);
    let start = inside_start.max(freed.0 & !(page - 1));
    let end = inside_end.min(round_up(freed.0 + freed.1, page));
    (end > start).then(|| (start, end - start))
}

pub struct Heap {
    /// The lowest free block; the list is sorted by address.
    head: *mut FreeBlock,
    used: usize,
    total: usize,
}

// SAFETY: the raw pointers are into memory the Heap owns outright; it is
// sound to move it to another CPU (it will always be behind a lock).
unsafe impl Send for Heap {}

impl Heap {
    pub const fn empty() -> Heap {
        Heap { head: ptr::null_mut(), used: 0, total: 0 }
    }

    /// Gives the heap the memory `start..start + size` to allocate from.
    ///
    /// # Safety
    /// The range must be valid, writable, unused by anything else, and
    /// stay so for as long as the heap exists.
    pub unsafe fn add_region(&mut self, start: usize, size: usize) {
        let aligned = round_up(start, UNIT);
        let end = (start + size) & !(UNIT - 1);
        if end <= aligned {
            return;
        }
        self.total += end - aligned;
        self.insert(aligned, end - aligned);
    }

    /// Bytes handed out, in whole units.
    pub fn used(&self) -> usize {
        self.used
    }

    /// Bytes the heap manages, used or free.
    pub fn total(&self) -> usize {
        self.total
    }

    /// The number of free blocks - a measure of fragmentation.
    pub fn free_blocks(&self) -> usize {
        let mut count = 0;
        let mut block = self.head;
        while !block.is_null() {
            count += 1;
            // SAFETY: every block in the list is a valid FreeBlock.
            block = unsafe { (*block).next };
        }
        count
    }

    /// Memory for `layout`, or None if no free block fits.
    pub fn allocate(&mut self, layout: Layout) -> Option<*mut u8> {
        let size = block_size(&layout);
        let align = layout.align().max(UNIT);

        // `link` is the pointer that points at `block`: the head, or the
        // previous block's `next`. Rewriting it is how a block leaves the
        // list.
        let mut link: *mut *mut FreeBlock = &mut self.head;
        // SAFETY: `link` always points at a live list pointer, and every
        // block in the list is a valid FreeBlock inside memory the heap
        // owns, as add_region and deallocate promise.
        unsafe {
            while !(*link).is_null() {
                let block = *link;
                let block_start = block as usize;
                let block_end = block_start + (*block).size;

                let start = round_up(block_start, align);
                let end = start + size;
                if end > block_end {
                    link = &mut (*block).next;
                    continue;
                }

                // Fits. Up to two leftovers, each 0 or >= UNIT bytes:
                //   front: block_start..start (alignment padding)
                //   tail:  end..block_end
                let next = (*block).next;
                let tail = block_end - end;
                let after = if tail > 0 {
                    let rest = end as *mut FreeBlock;
                    rest.write(FreeBlock { size: tail, next });
                    rest
                } else {
                    next
                };
                if start > block_start {
                    // The block stays in the list, shortened to the front.
                    (*block).size = start - block_start;
                    (*block).next = after;
                } else {
                    *link = after;
                }
                self.used += size;
                return Some(start as *mut u8);
            }
        }
        None
    }

    /// Returns memory from `allocate`. Returns the free block it is now
    /// part of, merged with its neighbours: (start, size). A user
    /// program's heap gives the whole pages inside it back to the kernel
    /// (MEMORY_DISCARD) - all but the block's first UNIT bytes, where
    /// the free list's header lives.
    ///
    /// # Safety
    /// `pointer` must have come from `allocate` on this heap with the same
    /// `layout`, and not been freed since.
    pub unsafe fn deallocate(&mut self, pointer: *mut u8, layout: Layout) -> (usize, usize) {
        let size = block_size(&layout);
        self.used -= size;
        self.insert(pointer as usize, size)
    }

    /// Takes a free tail off the heap: if the last free block reaches
    /// `end` (the heap's end), the whole pages of it that are not its
    /// first page - or all of it, if it starts on a page - stop being the
    /// heap's, when they are at least `at_least` bytes. Returns the new
    /// end; what lies between it and `end` is no longer the heap's to
    /// hand out, so the caller may unmap it (TheTaaJ K85, the kernel's
    /// heap giving back what it does not use).
    pub fn release_tail(&mut self, end: usize, page: usize, at_least: usize) -> Option<usize> {
        // SAFETY: as for `allocate`: the list's blocks are valid FreeBlocks.
        unsafe {
            let mut link: *mut *mut FreeBlock = &mut self.head;
            while !(*link).is_null() && !(**link).next.is_null() {
                link = &mut (**link).next;
            }
            let last = *link;
            if last.is_null() {
                return None;
            }
            let start = last as usize;
            if start + (*last).size != end {
                return None;
            }
            let new_end = round_up(start, page);
            if end <= new_end || end - new_end < at_least {
                return None;
            }
            if new_end == start {
                *link = ptr::null_mut();
            } else {
                (*last).size = new_end - start;
            }
            self.total -= end - new_end;
            Some(new_end)
        }
    }

    /// Adds `start..start + size` to the free list, in address order,
    /// merging it with any neighbour it touches; the merged block.
    unsafe fn insert(&mut self, start: usize, size: usize) -> (usize, usize) {
        let end = start + size;

        // Find the last block before `start` (or none).
        let mut previous: *mut FreeBlock = ptr::null_mut();
        let mut next = self.head;
        while !next.is_null() && (next as usize) < start {
            previous = next;
            next = (*next).next;
        }

        // Two blocks overlapping means a double free or a corrupted list;
        // catch it here instead of handing the same memory out twice.
        if !previous.is_null() {
            assert!(previous as usize + (*previous).size <= start, "heap: double free at {start:#x}");
        }
        if !next.is_null() {
            assert!(end <= next as usize, "heap: double free at {start:#x}");
        }

        // Merge with the following block?
        let (size, following) = if !next.is_null() && next as usize == end {
            (size + (*next).size, (*next).next)
        } else {
            (size, next)
        };

        // Merge with the preceding block?
        if !previous.is_null() && previous as usize + (*previous).size == start {
            (*previous).size += size;
            (*previous).next = following;
            return (previous as usize, (*previous).size);
        }

        let block = start as *mut FreeBlock;
        block.write(FreeBlock { size, next: following });
        if previous.is_null() {
            self.head = block;
        } else {
            (*previous).next = block;
        }
        (start, size)
    }
}

/// The whole pages inside `start..start + length`: (the first one's
/// address, their bytes), or None if not one page lies wholly inside.
/// `page` is a power of two. (malloc-large-1: what calloc may have the
/// kernel zero, `zero`.)
pub fn pages_inside(start: usize, length: usize, page: usize) -> Option<(usize, usize)> {
    let end = start.checked_add(length)? & !(page - 1);
    let first = start.checked_add(page - 1)? & !(page - 1);
    (end > first).then(|| (first, end - first))
}

/// Zeroes `start..start + length` (calloc's big blocks, malloc-large-1):
/// the whole pages inside by `discard(first, bytes)` - the kernel's
/// MEMORY_DISCARD, after which each page is zero at its next touch and
/// costs nothing until then - and the bytes either side of them by hand.
/// If `discard` says it did not (false), those pages are written with
/// zeros too.
///
/// Why: a big block that was handed out before (and so is not fresh,
/// `fresh`) written with zeros has every page faulted in, charged and
/// written, though the program may touch a few - and a page a big free
/// gave back already is zeroed twice, by the kernel and then here. glibc
/// gives a big calloc fresh pages and writes nothing; this does the
/// same for a block of the heap.
///
/// # Safety
/// `start..start + length` is writable memory no one else uses, and
/// `discard` touches nothing outside the range it is given.
pub unsafe fn zero(start: *mut u8, length: usize, page: usize, discard: impl FnOnce(usize, usize) -> bool) {
    let at = start as usize;
    let Some((first, bytes)) = pages_inside(at, length, page) else {
        // SAFETY: the caller's promise.
        unsafe { ptr::write_bytes(start, 0, length) };
        return;
    };
    // SAFETY: both edges, and the pages if they were not discarded, lie
    // in the caller's range: `first..first + bytes` is inside it.
    unsafe {
        ptr::write_bytes(start, 0, first - at);
        let end = first + bytes;
        ptr::write_bytes(end as *mut u8, 0, at + length - end);
        if !discard(first, bytes) {
            ptr::write_bytes(first as *mut u8, 0, bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A heap over `size` bytes of leaked, 4096-aligned host memory.
    /// The memory a test's heap manages, given back when the test ends.
    /// (It was leaked, which Miri reports as an error - K187.) Bound to a
    /// name in each test, not `_`, so that it lives as long as the test.
    struct Backing(*mut u8, Layout);

    impl Drop for Backing {
        fn drop(&mut self) {
            // SAFETY: allocated with this layout by `heap`, given back once.
            unsafe { std::alloc::dealloc(self.0, self.1) };
        }
    }

    fn heap(size: usize) -> (Heap, usize, Backing) {
        let layout = Layout::from_size_align(size, 4096).unwrap();
        // SAFETY: a non-zero size.
        let memory = unsafe { std::alloc::alloc(layout) };
        let mut heap = Heap::empty();
        // SAFETY: `size` bytes, just allocated, used by nothing else.
        unsafe { heap.add_region(memory as usize, size) };
        (heap, memory as usize, Backing(memory, layout))
    }

    #[test]
    fn a_free_tail_is_given_back() {
        const P: usize = 4096;
        let (mut h, start, _backing) = heap(16 * P);
        let used = Layout::from_size_align(P, 8).unwrap();
        let end = start + 16 * P;
        let a = h.allocate(used).unwrap();
        // Everything after the first page is free, from a page on: all
        // 15 pages released.
        assert_eq!(h.release_tail(end, P, P), Some(start + P));
        assert_eq!(h.total(), P);
        // Nothing free is left to give back.
        assert_eq!(h.release_tail(start + P, P, P), None);
        // Freed, the heap's one block starts on a page: all of it goes.
        unsafe { h.deallocate(a, used) };
        assert_eq!(h.release_tail(start + P, P, P), Some(start));
        assert_eq!(h.total(), 0);
        assert_eq!(h.free_blocks(), 0);
        // Given more, it works as before.
        unsafe { h.add_region(start, 4 * P) };
        assert!(h.allocate(Layout::from_size_align(3 * P, 8).unwrap()).is_some());
        // A block starting inside a page keeps that page (its header).
        let (mut h, start, _backing) = heap(4 * P);
        let small = Layout::from_size_align(64, 8).unwrap();
        let _kept = h.allocate(small).unwrap();
        assert_eq!(h.release_tail(start + 4 * P, P, P), Some(start + P), "the first page holds what is in use");
        // A tail that does not reach the end is left alone.
        let (mut h, start, _backing) = heap(8 * P);
        let most = Layout::from_size_align(7 * P + 64, 8).unwrap();
        let first = h.allocate(most).unwrap();
        assert_eq!(h.release_tail(start + 8 * P, P, P), None, "only a part of a page is free");
        unsafe { h.deallocate(first, most) };
        assert_eq!(h.release_tail(start + 8 * P, P, 16 * P), None, "less than asked for");
    }

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    #[test]
    fn allocates_from_the_start_and_frees_back_to_one_block() {
        let (mut h, base, _memory) = heap(4096);
        let a = h.allocate(layout(100, 8)).unwrap();
        assert_eq!(a as usize, base);
        assert_eq!(h.used(), 112, "100 rounds up to 7 units");

        let b = h.allocate(layout(16, 8)).unwrap();
        assert_eq!(b as usize, base + 112);

        unsafe {
            h.deallocate(a, layout(100, 8));
            h.deallocate(b, layout(16, 8));
        }
        assert_eq!(h.used(), 0);
        assert_eq!(h.free_blocks(), 1, "everything merged back");
    }

    #[test]
    fn honours_large_alignment_and_keeps_the_padding() {
        let (mut h, base, _memory) = heap(8192);
        let small = h.allocate(layout(16, 16)).unwrap();
        let page = h.allocate(layout(64, 4096)).unwrap();
        assert_eq!(page as usize % 4096, 0);
        assert_eq!(page as usize, base + 4096);
        // The padding between them is still free: a small request uses it.
        let filler = h.allocate(layout(32, 16)).unwrap();
        assert_eq!(filler as usize, base + 16);
        unsafe {
            h.deallocate(small, layout(16, 16));
            h.deallocate(page, layout(64, 4096));
            h.deallocate(filler, layout(32, 16));
        }
        assert_eq!(h.free_blocks(), 1);
    }

    #[test]
    fn reports_exhaustion() {
        let (mut h, _, _memory) = heap(4096);
        assert!(h.allocate(layout(4096, 16)).is_some());
        assert!(h.allocate(layout(16, 16)).is_none());
    }

    /// A region too small to hold one whole 16-byte unit once its ends
    /// are rounded in (heap-coverage-1: `add_region`'s early return, never
    /// run before) adds nothing: no bytes counted, no empty free block in
    /// the list (which `allocate` and `insert` would then walk), and
    /// nothing handed out from it.
    #[test]
    fn a_region_without_a_whole_unit_adds_nothing() {
        let page = Layout::from_size_align(4096, 4096).unwrap();
        // SAFETY: a non-zero size.
        let memory = unsafe { std::alloc::alloc(page) };
        let _backing = Backing(memory, page);
        let base = memory as usize;
        let mut h = Heap::empty();
        // SAFETY: inside the 4096 bytes just allocated.
        unsafe {
            h.add_region(base + 1, 30); // rounds to base+16..base+16
            h.add_region(base + 64, 15); // rounds to base+64..base+64
            h.add_region(base + 128, 0);
        }
        assert_eq!(h.total(), 0);
        assert_eq!(h.free_blocks(), 0, "an empty block was put in the list");
        assert!(h.allocate(layout(16, 16)).is_none());
        // One byte more and the first holds exactly one unit.
        unsafe { h.add_region(base + 1, 31) };
        assert_eq!(h.total(), UNIT);
        assert_eq!(h.allocate(layout(16, 16)).map(|p| p as usize), Some(base + 16));
    }

    /// `release_tail` with no free block, and with a last free block that
    /// ends before the heap does (heap-coverage-1: its first two Nones,
    /// the second never run before); and with free blocks before the
    /// last: the walk goes past them (never run before either) to the one
    /// at the heap's end, and leaves them be.
    #[test]
    fn a_free_tail_is_found_past_the_other_free_blocks() {
        const P: usize = 4096;
        let (mut h, start, _backing) = heap(4 * P);
        let all = layout(4 * P, 16);
        let whole = h.allocate(all).unwrap();
        assert_eq!(h.free_blocks(), 0);
        assert_eq!(h.release_tail(start + 4 * P, P, P), None, "nothing free");
        assert_eq!(h.total(), 4 * P);
        unsafe { h.deallocate(whole, all) };
        // The last free block ends before the heap does: what follows it
        // is in use, so there is no free tail.
        let (one, three) = (layout(P, 16), layout(3 * P, 16));
        let first = h.allocate(one).unwrap();
        let _rest = h.allocate(three).unwrap();
        unsafe { h.deallocate(first, one) };
        assert_eq!(h.free_blocks(), 1);
        assert_eq!(h.release_tail(start + 4 * P, P, P), None, "the free block is not at the end");
        assert_eq!(h.total(), 4 * P);
        assert_eq!(h.free_blocks(), 1);

        let (mut h, start, _backing) = heap(16 * P);
        let page = layout(P, 16);
        let a = h.allocate(page).unwrap();
        let _b = h.allocate(page).unwrap();
        let c = h.allocate(page).unwrap();
        let _d = h.allocate(page).unwrap();
        unsafe {
            h.deallocate(a, page);
            h.deallocate(c, page);
        }
        // Free: a, c, and the tail from 4 pages on - three blocks.
        assert_eq!(h.free_blocks(), 3);
        assert_eq!(h.release_tail(start + 16 * P, P, P), Some(start + 4 * P));
        assert_eq!(h.total(), 4 * P);
        assert_eq!(h.free_blocks(), 2, "a and c were taken too");
        // a and c are still the heap's to hand out, first fit first.
        assert_eq!(h.allocate(page).map(|p| p as usize), Some(start));
        assert_eq!(h.allocate(page).map(|p| p as usize), Some(start + 2 * P));
        assert!(h.allocate(page).is_none());
    }

    #[test]
    fn the_pages_a_free_lets_go_of() {
        const P: usize = 4096;
        // A block freed alone, page-aligned: all its pages but the one
        // holding the free list's header.
        assert_eq!(pages_to_give_back((0x10000, 16 * P), (0x10000, 16 * P), P), Some((0x10000 + P, 15 * P)));
        // Freed beside a big free block it joined: only around what was
        // freed, the rest of the block having gone back already.
        assert_eq!(pages_to_give_back((0x10000, 100 * P), (0x10000 + 50 * P, 8 * P), P), Some((0x10000 + 50 * P, 8 * P)));
        // Not page-aligned: the pages it touches that are wholly free.
        assert_eq!(pages_to_give_back((0x10000, 100 * P), (0x10000 + 50 * P + 8, 2 * P), P), Some((0x10000 + 50 * P, 3 * P)));
        // The block ends mid-page: that page stays.
        assert_eq!(pages_to_give_back((0x10000, 3 * P + 100), (0x10000, 3 * P + 100), P), Some((0x10000 + P, 2 * P)));
        // Less than a whole page: nothing.
        assert_eq!(pages_to_give_back((0x10000 + 8, 2 * P), (0x10000 + 8, 2 * P), P), Some((0x10000 + P, P)));
        assert_eq!(pages_to_give_back((0x10000, P + 16), (0x10000, P + 16), P), None);
    }

    #[test]
    fn deallocate_says_which_free_block_the_memory_joined() {
        let (mut heap, base, _memory) = heap(4096);
        let layout = Layout::from_size_align(256, 16).unwrap();
        let a = heap.allocate(layout).unwrap() as usize;
        let b = heap.allocate(layout).unwrap() as usize;
        let c = heap.allocate(layout).unwrap() as usize;
        assert_eq!((a, b, c), (base, base + 256, base + 512));
        // Alone between two blocks in use: itself.
        assert_eq!(unsafe { heap.deallocate(b as *mut u8, layout) }, (b, 256));
        // Then a, before it: the two together, from a.
        assert_eq!(unsafe { heap.deallocate(a as *mut u8, layout) }, (a, 512));
        // Then c: all of the heap, one block.
        assert_eq!(unsafe { heap.deallocate(c as *mut u8, layout) }, (base, 4096));
    }

    #[test]
    fn merges_with_both_neighbours() {
        let (mut h, _, _memory) = heap(4096);
        let l = layout(64, 16);
        let blocks: Vec<_> = (0..4).map(|_| h.allocate(l).unwrap()).collect();
        unsafe {
            h.deallocate(blocks[0], l);
            h.deallocate(blocks[2], l);
            assert_eq!(h.free_blocks(), 3); // [0], [2], and the tail
            h.deallocate(blocks[1], l); // joins [0] and [2]
            assert_eq!(h.free_blocks(), 2);
            h.deallocate(blocks[3], l); // joins that with the tail
        }
        assert_eq!(h.free_blocks(), 1);
    }

    #[test]
    fn separate_regions_stay_separate_until_they_touch() {
        let (mut h, base, _memory) = heap(4096);
        let (_, other, _other_memory) = heap(4096);
        unsafe { h.add_region(other, 4096) };
        assert_eq!(h.total(), 8192);
        // A request bigger than either region cannot be satisfied,
        // unless the regions happen to be adjacent.
        let adjacent = other == base + 4096 || base == other + 4096;
        assert_eq!(h.allocate(layout(6000, 16)).is_some(), adjacent);
    }

    #[test]
    #[should_panic(expected = "double free")]
    fn double_free_is_caught() {
        let (mut h, _, _memory) = heap(4096);
        let l = layout(32, 16);
        let a = h.allocate(l).unwrap();
        let _b = h.allocate(l).unwrap();
        unsafe {
            h.deallocate(a, l);
            h.deallocate(a, l);
        }
    }

    /// Thousands of random allocations and frees, checking that no two
    /// live allocations overlap, that each keeps the bytes written to it,
    /// and that freeing everything restores a single block.
    #[test]
    fn randomized_stress() {
        const SIZE: usize = 256 * 1024;
        let (mut h, base, _memory) = heap(SIZE);
        let mut live: Vec<(*mut u8, Layout, u8)> = Vec::new();
        // xorshift: deterministic, so any failure reproduces.
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };

        // Under Miri, which checks every memory access as it interprets
        // them, 400 rounds already go through every path; 20000 would take
        // an hour (K187).
        let rounds = if cfg!(miri) { 400 } else { 20_000 };
        for round in 0..rounds {
            if live.is_empty() || random() % 3 != 0 {
                let size = 1 + (random() % 2048) as usize;
                let align = 1 << (random() % 13); // 1 .. 4096
                let l = layout(size, align);
                if let Some(p) = h.allocate(l) {
                    let address = p as usize;
                    assert_eq!(address % align, 0);
                    assert!(address >= base && address + size <= base + SIZE);
                    for &(other, ol, _) in &live {
                        let o = other as usize;
                        assert!(address + size <= o || o + ol.size() <= address, "overlap");
                    }
                    let tag = round as u8;
                    unsafe { p.write_bytes(tag, size) };
                    live.push((p, l, tag));
                }
            } else {
                let victim = live.swap_remove((random() as usize) % live.len());
                let (p, l, tag) = victim;
                for i in 0..l.size() {
                    assert_eq!(unsafe { *p.add(i) }, tag, "allocation was overwritten");
                }
                unsafe { h.deallocate(p, l) };
            }
        }

        for (p, l, _) in live.drain(..) {
            unsafe { h.deallocate(p, l) };
        }
        assert_eq!(h.used(), 0);
        assert_eq!(h.free_blocks(), 1);
        assert_eq!(h.allocate(layout(SIZE, 16)).map(|p| p as usize), Some(base));
    }

    #[test]
    fn the_pages_wholly_inside_a_block() {
        const P: usize = 4096;
        assert_eq!(pages_inside(0x10000, 4 * P, P), Some((0x10000, 4 * P)));
        assert_eq!(pages_inside(0x10010, 4 * P, P), Some((0x10000 + P, 3 * P)), "the first and last partly");
        assert_eq!(pages_inside(0x10010, 2 * P - 16, P), Some((0x10000 + P, P)), "ends on a page's end");
        assert_eq!(pages_inside(0x10010, 2 * P - 17, P), None, "one byte short of a whole page");
        assert_eq!(pages_inside(0x10000, P - 1, P), None);
        assert_eq!(pages_inside(0x10000, 0, P), None);
        assert_eq!(pages_inside(usize::MAX - 10, 100, P), None, "past the address space");
    }

    /// zero(), at random places and lengths in memory full of 0x5a: the
    /// block all zero, every byte around it as it was; the pages it hands
    /// to `discard` wholly inside the block, and zeroed whether discard
    /// does it (as the kernel would) or says it could not.
    #[test]
    fn zero_writes_the_block_and_nothing_else() {
        const P: usize = 4096;
        const SIZE: usize = 64 * P;
        let layout = Layout::from_size_align(SIZE, P).unwrap();
        let memory = unsafe { std::alloc::alloc(layout) };
        let _backing = Backing(memory, layout);
        let base = memory as usize;
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut discarded = 0;
        for round in 0..4000 {
            unsafe { memory.write_bytes(0x5a, SIZE) };
            let offset = (random() as usize) % (SIZE / 2);
            // Mostly small, some many pages: both of zero's ways.
            let length = match round % 3 {
                0 => (random() as usize) % (2 * P),
                _ => (random() as usize) % (SIZE / 2),
            };
            let works = round % 5 != 0;
            let start = base + offset;
            unsafe {
                zero(memory.add(offset), length, P, |first, bytes| {
                    assert!(first >= start && first + bytes <= start + length, "a page outside the block");
                    assert!(first % P == 0 && bytes % P == 0 && bytes > 0);
                    if works {
                        (first as *mut u8).write_bytes(0, bytes);
                        discarded += 1;
                    } else {
                        // The kernel refused: the bytes are left as they were.
                    }
                    works
                })
            };
            let bytes = unsafe { std::slice::from_raw_parts(memory, SIZE) };
            assert!(bytes[offset..offset + length].iter().all(|&b| b == 0), "round {round}: not all zero");
            assert!(bytes[..offset].iter().all(|&b| b == 0x5a), "round {round}: before the block written");
            assert!(bytes[offset + length..].iter().all(|&b| b == 0x5a), "round {round}: after the block written");
        }
        assert!(discarded > 1000, "the pages' way was taken: {discarded}");
    }
}
