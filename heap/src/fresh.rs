//! Which of a heap's memory has never been handed out, and so is still
//! zero as the kernel gave it (malloc-large-1): a zeroed allocation
//! (calloc, `alloc_zeroed`) from there need write nothing.
//!
//! Why: calloc wrote every byte of every block. Mesa's softpipe callocs
//! 768 blocks of 256 KiB for each context and touches about a quarter of
//! their pages; zeroing them all by hand faulted in, charged and wrote
//! all 200 MB. glibc knows such blocks are fresh - they are mmap'd, or
//! cut from the top of the heap sbrk just gave - and writes nothing.
//! This is the same knowledge for this heap.
//!
//! Each region the heap is given has a mark: everything from it to the
//! region's end has never been inside a block `allocate` returned. The
//! mark only rises - to the end of every block handed out past it - so
//! it is one comparison and one store per allocation.
//!
//! What below the mark has been written is unknown; above it, only one
//! thing can be: the header of the free block that starts at the mark
//! (the heap writes a free block's size and next pointer in its first
//! 16 bytes - `add_region` at the region's start, `allocate` at the end
//! of the block it cuts, which becomes the mark). Every other header the
//! heap writes is at the start of a block that was handed out, or of a
//! free block that starts at or below the mark. So a block starting at
//! or above the mark is zero but for its first UNIT bytes if it starts
//! exactly at the mark - `take` says so, and the caller zeroes those.
//!
//! Regions not in the table (more than REGIONS) are never fresh: a
//! zeroed allocation there is written by hand, as before.

use crate::UNIT;

/// The regions followed. A user heap's regions double in size from 1
/// MiB (or are swap pieces of 64 MiB): 128 cover far more than a
/// program's 4 GiB.
pub const REGIONS: usize = 128;

#[derive(Clone, Copy)]
struct Region {
    start: usize,
    end: usize,
    /// Everything from here to `end` has never been handed out.
    mark: usize,
}

pub struct Fresh {
    regions: [Region; REGIONS],
    count: usize,
}

impl Fresh {
    pub const fn new() -> Fresh {
        Fresh { regions: [Region { start: 0, end: 0, mark: 0 }; REGIONS], count: 0 }
    }

    /// A region just given to the heap, all of it zero (`start..start +
    /// size`, as given to `Heap::add_region`). Not followed if the table
    /// is full.
    pub fn add(&mut self, start: usize, size: usize) {
        if self.count < REGIONS {
            self.regions[self.count] = Region { start, end: start.saturating_add(size), mark: start };
            self.count += 1;
        }
    }

    /// A block of `bytes` at `start` the heap has just handed out (the
    /// bytes it really takes: `crate::block_bytes`): whether all of it
    /// is still as the kernel gave it - zero - but for its first UNIT
    /// bytes, which the caller of a zeroed allocation must write. Raises
    /// the region's mark past it either way.
    pub fn take(&mut self, start: usize, bytes: usize) -> bool {
        let end = start.saturating_add(bytes);
        // The newest region first: where a growing heap cuts most.
        for region in self.regions[..self.count].iter_mut().rev() {
            if start >= region.start && start < region.end {
                let fresh = start >= region.mark;
                region.mark = region.mark.max(end);
                return fresh;
            }
        }
        false
    }

    /// The bytes at the start of a fresh block that may not be zero.
    pub const HEADER: usize = UNIT;
}

