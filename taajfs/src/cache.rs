//! A block cache: recently used blocks kept in memory, in front of a
//! slower device.
//!
//! A file system reads the same few blocks over and over - the
//! superblock's tree, the directory, a file's inode - for every request
//! it serves. With a disk behind it, each of those reads is a round trip
//! to the driver and the device. The cache answers them from memory.
//!
//! Two rules keep it honest:
//!
//!   - Reads: a block is in the cache only if it was read from the
//!     device, or written - so what the cache says is what the device
//!     holds, or will once it has the writes held here.
//!   - Writes are held ("write-back", J78) until a flush, which writes
//!     them all - in runs of neighbouring blocks, one request a run and
//!     several at once where the device can - and only then flushes the
//!     device. TaajFS's promise depends on an order: every block of a
//!     change on the disk before the superblock that points to them. The
//!     volume keeps it with flushes - it flushes before it writes a
//!     superblock and after - so writes held between two flushes may go
//!     in any order, and are: sorted and merged. (Until J78 every write
//!     went through at once, one request a block: a commit of forty new
//!     blocks was forty round trips, each waited for.)
//!   - A block held to be written is never let go unwritten: a full
//!     cache of them writes them all to make room. A write that fails is
//!     the flush's error - the volume's change fails, and commits
//!     nothing - and what it held is forgotten: what the device has
//!     there is not known, and none of it is in a committed tree.
//!
//! This is safe only while nothing else writes the device. In TheTaaJ
//! the file service is the only process holding the disk's read-write
//! channel, so it is.
//!
//! A block read with a check (`read_checked_block`) is summed once: the
//! check it matched is kept with it until its bytes change here (a write)
//! or it is let go, and a read with the same check sums nothing (J115).
//! A block let go and read again from the device is summed again - the
//! check is for what the device holds, and this cache keeps only what it
//! read, unchanged, or what was written here.
//!
//! When full, the block used longest ago makes room (LRU: least
//! recently used). An index by last use finds it without looking at
//! every entry (smallfiles-2: the file service's cache grew from 256
//! blocks to thousands, and a scan of them all at every miss would
//! have cost more than the reads it saves).

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::alloc::Layout;
use core::ptr::NonNull;

use crate::device::{BlockDevice, DeviceError};
use crate::format::{block_check, Block, BLOCK_SIZE};

struct Entry {
    /// Where its bytes are in the arena.
    slot: u32,
    /// The cache's clock when this block was last read or written.
    used: u64,
    /// Written here, and not yet to the device.
    dirty: bool,
    /// The check these bytes were seen to match (`read_checked_block`),
    /// or were written with (`write_checked_block`): none once they
    /// change.
    checked: Option<u32>,
}

/// The longest run of blocks written in one request: 64 blocks, 256 KiB.
const RUN_MAX: usize = 64;

/// Where the arena's slots start past a page boundary: 0, so each block
/// is one page of its own (block-arena-1 measured 64 too: every block
/// across two pages).
const OFFSET: usize = 0;

/// The cache's blocks, all in one piece of memory (block-arena-1): a slot
/// for each block the cache may hold, a page each, taken in order and
/// given back for others to take. One allocation, made with the cache,
/// where each block was a `Box` of its own wherever the heap had room.
/// The heap gives a page its frame only when it is first touched, so the
/// arena costs what the cache has held, not what it may hold; it is not
/// zeroed, for that reason, and a slot is written before it is read.
struct Arena {
    base: NonNull<u8>,
    layout: Layout,
    slots: usize,
    /// Slots never taken start here.
    fresh: usize,
    /// Slots given back, to take again.
    free: Vec<u32>,
}

// SAFETY: the arena's memory is its own, reached only through it.
unsafe impl Send for Arena {}

impl Arena {
    fn new(slots: usize) -> Arena {
        let layout = Layout::from_size_align(OFFSET + slots * BLOCK_SIZE, BLOCK_SIZE).expect("a cache's arena");
        // SAFETY: the layout has a size (slots is at least 1).
        let base = unsafe { alloc::alloc::alloc(layout) };
        let base = NonNull::new(base).unwrap_or_else(|| alloc::alloc::handle_alloc_error(layout));
        Arena { base, layout, slots, fresh: 0, free: Vec::new() }
    }

    /// A slot to hold a block; None if every one holds one.
    fn take(&mut self) -> Option<u32> {
        if let Some(slot) = self.free.pop() {
            return Some(slot);
        }
        (self.fresh < self.slots).then(|| {
            self.fresh += 1;
            (self.fresh - 1) as u32
        })
    }

    fn give(&mut self, slot: u32) {
        self.free.push(slot);
    }

