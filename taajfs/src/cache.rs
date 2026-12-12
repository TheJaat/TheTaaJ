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
//! When full, the block used longest ago makes room (LRU: least
//! recently used). Finding it scans every entry - fine for a few
//! hundred, and far cheaper than the disk read it saves.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::device::{BlockDevice, DeviceError};
use crate::format::Block;

struct Entry {
    data: Box<Block>,
    /// The cache's clock when this block was last read or written.
    used: u64,
    /// Written here, and not yet to the device.
    dirty: bool,
}

/// The longest run of blocks written in one request: 64 blocks, 256 KiB.
const RUN_MAX: usize = 64;

pub struct Cache<D: BlockDevice> {
    device: D,
    blocks: BTreeMap<u32, Entry>,
    capacity: usize,
    clock: u64,
    hits: u64,
    misses: u64,
}

impl<D: BlockDevice> Cache<D> {
    /// A cache of up to `capacity` blocks (at least one) over `device`.
    pub fn new(device: D, capacity: usize) -> Cache<D> {
        Cache { device, blocks: BTreeMap::new(), capacity: capacity.max(1), clock: 0, hits: 0, misses: 0 }
    }

    /// Reads answered from memory, and reads that went to the device.
    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    pub fn device(&self) -> &D {
        &self.device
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
            *entry.data = *data;
            entry.used = self.clock;
            entry.dirty |= dirty;
            return Ok(());
        }
        if self.blocks.len() >= self.capacity {
            if self.blocks.values().all(|entry| entry.dirty) {
                self.write_back()?;
            }
            let oldest = self.blocks.iter().filter(|(_, entry)| !entry.dirty).min_by_key(|(_, entry)| entry.used).map(|(&number, _)| number);
            if let Some(oldest) = oldest {
                self.blocks.remove(&oldest);
            }
        }
        self.blocks.insert(number, Entry { data: Box::new(*data), used: self.clock, dirty });
        Ok(())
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
            let data = &self.blocks[&number].data[..];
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
                    self.blocks.remove(&number);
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
            entry.used = self.clock;
            *buffer = *entry.data;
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
                entry.used = self.clock;
                buffer[n * size..(n + 1) * size].copy_from_slice(&entry.data[..]);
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
                *buffer = *entry.data;
                Ok(())
            }
            _ => {
                self.blocks.remove(&number);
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
            self.blocks.remove(&number);
        }
        self.device.discard(first, count)
    }

    fn discards(&mut self) -> bool {
        self.device.discards()
    }

    fn blocks(&mut self) -> Option<u32> {
        self.device.blocks()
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
                    *entry.data == cache.device.blocks[*number as usize],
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
}