impl Default for Fresh {
    fn default() -> Fresh {
        Fresh::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{block_bytes, Heap};
    use core::alloc::Layout;

    /// The heap over zeroed memory, allocating, writing every byte of
    /// what it hands out, and freeing, at random, with alignments up to
    /// a page: whenever `take` says a block is fresh, every byte of it
    /// past its first UNIT is zero. And it says so often enough to
    /// matter.
    #[test]
    fn a_fresh_block_is_zero() {
        const SIZE: usize = 1 << 22;
        const SECOND: usize = 1 << 20;
        let layout = Layout::from_size_align(SIZE + SECOND, 4096).unwrap();
        // Zeroed, as the kernel's pages are.
        let memory = unsafe { std::alloc::alloc_zeroed(layout) };
        let base = memory as usize;
        let mut heap = Heap::empty();
        let mut fresh = Fresh::new();
        // Two regions, apart, as the user heap's are (a guard page between).
        unsafe { heap.add_region(base, SIZE - 4096) };
        fresh.add(base, SIZE - 4096);
        let mut seed = 0x0123_4567_89ab_cdefu64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut live: Vec<(*mut u8, Layout)> = Vec::new();
        let (mut fresh_count, mut checked_bytes) = (0, 0usize);
        for round in 0..20000 {
            if round == 5000 {
                unsafe { heap.add_region(base + SIZE, SECOND) };
                fresh.add(base + SIZE, SECOND);
            }
            if live.is_empty() || random() % 3 != 0 {
                let size = match random() % 4 {
                    0 => 1 + (random() as usize) % 64,
                    1 => 1 + (random() as usize) % 4096,
                    _ => 1 + (random() as usize) % 60000,
                };
                let align = 16 << (random() % 9);
                let l = Layout::from_size_align(size, align).unwrap();
                let Some(p) = heap.allocate(l) else { continue };
                if fresh.take(p as usize, block_bytes(&l)) {
                    fresh_count += 1;
                    let bytes = unsafe { std::slice::from_raw_parts(p, size) };
                    assert!(bytes.iter().skip(Fresh::HEADER).all(|&b| b == 0), "round {round}: a fresh block not zero");
                    checked_bytes += size;
                }
                // The program writes all of it.
                unsafe { p.write_bytes(0xa5, size) };
                live.push((p, l));
            } else {
                let (p, l) = live.swap_remove((random() as usize) % live.len());
                unsafe { heap.deallocate(p, l) };
            }
        }
        assert!(fresh_count > 100 && checked_bytes > 1 << 20, "fresh blocks: {fresh_count}, {checked_bytes} bytes");
        for (p, l) in live {
            unsafe { heap.deallocate(p, l) };
        }
        unsafe { std::alloc::dealloc(memory, layout) };
    }

    /// `Fresh::default()` is `Fresh::new()`: an empty table, so nothing
    /// is fresh until a region is added (heap-coverage-1: the impl, there
    /// for clippy's `new_without_default`, was never run). And a region's
    /// edges: its end is not in it, and one reaching the top of the
    /// address space ends there rather than wrapping to a small number
    /// (which would put no block in it), as does a block's end.
    #[test]
    fn the_default_follows_nothing_and_regions_end_where_they_say() {
        let mut fresh = Fresh::default();
        assert!(!fresh.take(0, 16), "no region yet");
        assert!(!fresh.take(0x10000, 16), "no region yet");
        fresh.add(0x10000, 0x1000);
        assert!(!fresh.take(0x11000, 16), "the region's end is past it");
        assert!(fresh.take(0x10ff0, 16), "its last unit, past the mark");
        assert!(!fresh.take(0x10000, 16), "below the mark the last unit raised");

        let top = usize::MAX - 0xfff;
        fresh.add(top, 0x2000);
        assert!(fresh.take(top, 0x100), "a region whose end saturates");
        assert!(fresh.take(top + 0x800, usize::MAX), "a block whose end saturates");
        assert!(!fresh.take(usize::MAX - 16, 16), "the mark is at the top");
    }

    #[test]
    fn the_mark_rises_and_unknown_regions_are_never_fresh() {
        let mut fresh = Fresh::new();
        assert!(!fresh.take(0x1000, 16), "no region yet");
        fresh.add(0x10000, 0x10000);
        assert!(fresh.take(0x10000, 0x100));
        assert!(!fresh.take(0x10000, 0x100), "handed out once already");
        assert!(fresh.take(0x10200, 0x100), "past the mark, a gap before it");
        assert!(!fresh.take(0x10100, 0x10), "below the mark");
        assert!(fresh.take(0x10300, 0x10));
        assert!(!fresh.take(0x10300, 0x10), "16 bytes below the mark");
        assert!(!fresh.take(0x20000, 0x10), "past the region's end");
        for n in 1..REGIONS {
            fresh.add(0x100000 * (n + 1), 0x1000);
        }
        assert!(fresh.take(0x10400, 0x10), "an older region, below the newer ones, still followed");
        fresh.add(0x9000_0000, 0x1000);
        assert!(!fresh.take(0x9000_0000, 0x10), "the table was full: not followed");
        assert!(fresh.take(0x100000 * REGIONS, 0x10));
    }
}