    fn at(&self, slot: u32) -> *mut Block {
        debug_assert!((slot as usize) < self.slots);
        // SAFETY: the slot is inside the allocation (taken from it).
        unsafe { self.base.as_ptr().add(OFFSET + slot as usize * BLOCK_SIZE).cast() }
    }

    fn get(&self, slot: u32) -> &Block {
        // SAFETY: a slot an entry holds was written when it was taken
        // (`put`), and only this arena reaches it.
        unsafe { &*self.at(slot) }
    }

    /// Writes `data` into `slot`: the first write of a slot newly taken,
    /// or over what it held.
    fn put(&mut self, slot: u32, data: &Block) {
        // SAFETY: inside the allocation; `write` reads nothing there, so
        // a slot never written is fine.
        unsafe { self.at(slot).write(*data) }
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // SAFETY: allocated with this layout in `new`.
        unsafe { alloc::alloc::dealloc(self.base.as_ptr(), self.layout) }
    }
}

pub struct Cache<D: BlockDevice> {
    device: D,
    blocks: BTreeMap<u32, Entry>,
    arena: Arena,
    /// Every entry, by when it was last used (`Entry::used`, a clock
    /// that only grows, so each key is one entry's): the oldest first.
    order: BTreeMap<u64, u32>,
    capacity: usize,
    clock: u64,
    hits: u64,
    misses: u64,
    /// Checked reads answered by a check kept, nothing summed.
    sums_saved: u64,
}

impl<D: BlockDevice> Cache<D> {
    /// A cache of up to `capacity` blocks (at least one) over `device`.
    pub fn new(device: D, capacity: usize) -> Cache<D> {
        let capacity = capacity.max(1);
        Cache { device, blocks: BTreeMap::new(), arena: Arena::new(capacity), order: BTreeMap::new(), capacity, clock: 0, hits: 0, misses: 0, sums_saved: 0 }
    }

    /// Checked reads answered without summing the block: its check kept
    /// from an earlier read or write (J115).
    pub fn sums_saved(&self) -> u64 {
        self.sums_saved
    }

    /// Reads answered from memory, and reads that went to the device.
    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    pub fn device(&self) -> &D {
        &self.device
    }

    /// The device, for what it keeps of its own (an encrypted volume's
    /// key slots): not its blocks, which this cache may hold.
    pub fn device_mut(&mut self) -> &mut D {
        &mut self.device
    }

    /// Drops the cache, handing the device back. What it holds to be
    /// written is dropped with it, as a power cut would: flush first.
    pub fn into_device(self) -> D {
        self.device
    }

    /// Remembers `data` as block `number` (`dirty`: to be written),
    /// evicting the least recently used block that is written already
    /// if the cache is full - after writing them all, if none is.
    fn remember(&mut self, number: u32, data: &Block, dirty: bool) -> Result<(), DeviceError> {
        self.clock += 1;
        if let Some(entry) = self.blocks.get_mut(&number) {
            self.arena.put(entry.slot, data);
            self.order.remove(&entry.used);
            entry.used = self.clock;
            self.order.insert(self.clock, number);
            entry.dirty |= dirty;
            entry.checked = None; // new bytes: not yet checked
            return Ok(());
        }
        if self.blocks.len() >= self.capacity {
            if self.blocks.values().all(|entry| entry.dirty) {
                self.write_back()?;
            }
            // The oldest that is written already: the held ones (few -
            // a commit's) are passed over.
            let blocks = &self.blocks;
            let oldest = self.order.iter().find(|(_, number)| blocks.get(number).is_some_and(|entry| !entry.dirty)).map(|(&used, &number)| (used, number));
            if let Some((_, oldest)) = oldest {
                self.forget(oldest);
            }
        }
        // (Every slot taken: only if none could be let go above, which
        // writing them all back makes sure of.)
        let slot = self.arena.take().ok_or_else(|| DeviceError::new("the block cache is full of blocks held to be written"))?;
        self.arena.put(slot, data);
        self.blocks.insert(number, Entry { slot, used: self.clock, dirty, checked: None });
        self.order.insert(self.clock, number);
        Ok(())
    }

    /// Block `number` no longer kept: its entry, its place in the order
    /// of use, and its slot, all let go together.
    fn forget(&mut self, number: u32) {
        if let Some(entry) = self.blocks.remove(&number) {
            self.order.remove(&entry.used);
            self.arena.give(entry.slot);
        }
    }

    /// How many blocks wait to be written.
    pub fn held(&self) -> usize {
        self.blocks.values().filter(|entry| entry.dirty).count()
    }

    /// Every block held to be written, written: in runs of neighbouring
    /// blocks, all at once as the device can. On an error, what was held
    /// is forgotten (see the rules above).
    fn write_back(&mut self) -> Result<(), DeviceError> {
        let held: alloc::vec::Vec<u32> = self.blocks.iter().filter(|(_, entry)| entry.dirty).map(|(&number, _)| number).collect();
        if held.is_empty() {
            return Ok(());
        }
        // Runs, each one buffer: the blocks are in order (a BTreeMap's).
        let size = core::mem::size_of::<Block>();
        let mut runs: alloc::vec::Vec<(u32, alloc::vec::Vec<u8>)> = alloc::vec::Vec::new();
        for &number in &held {
            let data = &self.arena.get(self.blocks[&number].slot)[..];
            match runs.last_mut() {
                Some((first, bytes)) if *first as usize + bytes.len() / size == number as usize && bytes.len() / size < RUN_MAX => bytes.extend_from_slice(data),
                _ => runs.push((number, data.to_vec())),
            }
        }
        let views: alloc::vec::Vec<(u32, &[u8])> = runs.iter().map(|(first, bytes)| (*first, &bytes[..])).collect();
        match self.device.write_runs(&views) {
            Ok(()) => {
                for number in held {
                    if let Some(entry) = self.blocks.get_mut(&number) {
                        entry.dirty = false;
                    }
                }
                Ok(())
            }
            Err(error) => {
                for number in held {
                    self.forget(number);
                }
                Err(error)
            }
        }
    }
}

impl<D: BlockDevice> BlockDevice for Cache<D> {
    fn read_block(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        if let Some(entry) = self.blocks.get_mut(&number) {
            self.clock += 1;
            self.order.remove(&entry.used);
            entry.used = self.clock;
            self.order.insert(self.clock, number);
            *buffer = *self.arena.get(entry.slot);
            self.hits += 1;
            return Ok(());
        }
        self.device.read_block(number, buffer)?;
        self.misses += 1;
        self.remember(number, buffer, false)
    }

    /// Blocks already here come from memory; each run of the others is
    /// one read of the device - and is not kept: a run is a file's data,
    /// read once, and keeping it would push out the blocks every request
    /// needs (the tree, the directories, the inodes).
    fn read_blocks(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let size = core::mem::size_of::<Block>();
        let count = buffer.len() / size;
        let mut n = 0;
        while n < count {
            if let Some(entry) = self.blocks.get_mut(&(first + n as u32)) {
                self.clock += 1;
                self.order.remove(&entry.used);
                entry.used = self.clock;
                self.order.insert(self.clock, first + n as u32);
                buffer[n * size..(n + 1) * size].copy_from_slice(&self.arena.get(entry.slot)[..]);
                self.hits += 1;
                n += 1;
                continue;
            }
            let mut end = n + 1;
            while end < count && !self.blocks.contains_key(&(first + end as u32)) {
                end += 1;
            }
            self.device.read_blocks(first + n as u32, &mut buffer[n * size..end * size])?;
            self.misses += (end - n) as u64;
            n = end;
        }
        Ok(())
    }

    /// From memory, a check kept for these bytes answers without
    /// summing them; else they are summed, and a match is kept. A block
    /// not here is read from the device and kept, as `read_block` does.
    fn read_checked_block(&mut self, number: u32, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        self.read_block(number, buffer)?;
        let entry = self.blocks.get_mut(&number);
        if entry.as_ref().is_some_and(|entry| entry.checked == Some(check)) {
            self.sums_saved += 1;
            return Ok(true);
        }
        let good = block_check(buffer) == check;
        if let (true, Some(entry)) = (good, entry) {
            entry.checked = Some(check);
        }
        Ok(good)
    }

    /// Held, as `write_block`, with its check kept: read back, it is not
    /// summed again.
    fn write_checked_block(&mut self, number: u32, buffer: &Block, check: u32) -> Result<(), DeviceError> {
        self.remember(number, buffer, true)?;
        if let Some(entry) = self.blocks.get_mut(&number) {
            entry.checked = Some(check);
        }
        Ok(())
    }

    /// What is held, written; then the device's own flush.
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.write_back()?;
        self.device.flush()
    }

    /// Held, to be written at the next flush (or when the cache needs
    /// the room).
    fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
        self.remember(number, buffer, true)
    }

    /// A block held to be written: what is held (it is what the medium
    /// will have). Any other: forgotten here, and read from the device -
    /// a scrub asks what the disk holds, not what this cache remembers.
    fn read_medium(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        match self.blocks.get(&number) {
            Some(entry) if entry.dirty => {
                *buffer = *self.arena.get(entry.slot);
                Ok(())
            }
            _ => {
                self.forget(number);
                self.device.read_medium(number, buffer)
            }
        }
    }

    /// The blocks forgotten here too - what the device has there is no
    /// longer known - then the device told.
    fn discard(&mut self, first: u32, count: u32) -> Result<(), DeviceError> {
        let end = first.saturating_add(count);
        let gone: Vec<u32> = self.blocks.range(first..end).map(|(&number, _)| number).collect();
        for number in gone {
            self.forget(number);
        }
        self.device.discard(first, count)
    }

    fn discards(&mut self) -> bool {
        self.device.discards()
    }

    fn blocks(&mut self) -> Option<u32> {
        self.device.blocks()
    }

    fn cache_counts(&self) -> Option<(u64, u64)> {
        Some(self.stats())
    }

    fn key_block(&mut self, number: u32, user: u16) {
        self.device.key_block(number, user)
    }

    fn user_key(&self, user: u16) -> Option<bool> {
        self.device.user_key(user)
    }

    fn load_user_key(&mut self, user: u16, key: &[u8; 32]) -> bool {
        self.device.load_user_key(user, key)
    }

    fn drop_user_key(&mut self, user: u16) -> bool {
        self.device.drop_user_key(user)
    }

    fn user_key_is(&mut self, user: u16, key: &[u8; 32]) -> Option<bool> {
        self.device.user_key_is(user, key)
    }

    /// The blocks held only to be read again let go (those waiting to be
    /// written stay: they go to the device, sealed, at the next flush);
    /// then the device's own.
    fn forget_cached(&mut self) {
        let clean: Vec<u32> = self.blocks.iter().filter(|(_, entry)| !entry.dirty).map(|(&number, _)| number).collect();
        for number in clean {
            self.forget(number);
        }
        self.device.forget_cached()
    }

    /// The device's own (its seal tree): nothing of it is cached here.
    fn scrub_own(&mut self) -> Result<Option<(u64, u64, u64)>, DeviceError> {
        self.device.scrub_own()
    }

    fn shrinks_to(&mut self) -> Option<u32> {
        self.device.shrinks_to()
    }

    fn shrink_own(&mut self, total: u32) -> Result<(), DeviceError> {
        self.device.shrink_own(total)
    }

    fn grows_from(&mut self) -> Option<u32> {
        self.device.grows_from()
    }

    fn grow_own(&mut self, total: u32) -> Result<(), DeviceError> {
        self.device.grow_own(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::MemDevice;
    use crate::format::{empty_block, BLOCK_SIZE};
    use crate::volume::{format, Volume};

    /// Counts what reaches the device underneath.
    struct Counting {
        inner: MemDevice,
        reads: usize,
        writes: usize,
        /// Reads of several blocks at once, each one request.
        runs: usize,
        /// Runs written (each one request on a disk).
        written_runs: usize,
    }

    impl Counting {
        fn new(blocks: u32) -> Counting {
            Counting { inner: MemDevice::new(blocks), reads: 0, writes: 0, runs: 0, written_runs: 0 }
        }
    }

    impl BlockDevice for Counting {
        fn read_blocks(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), DeviceError> {
            self.runs += 1;
            self.inner.read_blocks(first, buffer)
        }
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
            self.reads += 1;
            self.inner.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
            self.writes += 1;
            self.inner.write_block(number, buffer)
        }
        fn write_blocks(&mut self, first: u32, buffer: &[u8]) -> Result<(), DeviceError> {
            self.written_runs += 1;
            let mut block = empty_block();
            for (n, part) in buffer.chunks_exact(BLOCK_SIZE).enumerate() {
                block.copy_from_slice(part);
                self.write_block(first + n as u32, &block)?;
            }
            Ok(())
        }
        fn flush(&mut self) -> Result<(), DeviceError> {
            self.inner.flush()
        }
    }

    fn filled(byte: u8) -> Block {
        [byte; BLOCK_SIZE]
    }

    #[test]
    fn a_discarded_block_is_forgotten_here_and_told_to_the_device() {
        let mut cache = Cache::new(MemDevice::new(8), 8);
        for n in 0..8 {
            cache.write_block(n, &filled(n as u8 + 1)).unwrap();
        }
        cache.flush().unwrap();
        let mut block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        cache.discard(2, 3).unwrap();
        // 2, 3 and 4 read as the device has them now, not as kept here.
        for n in 2..5 {
            cache.read_block(n, &mut block).unwrap();
            assert_eq!(block, filled(crate::device::DISCARDED), "block {n}");
        }
        cache.read_block(5, &mut block).unwrap();
        assert_eq!(block, filled(6));
    }

    /// What a scrub (J116) relies on: a copy kept here must not hide a
    /// block that has gone bad on the disk - but one still to be written
    /// is what the disk will have.
    #[test]
    fn the_medium_is_read_past_a_kept_copy_but_not_past_one_to_be_written() {
        let mut cache = Cache::new(Counting::new(8), 8);
        cache.write_block(3, &filled(1)).unwrap();
        cache.write_block(4, &filled(2)).unwrap();
        cache.flush().unwrap();
        // Block 3 goes bad underneath; 4 is written again, not flushed.
        cache.device.inner.write_block(3, &filled(9)).unwrap();
        cache.write_block(4, &filled(5)).unwrap();
        let mut block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(1), "an ordinary read gives the kept copy");

        cache.read_medium(3, &mut block).unwrap();
        assert_eq!(block, filled(9), "the disk's own");
        cache.read_medium(4, &mut block).unwrap();
        assert_eq!(block, filled(5), "the one to be written");
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(9), "the old copy is forgotten");
    }

    #[test]
    fn a_run_of_blocks_is_one_request_for_each_stretch_the_cache_lacks() {
        let mut cache = Cache::new(Counting::new(16), 8);
        for n in 0..16 {
            cache.write_block(n, &filled(n as u8)).unwrap();
        }
        cache.flush().unwrap();
        let mut cache = Cache::new(cache.into_device(), 8);
        let mut block = empty_block();
        cache.read_block(5, &mut block).unwrap(); // 5 is now kept
        let before = cache.device().reads;

        let mut run = alloc::vec![0u8; 10 * BLOCK_SIZE];
        cache.read_blocks(2, &mut run).unwrap(); // 2..12
        for n in 0..10 {
            assert!(run[n * BLOCK_SIZE..(n + 1) * BLOCK_SIZE].iter().all(|&b| b == (n + 2) as u8));
        }
        // 2..5 and 6..12: two requests, and block 5 from memory.
        assert_eq!(cache.device().runs, 2);
        assert_eq!(cache.device().reads, before);
        assert_eq!(cache.stats(), (1, 10));
        // A run is not kept: block 3 is read from the device again.
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(cache.stats().1, 11);
    }

    #[test]
    fn a_file_is_read_in_runs() {
        let mut device = Counting::new(256);
        format(&mut device, 256).unwrap();
        let mut volume = Volume::mount(device).unwrap();
        let data: alloc::vec::Vec<u8> = (0..100 * BLOCK_SIZE).map(|n| (n % 251) as u8).collect();
        volume.put("big", &data).unwrap();
        let mut volume = Volume::mount(Cache::new(volume.into_device(), 16)).unwrap();
        let file = volume.lookup("big").unwrap();
        assert_eq!(volume.read_all(&file).unwrap(), data);
        let device = volume.into_device().into_device();
        // 100 blocks, written one after another: a few runs, not 100 reads.
        assert!(device.runs <= 4, "{} runs", device.runs);
    }

    #[test]
    fn a_second_read_does_not_reach_the_device() {
        let mut cache = Cache::new(Counting::new(8), 4);
        cache.device.inner.blocks[3] = filled(7);
        let mut block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(7));
        block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(7));
        assert_eq!(cache.device().reads, 1);
        assert_eq!(cache.stats(), (1, 1));
    }

    #[test]
    fn writes_wait_for_a_flush_and_are_read_back_from_memory() {
        let mut cache = Cache::new(Counting::new(8), 4);
        cache.write_block(2, &filled(9)).unwrap();
        assert_eq!(cache.device().inner.blocks[2], empty_block(), "held, not on the device yet");
        let mut block = empty_block();
        cache.read_block(2, &mut block).unwrap();
        assert_eq!(block, filled(9));
        // Overwritten while held: one write at the flush, of the last.
        cache.write_block(2, &filled(10)).unwrap();
        cache.read_block(2, &mut block).unwrap();
        assert_eq!(block, filled(10));
        assert_eq!((cache.device().reads, cache.device().writes, cache.held()), (0, 0, 1));
        cache.flush().unwrap();
        assert_eq!(cache.device().inner.blocks[2], filled(10));
        assert_eq!((cache.device().writes, cache.held()), (1, 0));
        // Kept, written already: read from memory.
        cache.read_block(2, &mut block).unwrap();
        assert_eq!((block, cache.device().reads), (filled(10), 0));
    }

    #[test]
    fn neighbours_are_written_as_one_run_and_a_full_cache_writes_to_make_room() {
        let mut cache = Cache::new(Counting::new(16), 4);
        for n in [3, 4, 5, 9] {
            cache.write_block(n, &filled(n as u8)).unwrap();
        }
        // A fifth with all four held: they are written first, as runs.
        cache.write_block(12, &filled(12)).unwrap();
        assert_eq!((cache.device().written_runs, cache.device().writes, cache.held()), (2, 4, 1));
        cache.flush().unwrap();
        assert_eq!((cache.device().written_runs, cache.device().writes, cache.held()), (3, 5, 0));
        for n in [3, 4, 5, 9, 12] {
            assert_eq!(cache.device().inner.blocks[n], filled(n as u8));
        }
    }

    /// smallfiles-2: the index by last use evicts exactly what the scan
    /// of every entry did. Random reads (one block and runs), writes and
    /// flushes through a cache of 5 over 24 blocks, each step checked
    /// against a model of the scan - which blocks are kept, and what a
    /// read gives back - and the index against the entries.
    #[test]
    fn the_index_evicts_what_a_scan_of_every_entry_did() {
        // The model: (number, last used, held), and the old eviction.
        struct Model {
            entries: alloc::vec::Vec<(u32, u64, bool)>,
            clock: u64,
        }
        impl Model {
            fn touch(&mut self, number: u32) -> bool {
                match self.entries.iter_mut().find(|e| e.0 == number) {
                    Some(entry) => {
                        self.clock += 1;
                        entry.1 = self.clock;
                        true
                    }
                    None => false,
                }
            }
            fn remember(&mut self, number: u32, held: bool) {
                self.clock += 1;
                if let Some(entry) = self.entries.iter_mut().find(|e| e.0 == number) {
                    entry.1 = self.clock;
                    entry.2 |= held;
                    return;
                }
                if self.entries.len() >= 5 {
                    if self.entries.iter().all(|e| e.2) {
                        self.entries.iter_mut().for_each(|e| e.2 = false);
                    }
                    let oldest = self.entries.iter().enumerate().filter(|(_, e)| !e.2).min_by_key(|(_, e)| e.1).map(|(i, _)| i);
                    if let Some(i) = oldest {
                        self.entries.remove(i);
                    }
                }
                self.entries.push((number, self.clock, held));
            }
        }
        let mut cache = Cache::new(Counting::new(24), 5);
        let mut model = Model { entries: alloc::vec::Vec::new(), clock: 0 };
        let mut truth = alloc::vec![0u8; 24];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        let mut block = empty_block();
        for step in 0..5000 {
            let number = next(24) as u32;
            match next(10) {
                0..=4 => {
                    cache.read_block(number, &mut block).unwrap();
                    assert_eq!(block, filled(truth[number as usize]), "step {step}: block {number} read");
                    if !model.touch(number) {
                        model.remember(number, false);
                    }
                }
                5 => {
                    let count = 1 + next(4) as u32;
                    let first = number.min(24 - count);
                    let mut run = alloc::vec![0u8; count as usize * BLOCK_SIZE];
                    cache.read_blocks(first, &mut run).unwrap();
                    for k in 0..count {
                        let at = k as usize * BLOCK_SIZE;
                        assert_eq!(run[at..at + BLOCK_SIZE], filled(truth[(first + k) as usize])[..], "step {step}: block {} in a run", first + k);
                        // A run's blocks are not kept; those kept are used.
                        model.touch(first + k);
                    }
                }
                6..=8 => {
                    let byte = next(250) as u8 + 1;
                    cache.write_block(number, &filled(byte)).unwrap();
                    truth[number as usize] = byte;
                    model.remember(number, true);
                }
                _ => {
                    cache.flush().unwrap();
                    model.entries.iter_mut().for_each(|e| e.2 = false);
                }
            }
            let mut kept: alloc::vec::Vec<u32> = cache.blocks.keys().copied().collect();
            let mut expected: alloc::vec::Vec<u32> = model.entries.iter().map(|e| e.0).collect();
            expected.sort_unstable();
            kept.sort_unstable();
            assert_eq!(kept, expected, "step {step}: the blocks kept");
            assert_eq!(cache.order.len(), cache.blocks.len(), "step {step}: an index entry for each block");
            for (&used, &number) in &cache.order {
                assert_eq!(cache.blocks[&number].used, used, "step {step}: block {number}'s index entry");
            }
        }
    }

    #[test]
    fn the_least_recently_used_block_makes_room() {
        let mut cache = Cache::new(Counting::new(8), 3);
        let mut block = empty_block();
        for number in [0, 1, 2] {
            cache.read_block(number, &mut block).unwrap();
        }
        cache.read_block(0, &mut block).unwrap(); // 0 is fresh again; 1 is now the oldest
        cache.read_block(3, &mut block).unwrap(); // evicts 1
        assert_eq!(cache.device().reads, 4);
        for number in [0, 2, 3] {
            cache.read_block(number, &mut block).unwrap();
        }
        assert_eq!(cache.device().reads, 4, "0, 2 and 3 were still remembered");
        cache.read_block(1, &mut block).unwrap();
        assert_eq!(cache.device().reads, 5, "1 was not");
        assert!(cache.blocks.len() <= 3);
    }

    #[test]
    fn errors_pass_through_and_a_failed_write_is_forgotten() {
        let mut cache = Cache::new(MemDevice::new(4), 4);
        let mut block = empty_block();
        assert!(cache.read_block(99, &mut block).is_err());
        assert_eq!(cache.stats(), (0, 0), "a failed read is not remembered");

        cache.write_block(1, &filled(1)).unwrap();
        cache.flush().unwrap();
        cache.device.writes_left = Some(0);
        cache.write_block(1, &filled(2)).unwrap();
        assert!(cache.flush().is_err(), "the write's failure is the flush's");
        assert_eq!(cache.held(), 0, "and what was held is forgotten");
        cache.read_block(1, &mut block).unwrap();
        assert_eq!(block, filled(1), "asked the device, which still has the old block");
    }

    #[test]
    fn a_volume_works_the_same_through_a_cache_with_far_fewer_reads() {
        fn exercise<D: BlockDevice>(volume: &mut Volume<D>) -> alloc::vec::Vec<alloc::vec::Vec<u8>> {
            for n in 0..20u8 {
                volume.put(&alloc::format!("file{n}"), &[n; 5000]).unwrap();
            }
            (0..20u8)
                .map(|n| {
                    let file = volume.lookup(&alloc::format!("file{n}")).unwrap();
                    volume.read_all(&file).unwrap()
                })
                .collect()
        }
        let run = |capacity: Option<usize>| {
            let mut device = Counting::new(256);
            format(&mut device, 256).unwrap();
            let before = device.reads;
            let (contents, reads) = match capacity {
                Some(capacity) => {
                    let mut volume = Volume::mount(Cache::new(device, capacity)).unwrap();
                    (exercise(&mut volume), volume.into_device().into_device().reads)
                }
                None => {
                    let mut volume = Volume::mount(device).unwrap();
                    (exercise(&mut volume), volume.into_device().reads)
                }
            };
            (contents, reads - before)
        };
        let (plain, plain_reads) = run(None);
        let (cached, cached_reads) = run(Some(64));
        assert_eq!(plain, cached, "the same files either way");
        assert!(cached_reads * 5 < plain_reads, "{cached_reads} reads with the cache, {plain_reads} without");
    }

    #[test]
    fn after_a_power_cut_the_cache_holds_nothing_the_disk_does_not() {
        // Cut the power after every possible number of writes. Whatever
        // the cache still remembers must be exactly what is on the
        // device - or a remount would see a different disk than the
        // running system believed in.
        let mut base = MemDevice::new(128);
        format(&mut base, 128).unwrap();
        for allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(allowed) };
            let mut volume = Volume::mount(Cache::new(device, 16)).unwrap();
            let done = volume.put("a", &[1; 9000]).is_ok() && volume.put("b", &[2; 300]).is_ok() && volume.delete("a").is_ok();
            let cache = volume.into_device();
            // Every change ends with a flush, kept or failed: nothing held.
            assert_eq!(cache.held(), 0, "after {allowed} writes: blocks still held");
            for (number, entry) in &cache.blocks {
                assert!(
                    *cache.arena.get(entry.slot) == cache.device.blocks[*number as usize],
                    "after {allowed} writes: cached block {number} differs from the disk"
                );
            }
            let mut device = cache.into_device();
            device.writes_left = None;
            Volume::mount(device).expect("always mountable");
            if done {
                break;
            }
        }
    }

    // ---- block-arena-1 --------------------------------------------------------

    /// The order of use and the blocks agree: one key for each block, its
    /// own; and no more slots taken than the cache holds.
    fn consistent<D: BlockDevice>(cache: &Cache<D>) {
        assert_eq!(cache.order.len(), cache.blocks.len(), "a key in the order of use for each block, no more");
        for (used, number) in &cache.order {
            assert_eq!(cache.blocks.get(number).map(|entry| entry.used), Some(*used), "block {number}'s key is its own");
        }
        assert!(cache.arena.fresh <= cache.capacity);
        let mut slots: Vec<u32> = cache.blocks.values().map(|entry| entry.slot).chain(cache.arena.free.iter().copied()).collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), cache.blocks.len() + cache.arena.free.len(), "no slot held twice");
    }

    #[test]
    fn a_block_forgotten_by_discard_or_read_medium_leaves_no_key_behind() {
        // Discard and read_medium (fstools-1, J116) took a block from the
        // cache but left its key in the order of use (smallfiles-2): read
        // again, the block had two keys, and the stale one could evict it
        // first - a block just used.
        let mut cache = Cache::new(Counting::new(16), 3);
        let mut block = empty_block();
        for number in [1, 2, 3] {
            cache.read_block(number, &mut block).unwrap();
        }
        cache.discard(1, 1).unwrap();
        consistent(&cache);
        cache.read_block(1, &mut block).unwrap(); // the newest now
        cache.read_medium(2, &mut block).unwrap();
        consistent(&cache);
        cache.read_block(2, &mut block).unwrap(); // newer than 1
        consistent(&cache);
        // Full: 3 is the oldest, and goes - not 1, whose stale key was the
        // oldest of all.
        cache.read_block(4, &mut block).unwrap();
        consistent(&cache);
        let mut kept: Vec<u32> = cache.blocks.keys().copied().collect();
        kept.sort_unstable();
        assert_eq!(kept, [1, 2, 4]);
    }

    #[test]
    fn the_arena_takes_no_more_slots_than_the_cache_holds_and_keeps_each_block() {
        // Many blocks through a small cache, read and written, some
        // discarded: every slot given back is taken again, and every block
        // read back is what was written.
        let mut cache = Cache::new(Counting::new(64), 5);
        let mut block = empty_block();
        for round in 0..200u32 {
            let number = (round * 7) % 40;
            let mut data = empty_block();
            data[0] = round as u8;
            data[BLOCK_SIZE - 1] = number as u8;
            cache.write_block(number, &data).unwrap();
            if round % 3 == 0 {
                cache.flush().unwrap();
            }
            if round % 11 == 0 {
                cache.discard(number, 1).unwrap();
            } else {
                cache.read_block(number, &mut block).unwrap();
                assert_eq!((block[0], block[BLOCK_SIZE - 1]), (round as u8, number as u8));
            }
            consistent(&cache);
            assert!(cache.arena.fresh <= 5);
        }
    }

    // ---- J115: a check kept with the bytes it was seen to match ------------

    #[test]
    fn a_check_is_kept_only_for_the_bytes_it_matched() {
        let mut cache = Cache::new(Counting::new(16), 4);
        let mut block = empty_block();
        let (one, two) = (filled(1), filled(2));
        cache.write_block(3, &one).unwrap();
        cache.flush().unwrap();
        // Summed once; then kept.
        assert!(cache.read_checked_block(3, &mut block, block_check(&one)).unwrap());
        assert_eq!(cache.sums_saved(), 0);
        assert!(cache.read_checked_block(3, &mut block, block_check(&one)).unwrap());
        assert_eq!((cache.sums_saved(), block), (1, one));
        // Another check is not what was kept: summed, and refused - each
        // time it is asked (a mismatch is never kept).
        assert!(!cache.read_checked_block(3, &mut block, block_check(&two)).unwrap());
        assert!(!cache.read_checked_block(3, &mut block, block_check(&two)).unwrap());
        // New bytes forget the check: the old one no longer matches.
        cache.write_block(3, &two).unwrap();
        assert!(!cache.read_checked_block(3, &mut block, block_check(&one)).unwrap());
        assert!(cache.read_checked_block(3, &mut block, block_check(&two)).unwrap());
        // A write with its check: read back, nothing summed.
        let saved = cache.sums_saved();
        cache.write_checked_block(5, &one, block_check(&one)).unwrap();
        assert!(cache.read_checked_block(5, &mut block, block_check(&one)).unwrap());
        assert_eq!(cache.sums_saved(), saved + 1);
        // And a plain write over it forgets that check too.
        cache.write_block(5, &two).unwrap();
        assert!(!cache.read_checked_block(5, &mut block, block_check(&one)).unwrap());
    }

    #[test]
    fn a_block_let_go_is_summed_again_from_what_the_device_holds() {
        // Kept, it is what was read; let go and read again, it is what the
        // device holds now - damaged underneath, it must fail its check.
        let mut cache = Cache::new(Counting::new(16), 2);
        let mut block = empty_block();
        let good = filled(7);
        cache.write_block(1, &good).unwrap();
        cache.flush().unwrap();
        assert!(cache.read_checked_block(1, &mut block, block_check(&good)).unwrap());
        cache.device_mut().inner.write_block(1, &filled(8)).unwrap();
        // Still kept: the bytes read, and their check.
        assert!(cache.read_checked_block(1, &mut block, block_check(&good)).unwrap());
        // Two others push it out (a cache of two).
        cache.read_block(2, &mut block).unwrap();
        cache.read_block(3, &mut block).unwrap();
        assert!(!cache.read_checked_block(1, &mut block, block_check(&good)).unwrap(), "damage on the device is found");
        assert!(!cache.read_checked_block(1, &mut block, block_check(&good)).unwrap(), "and again, from the damaged bytes kept");
        // So for read_medium (a scrub) and forget_cached (a key let go).
        // (The damaged bytes read are kept, as read_block keeps them: the
        // device mended underneath, they are let go first.)
        cache.device_mut().inner.write_block(1, &good).unwrap();
        cache.discard(1, 1).unwrap();
        for forget in [0, 1] {
            assert!(cache.read_checked_block(1, &mut block, block_check(&good)).unwrap());
            cache.device_mut().inner.write_block(1, &filled(9)).unwrap();
            if forget == 0 {
                cache.read_medium(1, &mut block).unwrap();
            } else {
                cache.forget_cached();
            }
            assert!(!cache.read_checked_block(1, &mut block, block_check(&good)).unwrap());
            cache.device_mut().inner.write_block(1, &good).unwrap();
            cache.discard(1, 1).unwrap();
        }
        consistent(&cache);
    }
}
