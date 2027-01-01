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
//!
//! Files' data (cache-data-1, K212). A run of blocks read at once is a
//! file's data, and until cache-data-1 none of it was kept: every start
//! of a program read the whole program from the disk again (spawn-7
//! measured 1.8-4.7 ms of each start in it). Runs are kept now, in a
//! share of their own, bounded (half the cache by default), with its
//! own order of use. Three rules keep it from costing what it saves:
//!
//!   - The metadata is never let go for data. A data block makes room
//!     only by letting go of another data block, or in a free slot;
//!     with the cache full of metadata, a run is not kept. Metadata
//!     that needs room lets data go first.
//!   - A big file read once does not push out a program read twice
//!     (the "read once" rule this replaces protected the metadata from
//!     that; the data needs it too). A block read in a run is kept "on
//!     probation"; read again, it is "protected" (a segmented LRU). Room
//!     is made from probation first, and the protected part is at most
//!     three quarters of the share - so a long read churns through
//!     probation, while what was used twice stays, and a new program
//!     still has a quarter of the share to be read twice in.
//!   - A data block is never held to be written. A block of the share
//!     that is written becomes an ordinary entry, held as any write is;
//!     so the share's orders hold only blocks the device has, and
//!     making room in it never writes.
//!
//! A limit below what the arena holds (j115-9): the file service's
//! cache may grow to a quarter of its memory, and gives back when the
//! machine runs short. `set_limit` lets go of clean blocks - the data
//! share's read once, then its protected part, then the metadata, the
//! oldest of each first, never a block held to be written - and hands
//! their pages to a hook (`with_discard`: the file service's
//! MEMORY_DISCARD), so the frames go back to the machine. The share
//! keeps its proportion of the limit. Lifted (None), the cache grows
//! again as it is used.
//!
//! Room on the machine (fs-mount-mem-1): past a floor, the cache may ask
//! before it grows (`with_room`: the file service asks whether memory
//! is short). No room, and a new block takes the slot of one let go,
//! as at the limit: the cache stops growing at the moment memory runs
//! short, not only once the file service has heard of it and set a
//! limit.
//!
//! Every path that changes a block on the device goes through this
//! cache, and through `remember` or `forget`: `write_block`, and the
//! trait's `write_blocks` and `write_runs`, which come to it block by
//! block; `discard`; `read_medium` (a scrub); `shrink_own`, which
//! forgets what lies past the new end; `forget_cached`, a key let go
//! (K184), which forgets every clean block, the data share's with them.
//! Nothing writes the device under
//! the cache: `device_mut` reaches only the device's own (an encrypted
//! volume's key slots, not its blocks). The journal of cache-data-1
//! lists each path with its test.
//!
//! Reads through `&self` (J78, j78-cache-1). The file service is to serve
//! reads on several threads while one writer changes the volume, so
//! every read here also has a form that takes `&self` (`BlockDevice`'s
//! `*_shared` reads; the `&mut` reads are the same code). What a read
//! changes is the cache's own bookkeeping - the order of use, a block
//! kept, the counts, a check seen to match - and that is under locks:
//!
//!   - The blocks are in shards by block number (`SHARDS` of them in a
//!     cache of `SHARDED_FROM` blocks or more, one below), each behind
//!     its own lock, with its own arena, order of use, data share and
//!     part of the limit: what today's single cache was, for its blocks.
//!     Two readers of different shards never wait for each other.
//!   - The device is behind a lock of its own, taken for a miss's read
//!     and for writes. A miss lets go of its shard before it goes to the
//!     device and takes it again to keep the block - and finding it kept
//!     by another reader meanwhile, gives that copy, which is the newer.
//!   - The counts are atomic.
//!
//! The lock order: a shard, then the device. Never two shards at once,
//! never a shard while the device is held. A reader holds a shard only
//! for a look and a copy; the one place a shard is held across the
//! device is a shard full of blocks held to be written, which writes them
//! to make room (as before J78), and a flush, which has `&mut`.
//!
//! A check is summed outside every lock, so the bytes summed are a copy.
//! Each entry has a generation (`Entry::generation`), new from the
//! cache's counter whenever its bytes are put there - a write, a block
//! kept, a block let go and kept again. A reader notes it with the copy,
//! and records a match only if the entry still has that generation
//! (`record`): a write, an eviction or a scrub's `read_medium` in between
//! leaves no "checked" mark on bytes that were never summed (MaK-WSL's
//! rule for J78; `a_check_summed_outside_the_lock_is_not_kept_for_bytes_put_there_since`).
//!
//! Writes still take `&mut` (`write_block`, `flush`, `discard`...): the
//! volume has one writer. With `&mut` no lock is taken at all
//! (`Lock::get_mut`), except `mend_shared`, a reader's mend of a bad
//! metadata block from its copy, held as any write.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::alloc::Layout;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::device::{BlockDevice, DeviceError};
use crate::format::{block_check, Block, BLOCK_SIZE};
use crate::sync::{Guard, Lock};

struct Entry {
    /// Where its bytes are in the arena.
    slot: u32,
    /// The shard's clock when this block was last read or written.
    used: u64,
    /// Written here, and not yet to the device. Never so for a block
    /// of the data share (`Kind::Probation`, `Kind::Protected`).
    dirty: bool,
    /// The check these bytes were seen to match (`read_checked_block`),
    /// or were written with (`write_checked_block`): none once they
    /// change.
    checked: Option<u32>,
    kind: Kind,
    /// Which bytes these are (J78): new from the cache's counter each
    /// time bytes are put in the entry, never used again - so a reader
    /// that summed a copy can tell they are still the ones here.
    generation: u64,
    /// Sent to the device early (speed-write-1, `write_held_early`),
    /// these very bytes, and still held: the commit's write passes it
    /// over if the device says every early write was done
    /// (`early_written`), and fails if not. Only ever so for
    /// a held entry; new bytes put in it clear it.
    early: bool,
}

/// Which order of use an entry is in (cache-data-1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// Read by itself, or written: metadata, and the writes held.
    Meta,
    /// Read in a run, once: a file's data, the first to make room.
    Probation,
    /// Read in a run, then read again.
    Protected,
}

/// The longest run of blocks written in one request: 64 blocks, 256 KiB.
const RUN_MAX: usize = 64;

/// Blocks added between two looks at the machine's room (`with_room`):
/// at most this many pages more than the machine had room for.
const ROOM_EVERY: u32 = 8;

/// Where the arena's slots start past a page boundary: 0, so each block
/// is one page of its own (block-arena-1 measured 64 too: every block
/// across two pages).
const OFFSET: usize = 0;

/// Shards of a cache big enough to have them (J78): a power of two.
pub const SHARDS: usize = 16;

/// The fewest blocks a cache is sharded at. Below it, one shard: the
/// whole cache one order of use, as before J78 (each shard's order is
/// its own, so a small cache split would let go of blocks a whole one
/// keeps). The file service's cache is a quarter of its memory, tens of
/// thousands of blocks; its least, 1 MiB, is one shard.
pub const SHARDED_FROM: usize = 4096;

/// The cache's blocks, all in one piece of memory (block-arena-1): a slot
/// for each block the cache may hold, a page each, taken in order and
/// given back for others to take. One allocation, made with the cache,
/// where each block was a `Box` of its own wherever the heap had room.
/// The heap gives a page its frame only when it is first touched, so the
/// arena costs what the cache has held, not what it may hold; it is not
/// zeroed, for that reason, and a slot is written before it is read.
/// (J78: one piece of memory still, `Memory`, owned by the cache; each
/// shard's arena is its own part of it, reached only with its shard's
/// lock held. A piece a shard cost the file service's mount 5-40 ms: 16
/// allocations of several MiB, each a new region from the heap.)
struct Arena {
    base: NonNull<u8>,
    slots: usize,
    /// Slots never taken start here.
    fresh: usize,
    /// Slots given back, to take again.
    free: Vec<u32>,
}

// SAFETY: the arena's part of the cache's memory is its own, reached
// only through it.
unsafe impl Send for Arena {}

/// The memory of every shard's arena: one allocation, given back when the
/// cache goes (after its shards, which wipe their parts first).
struct Memory {
    base: NonNull<u8>,
    layout: Layout,
}

// SAFETY: only the arenas reach the memory, each its own part.
unsafe impl Send for Memory {}
// SAFETY: `Memory` itself gives nothing out but its base, to `Arena::new`.
unsafe impl Sync for Memory {}

impl Memory {
    fn new(slots: usize) -> Memory {
        let layout = Layout::from_size_align(OFFSET + slots * BLOCK_SIZE, BLOCK_SIZE).expect("a cache's arena");
        // SAFETY: the layout has a size (slots is at least 1).
        let base = unsafe { alloc::alloc::alloc(layout) };
        let base = NonNull::new(base).unwrap_or_else(|| alloc::alloc::handle_alloc_error(layout));
        Memory { base, layout }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: allocated with this layout in `new`.
        unsafe { alloc::alloc::dealloc(self.base.as_ptr(), self.layout) }
    }
}

impl Arena {
    /// `slots` slots from slot `first` of `memory`: a part no other arena
    /// has, inside it.
    fn new(memory: &Memory, first: usize, slots: usize) -> Arena {
        debug_assert!(OFFSET + (first + slots) * BLOCK_SIZE <= memory.layout.size());
        // SAFETY: inside the allocation, as the caller promises.
        let base = unsafe { NonNull::new_unchecked(memory.base.as_ptr().add(first * BLOCK_SIZE)) };
        Arena { base, slots, fresh: 0, free: Vec::new() }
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

impl Arena {
    /// Every slot ever taken zeroed (cache-data-1): on an encrypted
    /// volume the cache sits above `Sealed`, so its slots hold the
    /// plaintext of files and directories, and the heap would hand the
    /// pages to whatever is allocated next. Only the slots ever taken
    /// were written. Volatile stores, so that the wipe is not removed as
    /// a store to memory about to be freed.
    fn wipe(&mut self) {
        let words = (OFFSET + self.fresh * BLOCK_SIZE) / core::mem::size_of::<u64>();
        let base = self.base.as_ptr().cast::<u64>();
        for n in 0..words {
            // SAFETY: inside the allocation (fresh <= slots), aligned (a
            // block-aligned base, 8-byte steps).
            unsafe { base.add(n).write_volatile(0) };
        }
    }
}

impl Drop for Arena {
    /// Wiped; the memory is the cache's, given back after.
    fn drop(&mut self) {
        self.wipe();
    }
}

/// One shard's blocks (J78): what the whole cache was before, for the
/// blocks whose numbers fall in it.
struct Shard {
    blocks: BTreeMap<u64, Entry>,
    /// The numbers of the entries held to be written (`Entry::dirty`),
    /// kept beside them: a flush walks these, not every block kept -
    /// with j115-9's cache of up to a quarter of fs's memory (~122,000
    /// blocks at 2 GiB) the walk made each commit about 33 times dearer
    /// (cargo64's incremental build 4 s -> 15 s, full-1222).
    held: BTreeSet<u64>,
    arena: Arena,
    /// Every `Kind::Meta` entry, by when it was last used (`Entry::used`,
    /// a clock that only grows, so each key is one entry's): the oldest
    /// first.
    order: BTreeMap<u64, u64>,
    /// The data share's entries read once, and those read again: each
    /// by last use, as `order` (cache-data-1).
    probation: BTreeMap<u64, u64>,
    protected: BTreeMap<u64, u64>,
    capacity: usize,
    /// The most blocks kept now: `capacity`, or less while a limit is
    /// set (j115-9).
    limit: usize,
    /// The most blocks of data kept at the whole capacity (0: none, as
    /// before cache-data-1); `share` scales it to the limit.
    data_share: usize,
    /// What is told of slots let go by `set_limit`: the address and
    /// length of each run of them, whose pages may be given back.
    discard: Option<fn(*mut u8, usize)>,
    /// Asked before the shard grows past a floor of blocks
    /// (fs-mount-mem-1, `with_room`): whether the machine has room for
    /// another page. No: a block let go makes room instead.
    room: Option<(usize, fn() -> bool)>,
    /// Blocks the shard may still add before `room` is asked again, and
    /// what it said last.
    room_left: u32,
    room_said: bool,
    /// How many held entries are `Entry::early` (speed-write-1).
    early: usize,
    /// Blocks put here to be written since the last `write_held_early`
    /// looked (speed-write-1): where it looks, not at every block held -
    /// with 16 MiB held, a look at all of them after every 1 MiB cost
    /// more than write-behind saved (the first measurement: 126 us a
    /// 64 KiB write where the base took 110). Numbers only, maybe twice,
    /// maybe no longer held: checked when looked at. Emptied when what
    /// is held is written.
    recent: Vec<u64>,
    /// Whether `recent` is kept: not once the device said it does not
    /// write early (`Cache::no_early`).
    looks: bool,
    clock: u64,
    /// Blocks put here to be written, counted (j78-cache-2): a miss
    /// notes it before it lets the shard go to read the device, and keeps
    /// what it read only if it is unchanged when it comes back. Else a
    /// reader's mend of the block, then a `write_back` that wrote it and
    /// let it go, both in between, would leave the device's older bytes
    /// kept as the block (the mended ones gone).
    writes: u64,
}

impl Shard {
    /// Slots `first..first + capacity` of `memory`, its arena.
    fn new(memory: &Memory, first: usize, capacity: usize, data_share: usize) -> Shard {
        Shard {
            blocks: BTreeMap::new(),
            held: BTreeSet::new(),
            arena: Arena::new(memory, first, capacity),
            order: BTreeMap::new(),
            probation: BTreeMap::new(),
            protected: BTreeMap::new(),
            capacity,
            limit: capacity,
            data_share: data_share.min(capacity),
            discard: None,
            room: None,
            room_left: 0,
            room_said: true,
            early: 0,
            recent: Vec::new(),
            looks: true,
            clock: 0,
            writes: 0,
        }
    }

    /// How many blocks of files' data are kept now.
    fn data_held(&self) -> usize {
        self.probation.len() + self.protected.len()
    }

    /// The order of use an entry of `kind` is in.
    fn order_of(&mut self, kind: Kind) -> &mut BTreeMap<u64, u64> {
        match kind {
            Kind::Meta => &mut self.order,
            Kind::Probation => &mut self.probation,
            Kind::Protected => &mut self.protected,
        }
    }

    /// The most blocks of data kept now: the share, in proportion to the
    /// limit (all of it with no limit set).
    fn share(&self) -> usize {
        if self.limit == self.capacity {
            self.data_share
        } else {
            // At most a block count times another: no overflow for any
            // cache an arena could hold.
            (self.data_share as u128 * self.limit as u128 / self.capacity as u128) as usize
        }
    }

    /// The most protected blocks: three quarters of the share, so that a
    /// quarter is always there for blocks read once to be read again in.
    fn protected_most(&self) -> usize {
        self.share() * 3 / 4
    }

    /// The oldest protected blocks back on probation, while the protected
    /// part is past its bound - each keeping its time of last use: the
    /// oldest on probation too, if not used again first.
    fn demote_protected(&mut self) {
        while self.protected.len() > self.protected_most() {
            let Some((used, oldest)) = self.protected.pop_first() else { break };
            self.probation.insert(used, oldest);
            if let Some(entry) = self.blocks.get_mut(&oldest) {
                entry.kind = Kind::Probation;
            }
        }
    }

    /// Block `number`, kept, used now: its entry moved to the newest
    /// place in its order - and, if it was read once in a run, to the
    /// protected part (the oldest protected one back on probation, past
    /// the protected part's bound). Its slot.
    fn touch(&mut self, number: u64) -> Option<u32> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.blocks.get_mut(&number)?;
        let (old, was) = (entry.used, entry.kind);
        entry.used = clock;
        if was == Kind::Probation {
            entry.kind = Kind::Protected;
        }
        let (now, slot) = (entry.kind, entry.slot);
        self.order_of(was).remove(&old);
        self.order_of(now).insert(clock, number);
        self.demote_protected();
        Some(slot)
    }

    /// The oldest block of data let go: from probation, else protected.
    /// False if none is kept. (Never held to be written: nothing to
    /// write first.)
    fn evict_data(&mut self) -> bool {
        match self.oldest_data() {
            Some(number) => {
                self.forget(number);
                true
            }
            None => false,
        }
    }

    /// The block of data to let go first: the oldest on probation, else
    /// the oldest protected.
    fn oldest_data(&self) -> Option<u64> {
        self.probation.first_key_value().or_else(|| self.protected.first_key_value()).map(|(_, &number)| number)
    }

    /// The metadata block to let go first: the oldest not held to be
    /// written.
    fn oldest_clean_meta(&self) -> Option<u64> {
        self.order.values().copied().find(|number| self.blocks.get(number).is_some_and(|entry| !entry.dirty))
    }

    /// Tells the hook (`with_discard`) of `slots`, let go: in runs of
    /// neighbouring slots, one call a run.
    fn discard_slots(&self, mut slots: Vec<u32>) {
        let Some(discard) = self.discard else { return };
        slots.sort_unstable();
        let mut runs = slots.iter().copied().peekable();
        while let Some(first) = runs.next() {
            let mut last = first;
            while runs.peek() == Some(&(last + 1)) {
                last += 1;
                runs.next();
            }
            discard(self.arena.at(first).cast(), (last - first + 1) as usize * BLOCK_SIZE);
        }
    }

    /// `Cache::set_limit` for this shard's part of the limit.
    fn set_limit(&mut self, blocks: usize) -> usize {
        self.limit = blocks.clamp(1, self.capacity);
        let mut gone = Vec::new();
        while self.data_held() > self.share() {
            let Some(number) = self.oldest_data() else { break };
            gone.extend(self.forget(number));
        }
        self.demote_protected();
        while self.blocks.len() > self.limit {
            let Some(number) = self.oldest_data().or_else(|| self.oldest_clean_meta()) else { break };
            gone.extend(self.forget(number));
        }
        let count = gone.len();
        self.discard_slots(gone);
        count
    }

    /// `Cache::drop_clean` for this shard: every block not held to be
    /// written let go, their pages told to the hook. How many.
    fn drop_clean(&mut self) -> usize {
        let clean: Vec<u64> = self.blocks.iter().filter(|(_, entry)| !entry.dirty).map(|(&number, _)| number).collect();
        let gone: Vec<u32> = clean.into_iter().filter_map(|number| self.forget(number)).collect();
        let count = gone.len();
        self.discard_slots(gone);
        count
    }

    /// Whether a block may be added without letting another go: under
    /// the limit, and - past the floor `with_room` set - with room on the
    /// machine.
    fn may_grow(&mut self) -> bool {
        if self.blocks.len() >= self.limit {
            return false;
        }
        let Some((floor, room)) = self.room else { return true };
        if self.blocks.len() < floor {
            return true;
        }
        if self.room_left == 0 {
            self.room_said = room();
            self.room_left = ROOM_EVERY;
        }
        self.room_left -= 1;
        self.room_said
    }

    /// Keeps block `number` of a run just read from the device, on
    /// probation - if it can without letting go of anything but data.
    /// Whether it was kept (not if it is kept already).
    fn keep_data(&mut self, number: u64, data: &[u8], generation: u64) -> bool {
        if self.share() == 0 || self.blocks.contains_key(&number) {
            return false;
        }
        if (self.data_held() >= self.share() || !self.may_grow()) && !self.evict_data() {
            // Full of metadata and held writes: never let go for data.
            return false;
        }
        let Some(slot) = self.arena.take() else { return false };
        let block: &Block = data.try_into().expect("a block's bytes");
        self.arena.put(slot, block);
        self.clock += 1;
        self.blocks.insert(number, Entry { slot, used: self.clock, dirty: false, checked: None, kind: Kind::Probation, generation, early: false });
        self.probation.insert(self.clock, number);
        true
    }

    /// Remembers `data` as block `number` (`dirty`: to be written), its
    /// bytes now of `generation`, evicting the least recently used block
    /// that is written already if the shard is full - after writing this
    /// shard's held blocks to `device`, if none is.
    fn remember<D: BlockDevice>(&mut self, number: u64, data: &Block, dirty: bool, generation: u64, device: &Lock<D>) -> Result<(), DeviceError> {
        if dirty {
            self.writes += 1;
        }
        self.clock += 1;
        let clock = self.clock;
        if let Some(entry) = self.blocks.get_mut(&number) {
            self.arena.put(entry.slot, data);
            let (old, was) = (entry.used, entry.kind);
            entry.used = clock;
            entry.dirty |= dirty;
            entry.checked = None; // new bytes: not yet checked
            entry.generation = generation;
            // New bytes: what was sent early is not them (the device
            // writes these after it, `write_early`'s order).
            if entry.early {
                entry.early = false;
                self.early -= 1;
            }
            // A block of the data share written: an ordinary entry from
            // now, held as any write (the share holds only clean blocks).
            if entry.dirty {
                entry.kind = Kind::Meta;
            }
            let (now, held) = (entry.kind, entry.dirty);
            self.order_of(was).remove(&old);
            self.order_of(now).insert(clock, number);
            if held {
                self.held.insert(number);
            }
            if dirty && self.looks {
                self.recent.push(number);
            }
            return Ok(());
        }
        // Data first: the cheaper to lose, and never held to be written.
        if !self.may_grow() && !self.evict_data() {
            if self.held.len() == self.blocks.len() {
                self.write_back(device)?;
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
        self.blocks.insert(number, Entry { slot, used: clock, dirty, checked: None, kind: Kind::Meta, generation, early: false });
        self.order.insert(clock, number);
        if dirty {
            self.held.insert(number);
            if self.looks {
                self.recent.push(number);
            }
        }
        Ok(())
    }

    /// Block `number` no longer kept: its entry, its place in the order
    /// of use, and its slot, all let go together. The slot, if it was
    /// kept.
    fn forget(&mut self, number: u64) -> Option<u32> {
        let entry = self.blocks.remove(&number)?;
        self.held.remove(&number);
        if entry.early {
            self.early -= 1;
        }
        self.order_of(entry.kind).remove(&entry.used);
        self.arena.give(entry.slot);
        Some(entry.slot)
    }

    /// This shard's blocks held to be written, written (a shard full of
    /// them, making room): see `write_held`.
    fn write_back<D: BlockDevice>(&mut self, device: &Lock<D>) -> Result<(), DeviceError> {
        let numbers: Vec<u64> = self.held.iter().copied().collect();
        let written = {
            let held: Vec<(u64, &Block)> = numbers.iter().map(|number| (*number, self.arena.get(self.blocks[number].slot))).collect();
            write_held(&mut *device.lock(), &held, false)
        };
        self.written(&numbers, written.is_ok());
        self.recent.clear();
        written
    }

    /// Blocks `numbers`, held, now written (`ok`): clean. Or not: what
    /// the device has there is not known, and they are forgotten.
    fn written(&mut self, numbers: &[u64], ok: bool) {
        for &number in numbers {
            if ok {
                if let Some(entry) = self.blocks.get_mut(&number) {
                    entry.dirty = false;
                    if entry.early {
                        entry.early = false;
                        self.early -= 1;
                    }
                }
                self.held.remove(&number);
            } else {
                self.forget(number);
            }
        }
    }
}

/// Blocks held to be written - `held`, in order of their numbers -
/// written to `device`: in runs of neighbouring blocks, all at once as
/// the device can; with `durable`, through `write_runs_durable`
/// (j115-commit-2).
fn write_held<D: BlockDevice>(device: &mut D, held: &[(u64, &Block)], durable: bool) -> Result<(), DeviceError> {
    if held.is_empty() {
        return Ok(());
    }
    // Runs of neighbouring blocks, each the blocks where they lie: the
    // device copies them once, to where they go (fs-bulk-1), not first
    // into buffers of their own here.
    let mut runs: Vec<(u64, Vec<&Block>)> = Vec::new();
    for &(number, data) in held {
        match runs.last_mut() {
            Some((first, blocks)) if *first + blocks.len() as u64 == number && blocks.len() < RUN_MAX => blocks.push(data),
            _ => runs.push((number, alloc::vec![data])),
        }
    }
    let views: Vec<(u64, &[&Block])> = runs.iter().map(|(first, blocks)| (*first, &blocks[..])).collect();
    device.write_block_runs(&views, durable)
}

/// The shard of `count` (a power of two) block `number` is in: its low
/// bits, masked as a u64 before they are an index.
fn shard_of(number: u64, count: usize) -> usize {
    (number & (count as u64 - 1)) as usize
}

/// How many times a miss reads the device again when a block was put in
/// its shard to be written while it read (`Cache::fetch`, j78-cache-2).
const FETCH_TRIES: u32 = 4;

/// What a read found of a block it gives (J78): the generation of the
/// entry that holds exactly those bytes, and the check kept on it - or
/// None, not kept.
type Kept = Option<(u64, Option<u32>)>;

/// A test's hook between a sum made outside the lock and its record
/// (`record`): what may happen in between, made to happen.
#[cfg(test)]
type Between<D> = Box<dyn Fn(&Cache<D>, u64) + Send + Sync>;

pub struct Cache<D: BlockDevice> {
    device: Lock<D>,
    /// A power of two of them; block `n` is in `n & (shards - 1)`.
    shards: Box<[Lock<Shard>]>,
    capacity: usize,
    /// The most blocks kept now: `capacity`, or less while a limit is
    /// set (j115-9). Each shard has its part.
    limit: usize,
    /// Where `Entry::generation` comes from: every number once.
    generation: AtomicU64,
    hits: AtomicU64,
    misses: AtomicU64,
    /// Checked reads answered by a check kept, nothing summed.
    sums_saved: AtomicU64,
    /// Whether the device said it does not write early (speed-write-1):
    /// then it is not asked again.
    no_early: bool,
    /// Whether an early write failed (speed-write-1): every write-back
    /// from then on fails, not only the first - a flush that is not a
    /// commit may be the one that hears of it, and the commit after it
    /// must not go on over blocks forgotten (third review).
    early_broken: Option<DeviceError>,
    /// Every shard's arena (after `shards`: dropped after them).
    _memory: Memory,
    #[cfg(test)]
    between: Option<Between<D>>,
    /// A test's hook in a miss, after the device's read and before the
    /// block is kept: what another reader may do meanwhile.
    #[cfg(test)]
    missed: Option<Between<D>>,
}

#[cfg(test)]
impl<D: BlockDevice> Cache<D> {
    /// The device, for another module's test to look at, no lock taken
    /// (the tests look between their calls, from one thread).
    pub(crate) fn peek_device(&self) -> &D {
        // SAFETY: as the tests' `d`.
        unsafe { self.device.peek() }
    }
}

/// `whole` split in `parts`: the first parts one more, so that together
/// they are `whole`.
fn part(whole: usize, parts: usize, index: usize) -> usize {
    whole / parts + usize::from(index < whole % parts)
}

impl<D: BlockDevice> Cache<D> {
    /// A cache of up to `capacity` blocks (at least one) over `device`,
    /// half of which may hold files' data (cache-data-1).
    pub fn new(device: D, capacity: usize) -> Cache<D> {
        Cache::with_data_share(device, capacity, capacity / 2)
    }

    /// As `new`, with at most `data_share` of the blocks files' data (at
    /// most `capacity`; 0 keeps no run, as before cache-data-1).
    pub fn with_data_share(device: D, capacity: usize, data_share: usize) -> Cache<D> {
        let shards = if capacity >= SHARDED_FROM { SHARDS } else { 1 };
        Cache::with_shards(device, capacity, data_share, shards)
    }

    /// As `with_data_share`, in `shards` shards (a power of two, at most
    /// the capacity): for tests of a small cache split as a big one is.
    pub fn with_shards(device: D, capacity: usize, data_share: usize, shards: usize) -> Cache<D> {
        let capacity = capacity.max(1);
        assert!(shards.is_power_of_two() && shards <= capacity, "shards: a power of two, at most the capacity");
        let data_share = data_share.min(capacity);
        let memory = Memory::new(capacity);
        let mut first = 0;
        let shards = (0..shards)
            .map(|n| {
                let slots = part(capacity, shards, n);
                let shard = Shard::new(&memory, first, slots, part(data_share, shards, n));
                first += slots;
                Lock::new(shard)
            })
            .collect();
        Cache {
            device: Lock::new(device),
            shards,
            capacity,
            limit: capacity,
            generation: AtomicU64::new(0),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            sums_saved: AtomicU64::new(0),
            no_early: false,
            early_broken: None,
            _memory: memory,
            #[cfg(test)]
            between: None,
            #[cfg(test)]
            missed: None,
        }
    }

    fn shard(&self, number: u64) -> &Lock<Shard> {
        &self.shards[shard_of(number, self.shards.len())]
    }

    /// A new generation for bytes put in an entry.
    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Relaxed) + 1
    }

    /// How many blocks of files' data are kept now.
    pub fn data_held(&self) -> usize {
        self.shards.iter().map(|shard| shard.lock().data_held()).sum()
    }

    /// At most `blocks` kept from now (Some), or as many as the cache
    /// was made for (None) - never under one, nor over the capacity
    /// (j115-9). Lowered, the cache lets go of clean blocks until it
    /// holds no more than that: the data share's first (to its share of
    /// the new limit, then further), read once before read again, then
    /// the metadata - the oldest of each first. A block held to be
    /// written is never let go; past the limit with nothing else to let
    /// go, they stay. The pages of the slots let go are told to the
    /// hook. Returns how many blocks were let go. (Each shard keeps its
    /// part of the limit.)
    pub fn set_limit(&mut self, blocks: Option<usize>) -> usize {
        self.limit = blocks.unwrap_or(self.capacity).clamp(1, self.capacity);
        let (limit, count) = (self.limit, self.shards.len());
        self.shards.iter_mut().enumerate().map(|(n, shard)| shard.get_mut().set_limit(part(limit, count, n))).sum()
    }

    /// Every block not held to be written let go at once, and the pages
    /// of their slots told to the hook (`with_discard`), so that the
    /// frames go back to the machine (fs-cache-2): for hibernation, whose
    /// image holds every page in use - the cache's, a quarter of the file
    /// service's memory since j115-11, were half of it - and whose resume
    /// needs a free frame for each page of it. The limit is left as it
    /// is: the cache grows again as it is used. How many were let go.
    pub fn drop_clean(&mut self) -> usize {
        self.shards.iter_mut().map(|shard| shard.get_mut().drop_clean()).sum()
    }

    /// The most blocks kept now (`set_limit`).
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// How many blocks are kept now.
    pub fn len(&self) -> usize {
        self.shards.iter().map(|shard| shard.lock().blocks.len()).sum()
    }

    /// Whether no block is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many shards the blocks are in (J78).
    pub fn shards(&self) -> usize {
        self.shards.len()
    }

    /// The cache, told of slots `set_limit` lets go through `hook`: the
    /// address and length of each run (whole blocks, block-aligned), for
    /// their pages to be given back. Nothing in the cache reaches a slot
    /// let go until it is taken again and written whole.
    pub fn with_discard(mut self, hook: fn(*mut u8, usize)) -> Cache<D> {
        for shard in self.shards.iter_mut() {
            shard.get_mut().discard = Some(hook);
        }
        self
    }

    /// The cache, asking `room` before it holds one more block than
    /// `floor` (fs-mount-mem-1): with no room on the machine it lets a
    /// block go to take the new one - data first, then the oldest clean
    /// metadata, as at the limit - and does not grow. Each block is a
    /// page of its own, so a cache that grows takes the machine's frames
    /// one by one, and the file service's reaction to memory running low
    /// (`set_limit`, from its serve loop) comes only once it gets to run:
    /// a file service started again under a program that was swapping
    /// filled its cache with swapd's writes - about 400 blocks for each
    /// MiB - down to the kernel's reserve, before it could. Asked once
    /// every ROOM_EVERY blocks added, not for each: a system call. (Each
    /// shard has its part of the floor.)
    pub fn with_room(mut self, floor: usize, room: fn() -> bool) -> Cache<D> {
        let count = self.shards.len();
        for (n, shard) in self.shards.iter_mut().enumerate() {
            shard.get_mut().room = Some((part(floor, count, n), room));
        }
        self
    }

    /// Checked reads answered without summing the block: its check kept
    /// from an earlier read or write (J115).
    pub fn sums_saved(&self) -> u64 {
        self.sums_saved.load(Relaxed)
    }

    /// Reads answered from memory, and reads that went to the device.
    pub fn stats(&self) -> (u64, u64) {
        (self.hits.load(Relaxed), self.misses.load(Relaxed))
    }

    /// The device, to look at - held from readers' misses until the
    /// guard goes (J78).
    pub fn device(&self) -> Guard<'_, D> {
        self.device.lock()
    }

    /// The device, for what it keeps of its own (an encrypted volume's
    /// key slots): not its blocks, which this cache may hold.
    pub fn device_mut(&mut self) -> &mut D {
        self.device.get_mut()
    }

    /// Drops the cache, handing the device back. What it holds to be
    /// written is dropped with it, as a power cut would: flush first.
    pub fn into_device(self) -> D {
        self.device.into_inner()
    }

    /// How many blocks wait to be written.
    pub fn held(&self) -> usize {
        self.shards.iter().map(|shard| shard.lock().held.len()).sum()
    }

    /// `data` held as block `number`, to be written (`&mut`: the writer),
    /// with `check` kept if it is given.
    fn hold(&mut self, number: u64, data: &Block, check: Option<u32>) -> Result<(), DeviceError> {
        let generation = self.next_generation();
        let shard = self.shards[shard_of(number, self.shards.len())].get_mut();
        shard.remember(number, data, true, generation, &self.device)?;
        if let (Some(check), Some(entry)) = (check, shard.blocks.get_mut(&number)) {
            entry.checked = Some(check);
        }
        Ok(())
    }

    /// Every block held to be written, written: from every shard, in
    /// runs of neighbouring blocks, all at once as the device can. On an
    /// error, what was held is forgotten (see the rules above). With
    /// `durable` the device's flush with it: what was held and every
    /// write before it on the medium when this returns
    /// (`write_runs_durable`, j115-commit-2 - one request where a disk
    /// with Force Unit Access can, else the writes and then a flush); with
    /// nothing held, the device's flush all the same.
    ///
    /// Blocks sent early (speed-write-1, `write_held_early`) are first
    /// waited for: if the device did every one (`early_written`), they
    /// are written already and only the rest go now, and they count as
    /// written only once the rest are, and then as the rest do (with
    /// `durable`, flushed with them). If not, this fails as a failed
    /// write does.
    fn write_back_as(&mut self, durable: bool) -> Result<(), DeviceError> {
        let Cache { device, shards, early_broken, .. } = self;
        // Always asked, even with nothing marked early: a failure the
        // device noted for blocks since dropped or held anew is answered
        // here, not left for a later commit to take as its own.
        //
        // A failure fails this write-back, as a failed write of its own
        // would (second review of speed-write-1): an early write that was
        // not answered in time may still land later - its old bytes over
        // the block's newer ones - so writing the block again and going
        // on could leave a commit that returned Ok with a block of its
        // tree spoiled after it. Everything held is forgotten (the rules
        // above), and the commit fails: nothing of it is taken as there.
        if let Err(error) = (*early_broken).map_or_else(|| device.get_mut().early_written(), Err) {
            *early_broken = Some(error);
            for shard in shards.iter_mut() {
                let shard = shard.get_mut();
                let numbers: Vec<u64> = shard.held.iter().copied().collect();
                shard.written(&numbers, false);
                shard.recent.clear();
            }
            return Err(error);
        }
        let (numbers, written) = {
            let mut held: Vec<(u64, &Block)> = Vec::new();
            let mut numbers: Vec<u64> = Vec::new();
            for shard in shards.iter_mut() {
                let shard: &Shard = shard.get_mut();
                for &number in &shard.held {
                    let entry = &shard.blocks[&number];
                    numbers.push(number);
                    if !entry.early {
                        held.push((number, shard.arena.get(entry.slot)));
                    }
                }
            }
            if numbers.is_empty() {
                for shard in shards.iter_mut() {
                    shard.get_mut().recent.clear();
                }
                return if durable { device.get_mut().flush() } else { Ok(()) };
            }
            held.sort_unstable_by_key(|&(number, _)| number);
            let written = if held.is_empty() {
                // Every one written early: they need only the flush.
                if durable { device.get_mut().flush() } else { Ok(()) }
            } else {
                write_held(device.get_mut(), &held, durable)
            };
            (numbers, written)
        };
        let count = shards.len();
        for number in numbers {
            shards[shard_of(number, count)].get_mut().written(&[number], written.is_ok());
        }
        // Nothing held now: nothing for write-behind to look at.
        for shard in shards.iter_mut() {
            shard.get_mut().recent.clear();
        }
        written
    }

    /// Block `number` into `buffer`: from memory, or from the device and
    /// then kept. What was found (`Kept`).
    fn fetch(&self, number: u64, buffer: &mut Block) -> Result<Kept, DeviceError> {
        let shard = self.shard(number);
        let mut tries = 0;
        loop {
            tries += 1;
            let writes = {
                let mut held = shard.lock();
                if let Some(slot) = held.touch(number) {
                    *buffer = *held.arena.get(slot);
                    self.hits.fetch_add(1, Relaxed);
                    let entry = &held.blocks[&number];
                    return Ok(Some((entry.generation, entry.checked)));
                }
                held.writes
            };
            // The shard let go while the device reads: other readers of it
            // go on.
            self.device.lock().read_block(number, buffer)?;
            self.misses.fetch_add(1, Relaxed);
            #[cfg(test)]
            if let Some(missed) = &self.missed {
                missed(self, number);
            }
            let mut held = shard.lock();
            if let Some(entry) = held.blocks.get(&number) {
                // Kept by another reader meanwhile: its copy, the one the
                // cache gives from now on.
                *buffer = *held.arena.get(entry.slot);
                return Ok(Some((entry.generation, entry.checked)));
            }
            if held.writes != writes {
                // A block put here to be written meanwhile, and let go
                // (`Shard::writes`): what was read may be older than the
                // device now has. Read again - a few times: the count is
                // the whole shard's, so readers' mends of other blocks
                // could keep this one waiting. Then the bytes are given
                // as read but not kept, so nothing older stays: only a
                // mend (metadata, found bad) comes between, and a reader
                // given the bytes from before it finds them bad again.
                if tries < FETCH_TRIES {
                    continue;
                }
                return Ok(None);
            }
            let generation = self.next_generation();
            held.remember(number, buffer, false, generation, &self.device)?;
            return Ok(Some((generation, None)));
        }
    }

    /// A match of `check`, summed outside the lock on a copy of block
    /// `number` taken when its entry was of `generation`, kept on the
    /// entry - only if it still is: else its bytes are not the ones
    /// summed, and nothing is kept (J78: they are summed again next time).
    fn record(&self, number: u64, generation: u64, check: u32) {
        #[cfg(test)]
        if let Some(between) = &self.between {
            between(self, number);
        }
        let mut held = self.shard(number).lock();
        if let Some(entry) = held.blocks.get_mut(&number) {
            if entry.generation == generation {
                entry.checked = Some(check);
            }
        }
    }

    /// Blocks `first`... into `buffer`: those kept from memory, each run
    /// of the others one read of the device, kept in the data share
    /// (cache-data-1) - unless not to `keep` them (`read_blocks_once`,
    /// fs-cache-2). Then, given `checks`, each block judged as
    /// `read_checked_block` judges one - outside every lock. The first
    /// block that does not match, by its place in the run.
    fn fetch_run(&self, first: u64, buffer: &mut [u8], checks: Option<&[u32]>, keep: bool) -> Result<Option<usize>, DeviceError> {
        let size = core::mem::size_of::<Block>();
        let count = buffer.len() / size;
        let mut kept: Vec<Kept> = Vec::new();
        if checks.is_some() {
            kept.resize(count, None);
        }
        let mut writes: Vec<u64> = Vec::new();
        let mut n = 0;
        while n < count {
            {
                let mut held = self.shard(first + n as u64).lock();
                if let Some(slot) = held.touch(first + n as u64) {
                    buffer[n * size..(n + 1) * size].copy_from_slice(&held.arena.get(slot)[..]);
                    self.hits.fetch_add(1, Relaxed);
                    if checks.is_some() {
                        let entry = &held.blocks[&(first + n as u64)];
                        kept[n] = Some((entry.generation, entry.checked));
                    }
                    n += 1;
                    continue;
                }
                // Each missed block's shard's writes, noted under its lock
                // before the device is read (`Shard::writes`).
                writes.clear();
                writes.push(held.writes);
            }
            let mut end = n + 1;
            while end < count {
                let held = self.shard(first + end as u64).lock();
                if held.blocks.contains_key(&(first + end as u64)) {
                    break;
                }
                writes.push(held.writes);
                end += 1;
            }
            self.device.lock().read_blocks(first + n as u64, &mut buffer[n * size..end * size])?;
            self.misses.fetch_add((end - n) as u64, Relaxed);
            #[cfg(test)]
            if let Some(missed) = &self.missed {
                missed(self, first + n as u64);
            }
            for k in n..end {
                let number = first + k as u64;
                let bytes = &mut buffer[k * size..(k + 1) * size];
                let mut held = self.shard(number).lock();
                if let Some(entry) = held.blocks.get(&number) {
                    // Kept meanwhile (a reader, or a mend): its copy, as
                    // `fetch` gives.
                    bytes.copy_from_slice(&held.arena.get(entry.slot)[..]);
                    if checks.is_some() {
                        kept[k] = Some((entry.generation, entry.checked));
                    }
                    continue;
                }
                if held.writes != writes[k - n] {
                    // Put here to be written and let go meanwhile: what
                    // was read may be older than the device has. This
                    // block again, alone (`fetch` reads until it holds).
                    drop(held);
                    let mut block: Block = [0; core::mem::size_of::<Block>()];
                    let found = self.fetch(number, &mut block)?;
                    bytes.copy_from_slice(&block[..]);
                    if checks.is_some() {
                        kept[k] = found;
                    }
                    continue;
                }
                // Kept first, so that a match is kept with it: the bytes
                // kept are the bytes summed (`keep_data` copies these).
                if !keep {
                    continue;
                }
                let generation = self.next_generation();
                if held.keep_data(number, bytes, generation) && checks.is_some() {
                    kept[k] = Some((generation, None));
                }
            }
            n = end;
        }
        let Some(checks) = checks else { return Ok(None) };
        debug_assert_eq!(checks.len(), count, "a check for every block");
        let mut bad = None;
        for (n, kept) in kept.into_iter().enumerate() {
            let check = checks.get(n).copied().unwrap_or(0);
            if check == 0 {
                continue;
            }
            if kept.is_some_and(|(_, checked)| checked == Some(check)) {
                self.sums_saved.fetch_add(1, Relaxed);
                continue;
            }
            if block_check(&buffer[n * size..(n + 1) * size]) != check {
                bad.get_or_insert(n);
                continue;
            }
            if let Some((generation, _)) = kept {
                self.record(first + n as u64, generation, check);
            }
        }
        Ok(bad)
    }
}

impl<D: BlockDevice> BlockDevice for Cache<D> {
    /// Every read has its `&self` form (J78): see the module.
    const SHARED: bool = true;

    fn read_block_shared(&self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.fetch(number, buffer).map(|_| ())
    }

    /// From memory, a check kept for these bytes answers without
    /// summing them; else they are summed - outside the lock, on the
    /// copy given - and a match is kept, if the entry still holds those
    /// bytes (`record`). A block not here is read from the device and
    /// kept, as `read_block` does.
    fn read_checked_block_shared(&self, number: u64, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        let kept = self.fetch(number, buffer)?;
        if kept.is_some_and(|(_, checked)| checked == Some(check)) {
            self.sums_saved.fetch_add(1, Relaxed);
            return Ok(true);
        }
        let good = block_check(buffer) == check;
        if let (true, Some((generation, _))) = (good, kept) {
            self.record(number, generation, check);
        }
        Ok(good)
    }

    /// Blocks already here come from memory; each run of the others is
    /// one read of the device, and its blocks are kept in the data share
    /// (cache-data-1: on probation, as the module says - not at the cost
    /// of the blocks every request needs, the tree, the directories and
    /// the inodes). A run that fails is not kept.
    fn read_blocks_shared(&self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.fetch_run(first, buffer, None, true).map(|_| ())
    }

    /// As `read_blocks_shared`, but the blocks read from the device are
    /// not kept (fs-cache-2): no slot taken for them, so no page of the
    /// arena touched for the first time, and nothing the cache holds
    /// let go to make room. Those it holds already are given from memory.
    fn read_blocks_once_shared(&self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.fetch_run(first, buffer, None, false).map(|_| ())
    }

    /// `read_blocks`, each block checked as `read_checked_block` checks
    /// one (j115-files-1): from memory, a check kept for its bytes answers
    /// without summing them; else they are summed, here or as they come
    /// from the device, and a match is kept with the block. A block that
    /// does not match keeps no check - read again, it is summed again.
    /// Every block is read and kept as `read_blocks` does, whatever the
    /// sums say: the caller throws the whole run away on a mismatch.
    fn read_checked_blocks_shared(&self, first: u64, buffer: &mut [u8], checks: &[u32]) -> Result<Option<usize>, DeviceError> {
        self.fetch_run(first, buffer, Some(checks), true)
    }

    /// A block held to be written: what is held (it is what the medium
    /// will have). Any other: forgotten here, and read from the device -
    /// a scrub asks what the disk holds, not what this cache remembers.
    fn read_medium_shared(&self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        {
            let mut held = self.shard(number).lock();
            match held.blocks.get(&number) {
                Some(entry) if entry.dirty => {
                    *buffer = *held.arena.get(entry.slot);
                    return Ok(());
                }
                _ => {
                    held.forget(number);
                }
            }
        }
        self.device.lock().read_medium(number, buffer)
    }

    /// Held, as a write: sealed with the volume's key when it goes.
    fn mend_shared(&self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.device.lock().key_block(number, 0);
        let generation = self.next_generation();
        self.shard(number).lock().remember(number, buffer, true, generation, &self.device)
    }

    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.read_block_shared(number, buffer)
    }

    fn read_blocks(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.read_blocks_shared(first, buffer)
    }

    fn read_blocks_once(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.read_blocks_once_shared(first, buffer)
    }

    fn read_checked_blocks(&mut self, first: u64, buffer: &mut [u8], checks: &[u32]) -> Result<Option<usize>, DeviceError> {
        self.read_checked_blocks_shared(first, buffer, checks)
    }

    fn read_checked_block(&mut self, number: u64, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        self.read_checked_block_shared(number, buffer, check)
    }

    /// Held, as `write_block`, with its check kept: read back, it is not
    /// summed again.
    fn write_checked_block(&mut self, number: u64, buffer: &Block, check: u32) -> Result<(), DeviceError> {
        self.hold(number, buffer, Some(check))
    }

    /// What is held, written; then the device's own flush - both at once
    /// where the device can (`write_runs_durable`, j115-commit-2).
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.write_back_as(true)
    }

    /// Held, to be written at the next flush (or when the cache needs
    /// the room).
    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.hold(number, buffer, None)
    }

    fn read_medium(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.read_medium_shared(number, buffer)
    }

    /// The blocks forgotten here too - what the device has there is no
    /// longer known - then the device told.
    fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
        let end = first.saturating_add(count);
        for shard in self.shards.iter_mut() {
            let shard = shard.get_mut();
            let gone: Vec<u64> = shard.blocks.range(first..end).map(|(&number, _)| number).collect();
            for number in gone {
                shard.forget(number);
            }
        }
        self.device.get_mut().discard(first, count)
    }

    fn discards(&mut self) -> bool {
        self.device.get_mut().discards()
    }

    fn blocks(&mut self) -> Option<u64> {
        self.device.get_mut().blocks()
    }

    fn cache_counts(&self) -> Option<(u64, u64)> {
        Some(self.stats())
    }

    fn cache_held(&self) -> usize {
        self.len()
    }

    fn cache_limit(&mut self, blocks: Option<usize>) -> usize {
        self.set_limit(blocks)
    }

    fn cache_drop(&mut self) -> usize {
        self.drop_clean()
    }

    fn key_block(&mut self, number: u64, user: u16) {
        self.device.get_mut().key_block(number, user)
    }

    fn user_key(&self, user: u16) -> Option<bool> {
        self.device.lock().user_key(user)
    }

    fn load_user_key(&mut self, user: u16, key: &[u8; 32]) -> bool {
        self.device.get_mut().load_user_key(user, key)
    }

    fn drop_user_key(&mut self, user: u16) -> bool {
        self.device.get_mut().drop_user_key(user)
    }

    fn user_key_is(&mut self, user: u16, key: &[u8; 32]) -> Option<bool> {
        self.device.get_mut().user_key_is(user, key)
    }

    /// Blocks `numbers`, free again before any commit used them: let go,
    /// those held to be written with them - never written. Then the
    /// device's own.
    fn drop_unwritten(&mut self, numbers: &[u64]) {
        let count = self.shards.len();
        for &number in numbers {
            self.shards[shard_of(number, count)].get_mut().forget(number);
        }
        self.device.get_mut().drop_unwritten(numbers)
    }

    /// Write-behind (speed-write-1; Linux's writeback of dirty pages and
    /// FreeBSD's clustered write-behind, `cluster_write`, which sends a
    /// run of a file's blocks as soon as it is whole): held blocks that
    /// `fresh` lets go, in runs of neighbours, each cut to a whole
    /// number of `least` (the rest waits for the blocks that follow it),
    /// sent to the device without waiting. They stay held, marked
    /// `early`: nothing is let go or counted written until the commit
    /// (`write_back_as`) hears from the device that every early write was
    /// done. A device that does not write early is not asked again.
    fn write_held_early(&mut self, least: usize, fresh: &dyn Fn(u64) -> bool) -> usize {
        if self.no_early {
            return 0;
        }
        let least = least.max(1);
        let Cache { device, shards, no_early, .. } = self;
        let (sent, looked, result) = {
            // Only the blocks held since the last look (`Shard::recent`),
            // and the ones it left for lack of neighbours (put back below).
            let mut unsent: Vec<(u64, &Block)> = Vec::new();
            for shard in shards.iter_mut() {
                let shard: &mut Shard = shard.get_mut();
                let mut recent = core::mem::take(&mut shard.recent);
                recent.sort_unstable();
                recent.dedup();
                let shard: &Shard = shard;
                for number in recent {
                    // (A block not `fresh` now stays so until the commit:
                    // not looked at again.)
                    if let Some(entry) = shard.blocks.get(&number) {
                        if entry.dirty && !entry.early && fresh(number) {
                            unsent.push((number, shard.arena.get(entry.slot)));
                        }
                    }
                }
            }
            unsent.sort_unstable_by_key(|&(number, _)| number);
            // Stretches of neighbours, each cut to whole `least`s, then in
            // runs of RUN_MAX at most as `write_held`'s.
            let mut runs: Vec<(u64, &[(u64, &Block)])> = Vec::new();
            let mut start = 0;
            while start < unsent.len() {
                let mut end = start + 1;
                while end < unsent.len() && unsent[end].0 == unsent[end - 1].0 + 1 {
                    end += 1;
                }
                let whole = (end - start) / least * least;
                for piece in unsent[start..start + whole].chunks(RUN_MAX) {
                    runs.push((piece[0].0, piece));
                }
                start = end;
            }
            let blocks: Vec<Vec<&Block>> = runs.iter().map(|(_, piece)| piece.iter().map(|&(_, data)| data).collect()).collect();
            let views: Vec<(u64, &[&Block])> = runs.iter().zip(&blocks).map(|((first, _), data)| (*first, &data[..])).collect();
            let sent: Vec<u64> = runs.iter().flat_map(|(_, piece)| piece.iter().map(|&(number, _)| number)).collect();
            let looked: Vec<u64> = unsent.iter().map(|&(number, _)| number).collect();
            let result = if views.is_empty() { Ok(true) } else { device.get_mut().write_early(&views) };
            (sent, looked, result)
        };
        let count = shards.len();
        let sent = match result {
            Ok(true) => sent,
            Ok(false) => {
                *no_early = true;
                for shard in shards.iter_mut() {
                    let shard = shard.get_mut();
                    shard.looks = false;
                    shard.recent = Vec::new();
                }
                return 0;
            }
            // None marked: each is written at the commit as if never sent
            // (after the device has waited for what was), or sent by a
            // later look.
            Err(_) => Vec::new(),
        };
        for &number in &sent {
            let shard = shards[shard_of(number, count)].get_mut();
            let entry = shard.blocks.get_mut(&number).expect("held");
            entry.early = true;
            shard.early += 1;
        }
        // What was looked at and not sent, for the next look: a tail
        // waiting for the blocks that follow it. (`sent` is a sorted
        // subset of `looked`.)
        for number in looked {
            if sent.binary_search(&number).is_err() {
                shards[shard_of(number, count)].get_mut().recent.push(number);
            }
        }
        sent.len()
    }

    fn cache_unsent(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| {
                let shard = shard.lock();
                shard.held.len() - shard.early
            })
            .sum()
    }

    /// The blocks held only to be read again let go (those waiting to be
    /// written stay: they go to the device, sealed, at the next flush);
    /// then the device's own.
    fn forget_cached(&mut self) {
        for shard in self.shards.iter_mut() {
            let shard = shard.get_mut();
            let clean: Vec<u64> = shard.blocks.iter().filter(|(_, entry)| !entry.dirty).map(|(&number, _)| number).collect();
            for number in clean {
                shard.forget(number);
            }
        }
        self.device.get_mut().forget_cached()
    }

    /// The device's own (its seal tree): nothing of it is cached here.
    fn scrub_own(&mut self) -> Result<Option<(u64, u64, u64)>, DeviceError> {
        self.device.get_mut().scrub_own()
    }

    fn shrinks_to(&mut self) -> Option<u64> {
        self.device.get_mut().shrinks_to()
    }

    /// The slot block is the device's own, written past the volume's
    /// blocks: nothing of it is cached here.
    fn rewrite_own_slots(&mut self) -> bool {
        self.device.get_mut().rewrite_own_slots()
    }

    fn own_slots_pending(&self) -> bool {
        self.device.lock().own_slots_pending()
    }

    fn check_own_slots(&mut self) -> Option<crate::seal::SlotsReport> {
        self.device.get_mut().check_own_slots()
    }

    /// What lies past the new end forgotten first (cache-data-1): those
    /// blocks are no longer the volume's, and a volume grown again later
    /// must read its new blocks from the device, not old copies kept
    /// here. Held writes past the end are the volume's error, and stay
    /// for the flush to report.
    fn shrink_own(&mut self, total: u64) -> Result<(), DeviceError> {
        for shard in self.shards.iter_mut() {
            let shard = shard.get_mut();
            let past: Vec<u64> = shard.blocks.range(total..).filter(|(_, entry)| !entry.dirty).map(|(&number, _)| number).collect();
            for number in past {
                shard.forget(number);
            }
        }
        self.device.get_mut().shrink_own(total)
    }

    fn grows_from(&mut self) -> Option<u64> {
        self.device.get_mut().grows_from()
    }

    fn grow_own(&mut self, total: u64) -> Result<(), DeviceError> {
        self.device.get_mut().grow_own(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::MemDevice;
    use crate::format::{empty_block, BLOCK_SIZE};
    use crate::volume::{format, Volume};

    impl<D: BlockDevice> Cache<D> {
        /// The one shard of a cache that has one, for a test's look.
        fn s(&self) -> &Shard {
            assert_eq!(self.shards.len(), 1, "a look at a cache of one shard");
            // SAFETY: the tests look between their calls, from one thread.
            unsafe { self.shards[0].peek() }
        }

        /// The device, for a test's look, with no lock taken (two looks
        /// in one statement would wait for each other with `device`).
        fn d(&self) -> &D {
            // SAFETY: as `s`.
            unsafe { self.device.peek() }
        }
    }

    /// Counts what reaches the device underneath.
    struct Counting {
        inner: MemDevice,
        reads: usize,
        writes: usize,
        /// Reads of several blocks at once, each one request.
        runs: usize,
        /// Runs written (each one request on a disk).
        written_runs: usize,
        /// Discards passed on to `inner` (cache-data-1's tests); off, a
        /// discard only empties the cache above, as the J115 tests use it.
        discards: bool,
    }

    impl Counting {
        fn new(blocks: u64) -> Counting {
            Counting { inner: MemDevice::new(blocks), reads: 0, writes: 0, runs: 0, written_runs: 0, discards: false }
        }
    }

    impl BlockDevice for Counting {
        fn read_blocks(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
            self.runs += 1;
            self.inner.read_blocks(first, buffer)
        }
        fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
            self.reads += 1;
            self.inner.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
            self.writes += 1;
            self.inner.write_block(number, buffer)
        }
        fn write_blocks(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
            self.written_runs += 1;
            let mut block = empty_block();
            for (n, part) in buffer.chunks_exact(BLOCK_SIZE).enumerate() {
                block.copy_from_slice(part);
                self.write_block(first + n as u64, &block)?;
            }
            Ok(())
        }
        fn flush(&mut self) -> Result<(), DeviceError> {
            self.inner.flush()
        }
        fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
            if self.discards {
                self.inner.discard(first, count)?;
            }
            Ok(())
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
        cache.device_mut().inner.write_block(3, &filled(9)).unwrap();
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
        // No data share: runs not kept, as before cache-data-1 (the data
        // share's own tests are below).
        let mut cache = Cache::with_data_share(cache.into_device(), 8, 0);
        let mut block = empty_block();
        cache.read_block(5, &mut block).unwrap(); // 5 is now kept
        let before = cache.d().reads;

        let mut run = alloc::vec![0u8; 10 * BLOCK_SIZE];
        cache.read_blocks(2, &mut run).unwrap(); // 2..12
        for n in 0..10 {
            assert!(run[n * BLOCK_SIZE..(n + 1) * BLOCK_SIZE].iter().all(|&b| b == (n + 2) as u8));
        }
        // 2..5 and 6..12: two requests, and block 5 from memory.
        assert_eq!(cache.d().runs, 2);
        assert_eq!(cache.d().reads, before);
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
        cache.device_mut().inner.blocks[3] = filled(7);
        let mut block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(7));
        block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(7));
        assert_eq!(cache.d().reads, 1);
        assert_eq!(cache.stats(), (1, 1));
    }

    #[test]
    fn writes_wait_for_a_flush_and_are_read_back_from_memory() {
        let mut cache = Cache::new(Counting::new(8), 4);
        cache.write_block(2, &filled(9)).unwrap();
        assert_eq!(cache.d().inner.blocks[2], empty_block(), "held, not on the device yet");
        let mut block = empty_block();
        cache.read_block(2, &mut block).unwrap();
        assert_eq!(block, filled(9));
        // Overwritten while held: one write at the flush, of the last.
        cache.write_block(2, &filled(10)).unwrap();
        cache.read_block(2, &mut block).unwrap();
        assert_eq!(block, filled(10));
        assert_eq!((cache.d().reads, cache.d().writes, cache.held()), (0, 0, 1));
        cache.flush().unwrap();
        assert_eq!(cache.d().inner.blocks[2], filled(10));
        assert_eq!((cache.d().writes, cache.held()), (1, 0));
        // Kept, written already: read from memory.
        cache.read_block(2, &mut block).unwrap();
        assert_eq!((block, cache.d().reads), (filled(10), 0));
    }

    #[test]
    fn neighbours_are_written_as_one_run_and_a_full_cache_writes_to_make_room() {
        let mut cache = Cache::new(Counting::new(16), 4);
        for n in [3, 4, 5, 9] {
            cache.write_block(n, &filled(n as u8)).unwrap();
        }
        // A fifth with all four held: they are written first, as runs.
        cache.write_block(12, &filled(12)).unwrap();
        assert_eq!((cache.d().written_runs, cache.d().writes, cache.held()), (2, 4, 1));
        cache.flush().unwrap();
        assert_eq!((cache.d().written_runs, cache.d().writes, cache.held()), (3, 5, 0));
        for n in [3, 4, 5, 9, 12] {
            assert_eq!(cache.d().inner.blocks[n], filled(n as u8));
        }
    }

    /// speed-write-1: held runs sent early - only whole `least`s of
    /// neighbours that `fresh` allows, the tail left to wait - stay held
    /// until the flush, which writes only the rest; a block given new
    /// bytes after it was sent is written again; one let go is not.
    #[test]
    fn held_runs_go_early_in_whole_runs_and_the_flush_writes_only_the_rest() {
        use crate::device::EarlyDisk;
        let mut cache = Cache::new(EarlyDisk::new(alloc::vec![empty_block(); 128], None), 128);
        for n in (10..20).chain(21..80).chain([100]) {
            cache.write_block(n, &filled(n as u8)).unwrap();
        }
        assert_eq!(cache.cache_unsent(), 70);
        // 10..20 is too short, 20 is not fresh, 21..80 is 59 long: 21..53
        // goes, 53..80 waits, and 100 alone waits.
        assert_eq!(cache.write_held_early(32, &|n| n != 20), 32);
        assert_eq!(cache.d().flying.iter().map(|(n, _)| *n).collect::<alloc::vec::Vec<_>>(), (21..53).collect::<alloc::vec::Vec<_>>());
        assert_eq!((cache.held(), cache.cache_unsent(), cache.s().early), (70, 38, 32));
        // Nothing more is whole yet.
        assert_eq!(cache.write_held_early(32, &|n| n != 20), 0);
        // New bytes for 30 after it went; 40 let go (freed before any
        // commit used it).
        cache.write_block(30, &filled(130)).unwrap();
        cache.drop_unwritten(&[40]);
        assert_eq!((cache.held(), cache.s().early), (69, 30));
        cache.flush().unwrap();
        assert_eq!((cache.held(), cache.s().early), (0, 0));
        // The early ones were not written again; 30 was, with its new bytes.
        let disk = cache.d();
        assert_eq!(disk.sent_early, 32);
        assert_eq!(disk.written, 69 - 30);
        for n in (10..20).chain(21..80).chain([100]) {
            // (40's early write landed all the same: a free block's.)
            let want = if n == 30 { filled(130) } else { filled(n as u8) };
            assert!(disk.inner.blocks[n as usize] == want, "block {n}");
        }
    }

    /// speed-write-1: a device that does not write early is asked once.
    #[test]
    fn a_device_that_does_not_write_early_is_not_asked_again() {
        let mut cache = Cache::new(MemDevice::new(64), 64);
        for n in 0..40 {
            cache.write_block(n, &filled(n as u8)).unwrap();
        }
        assert_eq!(cache.write_held_early(32, &|_| true), 0);
        assert!(cache.no_early);
        assert_eq!((cache.held(), cache.cache_unsent()), (40, 40));
        cache.flush().unwrap();
        assert_eq!(cache.held(), 0);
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
            entries: alloc::vec::Vec<(u64, u64, bool)>,
            clock: u64,
        }
        impl Model {
            fn touch(&mut self, number: u64) -> bool {
                match self.entries.iter_mut().find(|e| e.0 == number) {
                    Some(entry) => {
                        self.clock += 1;
                        entry.1 = self.clock;
                        true
                    }
                    None => false,
                }
            }
            fn remember(&mut self, number: u64, held: bool) {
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
        // No data share (cache-data-1): the model is of the metadata's
        // order alone, which the share leaves as it was.
        let mut cache = Cache::with_data_share(Counting::new(24), 5, 0);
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
            let number = next(24);
            match next(10) {
                0..=4 => {
                    cache.read_block(number, &mut block).unwrap();
                    assert_eq!(block, filled(truth[number as usize]), "step {step}: block {number} read");
                    if !model.touch(number) {
                        model.remember(number, false);
                    }
                }
                5 => {
                    let count = 1 + next(4);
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
            let mut kept: alloc::vec::Vec<u64> = cache.s().blocks.keys().copied().collect();
            let mut expected: alloc::vec::Vec<u64> = model.entries.iter().map(|e| e.0).collect();
            expected.sort_unstable();
            kept.sort_unstable();
            assert_eq!(kept, expected, "step {step}: the blocks kept");
            assert_eq!(cache.s().order.len(), cache.s().blocks.len(), "step {step}: an index entry for each block");
            for (&used, &number) in &cache.s().order {
                assert_eq!(cache.s().blocks[&number].used, used, "step {step}: block {number}'s index entry");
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
        assert_eq!(cache.d().reads, 4);
        for number in [0, 2, 3] {
            cache.read_block(number, &mut block).unwrap();
        }
        assert_eq!(cache.d().reads, 4, "0, 2 and 3 were still remembered");
        cache.read_block(1, &mut block).unwrap();
        assert_eq!(cache.d().reads, 5, "1 was not");
        assert!(cache.s().blocks.len() <= 3);
    }

    #[test]
    fn errors_pass_through_and_a_failed_write_is_forgotten() {
        let mut cache = Cache::new(MemDevice::new(4), 4);
        let mut block = empty_block();
        assert!(cache.read_block(99, &mut block).is_err());
        assert_eq!(cache.stats(), (0, 0), "a failed read is not remembered");

        cache.write_block(1, &filled(1)).unwrap();
        cache.flush().unwrap();
        cache.device_mut().writes_left = Some(0);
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
            for (number, entry) in &cache.s().blocks {
                assert!(
                    *cache.s().arena.get(entry.slot) == cache.d().blocks[*number as usize],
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
        assert_eq!(cache.s().order.len() + cache.s().probation.len() + cache.s().protected.len(), cache.s().blocks.len(), "a key in the orders of use for each block, no more");
        for (order, kind) in [(&cache.s().order, Kind::Meta), (&cache.s().probation, Kind::Probation), (&cache.s().protected, Kind::Protected)] {
            for (used, number) in order {
                assert_eq!(cache.s().blocks.get(number).map(|entry| (entry.used, entry.kind)), Some((*used, kind)), "block {number}'s key is its own, in its kind's order");
            }
        }
        // cache-data-1's bounds: the share, its protected part, and no
        // block of the share held to be written.
        assert!(cache.data_held() <= cache.s().share(), "the data share overfull");
        assert!(cache.s().protected.len() <= cache.s().protected_most(), "the protected part overfull");
        assert!(cache.s().blocks.values().all(|entry| entry.kind == Kind::Meta || !entry.dirty), "a block of the data share held to be written");
        // The held set is exactly the entries held to be written.
        assert!(cache.s().held.iter().copied().eq(cache.s().blocks.iter().filter(|(_, entry)| entry.dirty).map(|(&number, _)| number)), "the held set is not the entries held to be written");
        assert!(cache.s().blocks.len() <= cache.capacity);
        assert!(cache.s().arena.fresh <= cache.capacity);
        let mut slots: Vec<u32> = cache.s().blocks.values().map(|entry| entry.slot).chain(cache.s().arena.free.iter().copied()).collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), cache.s().blocks.len() + cache.s().arena.free.len(), "no slot held twice");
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
        let mut kept: Vec<u64> = cache.s().blocks.keys().copied().collect();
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
        for round in 0..200u64 {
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
            assert!(cache.s().arena.fresh <= 5);
        }
    }

    // ---- fs-mount-mem-1: no growth while the machine has no room ------------

    #[test]
    fn with_no_room_the_cache_stays_at_its_floor_and_keeps_every_block_right() {
        // A file service started again while a program swaps: swapd's
        // writes, and its reads, through a cache that may hold 64 but
        // whose machine has no room past 6. Every write still reaches
        // the device, every read is what was written, and the arena takes
        // no page past the floor (and the few asked for between looks).
        fn no_room() -> bool {
            false
        }
        let mut cache = Cache::new(Counting::new(256), 64).with_room(6, no_room);
        let mut block = empty_block();
        for round in 0..300u64 {
            let number = (round * 13) % 200;
            let mut data = empty_block();
            data[0] = round as u8;
            data[BLOCK_SIZE - 1] = number as u8;
            cache.write_block(number, &data).unwrap();
            if round % 5 == 0 {
                cache.flush().unwrap();
            }
            cache.read_block(number, &mut block).unwrap();
            assert_eq!((block[0], block[BLOCK_SIZE - 1]), (round as u8, number as u8));
            consistent(&cache);
            assert!(cache.s().blocks.len() <= 6, "grew to {} with no room", cache.s().blocks.len());
            assert!(cache.s().arena.fresh <= 6, "took {} slots with no room", cache.s().arena.fresh);
        }
        // Runs read (the data share): not kept past the floor either.
        let mut run = alloc::vec![0u8; 16 * BLOCK_SIZE];
        cache.read_blocks(100, &mut run).unwrap();
        consistent(&cache);
        assert!(cache.s().arena.fresh <= 6);
        cache.flush().unwrap();
        for number in 0..200u64 {
            let rounds: Vec<u64> = (0..300u64).filter(|round| (round * 13) % 200 == number).collect();
            if let Some(&last) = rounds.last() {
                cache.device_mut().inner.read_block(number, &mut block).unwrap();
                assert_eq!((block[0], block[BLOCK_SIZE - 1]), (last as u8, number as u8), "block {number} on the device");
            }
        }
    }

    #[test]
    fn room_is_asked_only_past_the_floor_and_the_cache_grows_again_when_there_is_some() {
        use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        static ROOM: AtomicBool = AtomicBool::new(true);
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        fn room() -> bool {
            ASKED.fetch_add(1, Ordering::Relaxed);
            ROOM.load(Ordering::Relaxed)
        }
        let mut cache = Cache::new(Counting::new(512), 400).with_room(10, room);
        let mut block = empty_block();
        for number in 0..10 {
            cache.read_block(number, &mut block).unwrap();
        }
        assert_eq!(ASKED.load(Ordering::Relaxed), 0, "asked under the floor");
        // Room: it grows as without the hook - asked once every ROOM_EVERY.
        for number in 10..100 {
            cache.read_block(number, &mut block).unwrap();
        }
        assert_eq!(cache.len(), 100);
        assert_eq!(ASKED.load(Ordering::Relaxed), 90usize.div_ceil(ROOM_EVERY as usize));
        // None: at most ROOM_EVERY more (what the last look allowed), then
        // each new block takes an old one's slot.
        ROOM.store(false, Ordering::Relaxed);
        for number in 100..300 {
            cache.read_block(number, &mut block).unwrap();
        }
        consistent(&cache);
        assert!(cache.len() <= 100 + ROOM_EVERY as usize, "{} with no room", cache.len());
        let held = cache.len();
        // Room again: it grows again, to its limit.
        ROOM.store(true, Ordering::Relaxed);
        for number in 300..500 {
            cache.read_block(number, &mut block).unwrap();
        }
        consistent(&cache);
        // (The last look's no holds for up to ROOM_EVERY blocks more.)
        assert!(cache.len() >= held + 200 - ROOM_EVERY as usize, "{} after room came back, from {held}", cache.len());
    }

    #[test]
    fn with_no_room_and_every_block_held_to_be_written_they_are_written_to_make_room() {
        // A commit bigger than the floor, with no room: the held blocks
        // go to the device early (as at a full cache), never lost, and
        // the flush writes the rest.
        fn no_room() -> bool {
            false
        }
        let mut cache = Cache::new(Counting::new(64), 32).with_room(4, no_room);
        for number in 0..20u64 {
            cache.write_block(number, &filled(number as u8 + 1)).unwrap();
            consistent(&cache);
            assert!(cache.s().blocks.len() <= 4);
        }
        assert!(cache.d().writes > 0, "nothing written early");
        cache.flush().unwrap();
        let mut block = empty_block();
        for number in 0..20u64 {
            cache.device_mut().inner.read_block(number, &mut block).unwrap();
            assert_eq!(block, filled(number as u8 + 1), "block {number}");
        }
    }

    #[test]
    fn a_volume_over_a_cache_with_no_room_reads_back_every_file() {
        // The whole volume through such a cache: files written in pieces
        // over others (copy-on-write, as swapd's file is), read back right,
        // and the cache no bigger than its floor.
        fn no_room() -> bool {
            false
        }
        let mut device = MemDevice::new(4096);
        format(&mut device, 4096).unwrap();
        let mut volume = Volume::mount(Cache::new(device, 2048).with_room(64, no_room)).unwrap();
        let piece = |n: u64| alloc::vec![(n % 251) as u8 + 1; 64 * BLOCK_SIZE];
        volume.put("swap", &alloc::vec![0u8; 512 * BLOCK_SIZE]).unwrap();
        for n in 0..24u64 {
            volume.write_at("swap", (n % 8) * 64 * BLOCK_SIZE as u64, &piece(n)).unwrap();
            assert!(volume.device().len() <= 64, "{} blocks with no room", volume.device().len());
        }
        let info = volume.lookup("swap").unwrap();
        let bytes = volume.read_all(&info).unwrap();
        for slot in 0..8u64 {
            let last = (0..24u64).filter(|n| n % 8 == slot).last().unwrap();
            let at = slot as usize * 64 * BLOCK_SIZE;
            assert!(bytes[at..at + 64 * BLOCK_SIZE] == piece(last)[..], "piece {slot}");
        }
        assert!(volume.device().s().arena.fresh <= 64);
        let device = volume.into_device().into_device();
        let mut device = device;
        let report = crate::check::check(&mut device).unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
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
    fn a_run_read_checked_keeps_a_check_only_for_the_bytes_it_matched() {
        // j115-files-1: a file's data, read in runs. Blocks 2, 3, 4 on the
        // device, not in the cache; a data share of 8.
        let mut cache = Cache::with_data_share(Counting::new(16), 16, 8);
        let blocks = [filled(2), filled(3), filled(4)];
        for (n, block) in blocks.iter().enumerate() {
            cache.device_mut().inner.write_block(2 + n as u64, block).unwrap();
        }
        let checks: Vec<u32> = blocks.iter().map(|b| block_check(b)).collect();
        let mut run = alloc::vec![0u8; 3 * BLOCK_SIZE];
        // A wrong check for the middle one: it is the one said, the run
        // is read whole, and only the two that matched keep a check.
        let wrong = [checks[0], checks[1] ^ 1, checks[2]];
        assert_eq!(cache.read_checked_blocks(2, &mut run, &wrong).unwrap(), Some(1));
        assert_eq!((cache.d().runs, cache.sums_saved()), (1, 0));
        assert_eq!(run, [blocks[0], blocks[1], blocks[2]].concat());
        // Asked again with the wrong one, from memory: summed again and
        // refused again (no check was kept for it); the other two
        // answered by their kept checks.
        assert_eq!(cache.read_checked_blocks(2, &mut run, &wrong).unwrap(), Some(1));
        assert_eq!((cache.d().runs, cache.sums_saved()), (1, 2));
        // The right checks: the middle one summed - and matches.
        assert_eq!(cache.read_checked_blocks(2, &mut run, &checks).unwrap(), None);
        assert_eq!((cache.d().runs, cache.sums_saved()), (1, 4));
        // All three kept: nothing summed, nothing read from the device.
        assert_eq!(cache.read_checked_blocks(2, &mut run, &checks).unwrap(), None);
        assert_eq!((cache.d().runs, cache.sums_saved()), (1, 7));
        // A wrong check is never answered by a kept one.
        assert_eq!(cache.read_checked_blocks(2, &mut run, &wrong).unwrap(), Some(1));
        // A check of 0 is no check: nothing summed, nothing refused.
        let saved = cache.sums_saved();
        assert_eq!(cache.read_checked_blocks(2, &mut run, &[0, 0, 0]).unwrap(), None);
        assert_eq!(cache.sums_saved(), saved);
        // New bytes forget the check: the old one no longer matches.
        cache.write_block(3, &filled(9)).unwrap();
        assert_eq!(cache.read_checked_blocks(2, &mut run, &checks).unwrap(), Some(1));
        assert_eq!(&run[BLOCK_SIZE..2 * BLOCK_SIZE], &filled(9)[..]);
    }

    #[test]
    fn a_run_let_go_is_summed_again_from_what_the_device_holds() {
        // j115-files-1: data read and checked, kept with its check; damaged on
        // the device; let go - read again, it is summed again and fails.
        let mut cache = Cache::with_data_share(Counting::new(16), 4, 2);
        let good = [filled(5), filled(6)];
        for (n, block) in good.iter().enumerate() {
            cache.device_mut().inner.write_block(1 + n as u64, block).unwrap();
        }
        let checks = [block_check(&good[0]), block_check(&good[1])];
        let mut run = alloc::vec![0u8; 2 * BLOCK_SIZE];
        assert_eq!(cache.read_checked_blocks(1, &mut run, &checks).unwrap(), None);
        cache.device_mut().inner.write_block(2, &filled(7)).unwrap();
        // Still kept (on probation, once read): its check answers.
        let saved = cache.sums_saved();
        let mut one = alloc::vec![0u8; BLOCK_SIZE];
        assert_eq!(cache.read_checked_blocks(2, &mut one, &checks[1..]).unwrap(), None);
        assert_eq!(cache.sums_saved(), saved + 1);
        // Two other blocks of data push block 1 (on probation) and then
        // block 8 out of the share; block 2, read twice, stays...
        let mut other = alloc::vec![0u8; 2 * BLOCK_SIZE];
        cache.read_blocks(8, &mut other).unwrap();
        assert_eq!(cache.read_checked_blocks(1, &mut run, &checks).unwrap(), None);
        // ...until everything clean is let go: then it is what the
        // device holds, summed again, and refused.
        cache.forget_cached();
        assert_eq!(cache.read_checked_blocks(1, &mut run, &checks).unwrap(), Some(1));
        assert_eq!(&run[BLOCK_SIZE..], &filled(7)[..]);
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

    // ---- cache-data-1: files' data kept --------------------------------------

    /// A device of `blocks` blocks, block n filled with n's low byte + 1,
    /// whose discards reach the blocks.
    fn numbered(blocks: u64) -> Counting {
        let mut device = Counting::new(blocks);
        device.discards = true;
        for n in 0..blocks {
            device.inner.blocks[n as usize] = filled((n as u8).wrapping_add(1));
        }
        device
    }

    fn read_run<D: BlockDevice>(cache: &mut Cache<D>, first: u64, count: usize) -> Vec<u8> {
        let mut run = alloc::vec![0u8; count * BLOCK_SIZE];
        cache.read_blocks(first, &mut run).unwrap();
        run
    }

    fn block_of(run: &[u8], n: usize) -> &[u8] {
        &run[n * BLOCK_SIZE..(n + 1) * BLOCK_SIZE]
    }

    /// spawn-7's case: a program read a second time comes from memory.
    #[test]
    fn a_run_read_again_comes_from_memory() {
        let mut cache = Cache::new(numbered(64), 32);
        let first = read_run(&mut cache, 10, 12);
        assert_eq!((cache.d().runs, cache.data_held()), (1, 12));
        let again = read_run(&mut cache, 10, 12);
        assert_eq!(first, again);
        assert_eq!(cache.d().runs, 1, "the second read reached the device");
        assert_eq!(cache.stats(), (12, 12));
        assert_eq!(cache.s().protected.len(), 12, "read twice: protected");
        consistent(&cache);
    }

    /// TheJat-WSL's first rule (mailbox 244): metadata is never let go for
    /// data - a run is not kept in a cache full of metadata - and
    /// metadata that needs room lets data go first.
    #[test]
    fn metadata_is_never_let_go_for_data_and_data_goes_first_for_metadata() {
        let mut cache = Cache::new(numbered(64), 4);
        let mut block = empty_block();
        for n in 0..4 {
            cache.read_block(n, &mut block).unwrap();
        }
        read_run(&mut cache, 20, 2);
        assert_eq!(cache.data_held(), 0, "a run kept by letting metadata go");
        assert_eq!(cache.s().blocks.keys().copied().collect::<Vec<_>>(), [0, 1, 2, 3]);
        consistent(&cache);

        let mut cache = Cache::new(numbered(64), 4);
        cache.read_block(0, &mut block).unwrap();
        cache.read_block(1, &mut block).unwrap();
        read_run(&mut cache, 20, 2); // 20, 21: the share (2) full, the cache too
        assert_eq!(cache.data_held(), 2);
        cache.read_block(2, &mut block).unwrap();
        assert_eq!(cache.data_held(), 1, "metadata took a data block's place");
        assert!(cache.s().blocks.contains_key(&0) && cache.s().blocks.contains_key(&1), "not a metadata block's");
        consistent(&cache);
        // Full, the share not: a new run takes a data block's place, not
        // a metadata block's, and is kept.
        read_run(&mut cache, 30, 1);
        assert!(cache.s().blocks.contains_key(&30), "the run not kept in the share's own room");
        assert_eq!(cache.s().blocks.keys().copied().collect::<Vec<_>>(), [0, 1, 2, 30]);
        consistent(&cache);
    }

    /// A run that fails is not kept: what is in the buffer is not what the
    /// device has.
    #[test]
    fn a_run_that_fails_is_not_kept() {
        let mut cache = Cache::new(MemDevice::new(32), 16);
        let mut run = alloc::vec![0x99u8; 4 * BLOCK_SIZE];
        assert!(cache.read_blocks(30, &mut run).is_err(), "past the device's end");
        assert_eq!(cache.data_held(), 0);
        assert!(cache.s().blocks.is_empty());
    }

    /// The share is bounded, with or without metadata beside it.
    #[test]
    fn the_data_share_never_grows_past_its_bound() {
        let mut cache = Cache::new(numbered(256), 16);
        for first in (0..240).step_by(8) {
            read_run(&mut cache, first, 8);
            consistent(&cache);
        }
        assert_eq!(cache.data_held(), 8);
        assert_eq!(cache.s().blocks.len(), 8, "only data was read: the rest of the cache free for metadata");
    }

    /// TheJat-WSL's fourth point: one file bigger than the share, read
    /// once, does not push out a program read twice.
    #[test]
    fn a_big_read_once_does_not_push_out_a_program_read_twice() {
        let mut cache = Cache::new(numbered(1024), 64); // a share of 32, 24 protected at most
        let program = read_run(&mut cache, 100, 10);
        read_run(&mut cache, 100, 10);
        for first in (300..900).step_by(16) {
            read_run(&mut cache, first, 16);
        }
        consistent(&cache);
        let runs = cache.d().runs;
        assert_eq!(read_run(&mut cache, 100, 10), program);
        assert_eq!(cache.d().runs, runs, "the program was pushed out by a file read once");
    }

    /// The protected part's bound: with it full of old programs, a new one
    /// read twice still becomes protected, and the oldest is moved back
    /// to probation, not lost at once.
    #[test]
    fn a_new_program_read_twice_is_kept_beside_old_ones() {
        let mut cache = Cache::new(numbered(1024), 64); // share 32, protected 24
        for first in [100, 200, 300] {
            read_run(&mut cache, first, 8);
            read_run(&mut cache, first, 8);
        }
        assert_eq!(cache.s().protected.len(), 24);
        read_run(&mut cache, 500, 4);
        read_run(&mut cache, 500, 4);
        assert!((500..504).all(|n| cache.s().blocks[&n].kind == Kind::Protected), "the new program not protected");
        assert_eq!(cache.s().protected.len(), 24);
        assert!((100..104).all(|n| cache.s().blocks.get(&n).map(|entry| entry.kind) == Some(Kind::Probation)), "the oldest program's first blocks not back on probation");
        consistent(&cache);
    }

    // Every path that writes or frees a block, with a block of the data
    // share there first (TheJat-WSL's second point, mailbox 244): what is
    // read back is the new bytes, from the cache and after a flush from
    // the device.

    /// The cache with blocks 8..16 of `numbered(32)` in its data share.
    fn with_data_kept() -> Cache<Counting> {
        let mut cache = Cache::new(numbered(32), 16);
        read_run(&mut cache, 8, 8);
        assert_eq!(cache.data_held(), 8);
        cache
    }

    fn reads_back<D: BlockDevice>(cache: &mut Cache<D>, number: u64, expected: &Block, path: &str) {
        let mut block = empty_block();
        cache.read_block(number, &mut block).unwrap();
        assert_eq!(&block, expected, "{path}: block {number} read alone");
        let run = read_run(cache, number, 1);
        assert_eq!(block_of(&run, 0), &expected[..], "{path}: block {number} read in a run");
        consistent(cache);
    }

    #[test]
    fn a_kept_data_block_written_by_write_block_reads_back_new() {
        let mut cache = with_data_kept();
        cache.write_block(9, &filled(0xA1)).unwrap();
        reads_back(&mut cache, 9, &filled(0xA1), "write_block, held");
        assert_eq!(cache.s().blocks[&9].kind, Kind::Meta, "a written block leaves the share");
        cache.flush().unwrap();
        assert_eq!(cache.d().inner.blocks[9], filled(0xA1));
        reads_back(&mut cache, 9, &filled(0xA1), "write_block, flushed");
    }

    #[test]
    fn kept_data_blocks_written_by_write_blocks_and_write_runs_read_back_new() {
        let mut cache = with_data_kept();
        let mut bytes = alloc::vec![0xB2u8; 3 * BLOCK_SIZE];
        cache.write_blocks(10, &bytes).unwrap();
        bytes.fill(0xC3);
        cache.write_runs(&[(14, &bytes[..BLOCK_SIZE]), (15, &bytes[..BLOCK_SIZE])]).unwrap();
        for n in 10..13 {
            reads_back(&mut cache, n, &filled(0xB2), "write_blocks");
        }
        for n in 14..16 {
            reads_back(&mut cache, n, &filled(0xC3), "write_runs");
        }
        cache.flush().unwrap();
        for n in 10..13 {
            assert_eq!(cache.d().inner.blocks[n as usize], filled(0xB2));
        }
        reads_back(&mut cache, 15, &filled(0xC3), "write_runs, flushed");
    }

    #[test]
    fn a_kept_data_block_discarded_reads_back_as_the_device_has_it() {
        let mut cache = with_data_kept();
        cache.discard(11, 2).unwrap();
        for n in 11..13 {
            reads_back(&mut cache, n, &filled(crate::device::DISCARDED), "discard");
        }
        reads_back(&mut cache, 13, &filled(14), "a neighbour not discarded");
    }

    #[test]
    fn a_kept_data_block_read_by_a_scrub_is_the_mediums() {
        let mut cache = with_data_kept();
        cache.device_mut().inner.blocks[12] = filled(0xEE); // gone bad underneath
        let mut block = empty_block();
        cache.read_medium(12, &mut block).unwrap();
        assert_eq!(block, filled(0xEE));
        reads_back(&mut cache, 12, &filled(0xEE), "read_medium");
    }

    #[test]
    fn kept_data_past_a_shrunk_end_is_forgotten() {
        let mut cache = with_data_kept();
        cache.shrink_own(12).unwrap();
        assert!(cache.s().blocks.range(12..).next().is_none(), "blocks past the end still kept");
        assert_eq!(cache.data_held(), 4);
        // Grown again later: the new blocks are the device's.
        cache.device_mut().inner.blocks[13] = filled(0x5A);
        reads_back(&mut cache, 13, &filled(0x5A), "shrink_own, then grown");
        consistent(&cache);
    }

    #[test]
    fn a_kept_data_block_whose_write_fails_reads_back_as_the_device_has_it() {
        let mut cache = Cache::new(MemDevice::new(32), 16);
        cache.device_mut().blocks[9] = filled(7);
        read_run(&mut cache, 8, 4);
        cache.device_mut().writes_left = Some(0);
        cache.write_block(9, &filled(8)).unwrap();
        assert!(cache.flush().is_err());
        cache.device_mut().writes_left = None;
        reads_back(&mut cache, 9, &filled(7), "a failed write");
    }

    /// A commit's held writes, a flush, frees and reuse, discard (trim),
    /// a snapshot rolled back, and a volume shrunk (`move_below`) and
    /// grown again - all through a small cache whose data share holds
    /// the files' blocks: every file reads back as last written, and
    /// remounted without the cache, the disk says the same.
    #[test]
    fn a_volume_reads_back_what_was_last_written_through_every_path() {
        let mut device = MemDevice::new(512);
        format(&mut device, 512).unwrap();
        let mut volume = Volume::mount(Cache::new(device, 48)).unwrap();
        let mut truth: alloc::collections::BTreeMap<alloc::string::String, Vec<u8>> = alloc::collections::BTreeMap::new();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        let check = |volume: &mut Volume<Cache<MemDevice>>, truth: &alloc::collections::BTreeMap<alloc::string::String, Vec<u8>>, step: &str| {
            for (name, data) in truth {
                let file = volume.lookup(name).unwrap_or_else(|_| panic!("{step}: {name} gone"));
                assert_eq!(&volume.read_all(&file).unwrap(), data, "{step}: {name} read back");
            }
            consistent(volume.device());
        };
        for step in 0..300 {
            let name = alloc::format!("f{}", next(6));
            match next(8) {
                0..=2 => {
                    let size = 1 + next(6 * BLOCK_SIZE as u64) as usize;
                    let byte = next(250) as u8 + 1;
                    let data: Vec<u8> = (0..size).map(|n| byte.wrapping_add((n / 997) as u8)).collect();
                    volume.put(&name, &data).unwrap();
                    truth.insert(name, data);
                }
                3 => {
                    if let Some(data) = truth.get_mut(&name) {
                        let at = next(data.len() as u64) as usize;
                        let piece = alloc::vec![next(250) as u8 + 1; 1 + next(2 * BLOCK_SIZE as u64) as usize];
                        volume.write_at(&name, at as u64, &piece).unwrap();
                        if data.len() < at + piece.len() {
                            data.resize(at + piece.len(), 0);
                        }
                        data[at..at + piece.len()].copy_from_slice(&piece);
                    }
                }
                4 => {
                    if truth.remove(&name).is_some() {
                        volume.delete(&name).unwrap();
                    }
                }
                5 => {
                    volume.trim().unwrap();
                }
                _ => {}
            }
            check(&mut volume, &truth, &alloc::format!("step {step}"));
        }
        // A snapshot, changes, then rolled back to it.
        volume.snapshot("s").unwrap();
        let before = truth.clone();
        for (name, data) in truth.iter_mut() {
            data.iter_mut().for_each(|b| *b = b.wrapping_add(1));
            volume.put(name, data).unwrap();
        }
        check(&mut volume, &truth, "changed after the snapshot");
        volume.roll_back("s").unwrap();
        check(&mut volume, &before, "rolled back");
        let truth = before;
        // Shrunk (the files moved below the new end) and grown again.
        volume.resize(384).unwrap();
        check(&mut volume, &truth, "shrunk");
        volume.resize(512).unwrap();
        volume.put("after", &alloc::vec![0x77; 3 * BLOCK_SIZE]).unwrap();
        check(&mut volume, &truth, "grown");
        let device = volume.into_device();
        let mut volume = Volume::mount(device.into_device()).unwrap();
        for (name, data) in &truth {
            let file = volume.lookup(name).unwrap();
            assert_eq!(&volume.read_all(&file).unwrap(), data, "remounted: {name}");
        }
    }

    /// Random reads alone and in runs, writes, flushes, discards, scrubs
    /// and shrinks against the truth: every read gives the last bytes
    /// written, and the orders stay consistent.
    #[test]
    fn with_a_data_share_every_read_gives_the_last_bytes_written() {
        let mut cache = Cache::new(numbered(48), 12);
        let mut truth: Vec<u8> = (0..48).map(|n| n as u8 + 1).collect();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        let mut block = empty_block();
        let mut end = 48u64;
        for step in 0..20000 {
            let number = next(end);
            match next(16) {
                0..=4 => {
                    cache.read_block(number, &mut block).unwrap();
                    assert_eq!(block, filled(truth[number as usize]), "step {step}: block {number}");
                }
                5..=9 => {
                    let count = 1 + next(8);
                    let first = number.min(end - count.min(end));
                    let count = count.min(end - first);
                    let run = read_run(&mut cache, first, count as usize);
                    for k in 0..count as usize {
                        assert_eq!(block_of(&run, k), &filled(truth[first as usize + k])[..], "step {step}: block {} in a run", first as usize + k);
                    }
                }
                10..=11 => {
                    let byte = next(250) as u8 + 1;
                    cache.write_block(number, &filled(byte)).unwrap();
                    truth[number as usize] = byte;
                }
                12 => cache.flush().unwrap(),
                13 => {
                    cache.flush().unwrap();
                    cache.discard(number, 1).unwrap();
                    truth[number as usize] = crate::device::DISCARDED;
                }
                14 => {
                    cache.device_mut().inner.blocks[number as usize] = filled(0xEF);
                    cache.flush().unwrap();
                    cache.read_medium(number, &mut block).unwrap();
                    // What a held write would have put there, or the medium.
                    truth[number as usize] = block[0];
                }
                _ => {
                    // Shrunk to 32..48 blocks, what lies past it changed
                    // underneath (as a grow would find it), then grown.
                    cache.flush().unwrap();
                    let total = 32 + next(17);
                    cache.shrink_own(total).unwrap();
                    for n in total..48 {
                        cache.device_mut().inner.blocks[n as usize] = filled(0x40 + (n as u8 & 0x3f));
                        truth[n as usize] = 0x40 + (n as u8 & 0x3f);
                    }
                    end = 48;
                }
            }
            consistent(&cache);
        }
    }

    /// TheJat-WSL's third point (mailbox 244): where a key is let go - a
    /// user's last session ended (K184's `forget_cached`) - the data
    /// share goes with the rest of what is kept clean: no plaintext of
    /// that user's files is answered from memory afterwards.
    #[test]
    fn a_key_let_go_takes_the_data_share_with_it() {
        let mut cache = with_data_kept();
        let mut block = empty_block();
        cache.read_block(2, &mut block).unwrap();
        cache.write_block(3, &filled(0x33)).unwrap();
        read_run(&mut cache, 8, 2); // two protected
        cache.forget_cached();
        assert_eq!(cache.data_held(), 0, "data kept after the key was let go");
        assert_eq!(cache.s().blocks.keys().copied().collect::<Vec<_>>(), [3], "only the write held stays");
        consistent(&cache);
        // Read again, from the device.
        let runs = cache.d().runs;
        read_run(&mut cache, 8, 2);
        assert_eq!(cache.d().runs, runs + 1);
    }

    /// J115's check and the data share: a block read in a run, then read
    /// with its check, is summed once and kept checked, protected; written,
    /// it leaves the share and its check goes with the old bytes.
    #[test]
    fn a_kept_data_blocks_check_is_kept_until_its_bytes_change() {
        let mut cache = with_data_kept();
        let mut block = empty_block();
        let old = filled(13); // block 12 of numbered()
        assert!(cache.read_checked_block(12, &mut block, block_check(&old)).unwrap());
        assert_eq!(cache.s().blocks[&12].kind, Kind::Protected, "read again: protected");
        assert!(cache.read_checked_block(12, &mut block, block_check(&old)).unwrap());
        assert_eq!(cache.sums_saved(), 1);
        cache.write_block(12, &filled(0x44)).unwrap();
        assert_eq!(cache.s().blocks[&12].kind, Kind::Meta);
        assert!(!cache.read_checked_block(12, &mut block, block_check(&old)).unwrap(), "the old check kept for new bytes");
        consistent(&cache);
    }

    #[test]
    fn the_arena_is_wiped_before_it_is_given_back() {
        let mut cache = Cache::new(numbered(32), 8);
        read_run(&mut cache, 0, 4);
        let mut block = empty_block();
        cache.read_block(20, &mut block).unwrap();
        let taken = cache.s().arena.fresh;
        assert_eq!(taken, 5);
        cache.shards[0].get_mut().arena.wipe();
        for slot in 0..taken as u32 {
            assert!(cache.s().arena.get(slot).iter().all(|&b| b == 0), "slot {slot} not wiped");
        }
    }

    std::thread_local! {
        /// The runs `zeroing_discard` was told of, as (address, length).
        static DISCARDED: core::cell::RefCell<Vec<(usize, usize)>> = const { core::cell::RefCell::new(Vec::new()) };
    }

    /// A discard hook as the file service's: the pages given back read
    /// as zeros afterwards (MEMORY_DISCARD) - so a slot the cache still
    /// thought it held would read back wrong - and each run noted.
    fn zeroing_discard(start: *mut u8, length: usize) {
        // SAFETY: the cache hands over only runs of whole slots it let
        // go, inside its arena.
        unsafe { core::ptr::write_bytes(start, 0, length) };
        DISCARDED.with(|runs| runs.borrow_mut().push((start as usize, length)));
    }

    fn discarded() -> Vec<(usize, usize)> {
        DISCARDED.with(|runs| core::mem::take(&mut *runs.borrow_mut()))
    }

    /// Every block the cache keeps is the device's, or what was written
    /// to it here and is held.
    fn kept_blocks_are_right(cache: &mut Cache<Counting>, held: &[(u64, Block)]) {
        let numbers: Vec<u64> = cache.s().blocks.keys().copied().collect();
        for number in numbers {
            let mut block = empty_block();
            cache.read_block(number, &mut block).unwrap();
            let expected = held.iter().find(|(n, _)| *n == number).map(|(_, b)| *b).unwrap_or(cache.d().inner.blocks[number as usize]);
            assert!(block == expected, "block {number} read back wrong");
        }
    }

    /// j115-9: a lower limit lets go of the data share's blocks read once,
    /// then those read again, then the metadata, the oldest first - and
    /// never a block held to be written, which stays past the limit and
    /// reaches the device at the flush.
    #[test]
    fn a_lowered_limit_lets_go_of_data_before_metadata_and_never_a_held_write() {
        discarded();
        let mut cache = Cache::new(numbered(64), 16).with_discard(zeroing_discard);
        let mut block = empty_block();
        for number in 0..4 {
            cache.read_block(number, &mut block).unwrap();
        }
        let written = filled(0xee);
        cache.write_block(5, &written).unwrap();
        read_run(&mut cache, 10, 4);
        read_run(&mut cache, 10, 2); // 10 and 11 read again: protected
        consistent(&cache);
        assert_eq!((cache.len(), cache.data_held(), cache.s().protected.len()), (9, 4, 2));

        // Limit 6: the share at 6 is 3 (8 of 16), so 12 (probation)
        // goes; then 13 (probation) and 10 (the oldest protected) to
        // reach 6. The metadata and the held write stay.
        assert_eq!(cache.set_limit(Some(6)), 3);
        consistent(&cache);
        let kept: Vec<u64> = cache.s().blocks.keys().copied().collect();
        assert_eq!(kept, [0, 1, 2, 3, 5, 11]);
        assert!(cache.s().blocks[&5].dirty);
        kept_blocks_are_right(&mut cache, &[(5, written)]);

        // Limit 2: the data first (11), then the oldest metadata - but
        // not the held write. Limit 0 is 1: only the held write left.
        assert_eq!(cache.set_limit(Some(2)), 4);
        consistent(&cache);
        assert_eq!(cache.s().blocks.keys().copied().collect::<Vec<_>>(), [3, 5]);
        assert_eq!(cache.set_limit(Some(0)), 1);
        assert_eq!(cache.limit(), 1);
        assert_eq!(cache.s().blocks.keys().copied().collect::<Vec<_>>(), [5]);
        consistent(&cache);
        // Nothing else to let go: held writes stay past the limit. (A
        // write that finds the cache full of held ones writes them all
        // first, as before: so the second is written with no limit.)
        cache.set_limit(None);
        cache.write_block(6, &written).unwrap();
        assert_eq!(cache.set_limit(Some(1)), 0);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.held(), 2);
        consistent(&cache);

        cache.flush().unwrap();
        assert!(cache.d().inner.blocks[5] == written && cache.d().inner.blocks[6] == written);
        // Every slot let go was told, and nothing kept reads as zeros.
        let told: usize = discarded().iter().map(|&(_, length)| length / BLOCK_SIZE).sum();
        assert_eq!(told, 3 + 4 + 1);
        kept_blocks_are_right(&mut cache, &[]);
        // Read again after all that: each block is the device's.
        for number in 0..20 {
            cache.read_block(number, &mut block).unwrap();
            assert!(block == cache.d().inner.blocks[number as usize], "block {number} after the limits");
        }
        consistent(&cache);
    }

    /// The hook hears of exactly the slots let go, in runs of
    /// neighbouring ones: a call a run, not a call a block.
    #[test]
    fn the_hook_is_told_of_the_slots_let_go_in_runs() {
        discarded();
        let mut cache = Cache::new(numbered(64), 16).with_discard(zeroing_discard);
        let mut block = empty_block();
        for number in 0..8 {
            cache.read_block(number, &mut block).unwrap(); // slots 0..8, in order
        }
        cache.read_block(1, &mut block).unwrap();
        cache.read_block(3, &mut block).unwrap();
        // Oldest first: 0, 2, 4, 5, 6 go (7, 1 and 3 used last).
        assert_eq!(cache.set_limit(Some(3)), 5);
        let base = cache.s().arena.at(0) as usize;
        let runs: Vec<(usize, usize)> = discarded().into_iter().map(|(start, length)| ((start - base) / BLOCK_SIZE, length / BLOCK_SIZE)).collect();
        assert_eq!(runs, [(0, 1), (2, 1), (4, 3)]);
        assert_eq!(cache.s().blocks.keys().copied().collect::<Vec<_>>(), [1, 3, 7]);
        kept_blocks_are_right(&mut cache, &[]);
        // Lifted: nothing more let go, and nothing told.
        assert_eq!(cache.set_limit(None), 0);
        assert!(discarded().is_empty());
        consistent(&cache);
    }

    /// A limit stops the cache growing - metadata and data both, the
    /// share in proportion - and lifted, it grows again to its capacity.
    #[test]
    fn a_limit_stops_growth_until_it_is_lifted() {
        let mut cache = Cache::new(numbered(64), 16);
        assert_eq!(cache.set_limit(Some(4)), 0);
        let mut block = empty_block();
        for number in 0..10 {
            cache.read_block(number, &mut block).unwrap();
            consistent(&cache);
        }
        assert_eq!(cache.len(), 4);
        read_run(&mut cache, 20, 8);
        // The share at 4 is 2 (8 of 16): metadata is never let go for data.
        assert!(cache.data_held() <= 2);
        assert!(cache.len() <= 4);
        consistent(&cache);
        assert_eq!(cache.set_limit(None), 0);
        assert_eq!(cache.limit(), 16);
        for number in 30..50 {
            cache.read_block(number, &mut block).unwrap();
        }
        assert_eq!(cache.len(), 16);
        consistent(&cache);
    }

    /// The share keeps its proportion of a lower limit even when the
    /// cache is already within the limit: data past the new share goes,
    /// the metadata stays.
    #[test]
    fn a_lowered_limit_keeps_the_data_share_in_proportion() {
        let mut cache = Cache::new(numbered(64), 16);
        let mut block = empty_block();
        for number in 0..2 {
            cache.read_block(number, &mut block).unwrap();
        }
        read_run(&mut cache, 20, 8);
        assert_eq!((cache.len(), cache.data_held()), (10, 8));
        // 12 of 16: within it at 10, but the share is 6 now.
        assert_eq!(cache.set_limit(Some(12)), 2);
        assert_eq!((cache.len(), cache.data_held()), (8, 6));
        assert!(cache.s().blocks.contains_key(&0) && cache.s().blocks.contains_key(&1));
        // The oldest of the run went: 20 and 21.
        assert!(!cache.s().blocks.contains_key(&20) && !cache.s().blocks.contains_key(&21));
        consistent(&cache);
    }

    // ---- j78-cache-1: reads through &self --------------------------------

    /// MaK-WSL's rule for J78: a check summed outside the lock is kept only
    /// on the bytes it summed. Between the sum and its record the hook
    /// puts other bytes in the entry - a scrub's look at the medium and a
    /// read again (the entry let go and kept anew), or a mend over it (the
    /// same entry, new bytes). Without the generation the old sum's match
    /// would be kept on the new bytes, and the next read would take them
    /// as checked.
    #[test]
    fn a_check_summed_outside_the_lock_is_not_kept_for_bytes_put_there_since() {
        use std::sync::atomic::{AtomicBool, Ordering};
        for (case, shards) in [("kept again", 1), ("mended", 1), ("kept again", 4), ("mended", 4)] {
            let mut cache = Cache::with_shards(numbered(16), 16, 8, shards);
            let mut block = empty_block();
            cache.read_block(5, &mut block).unwrap();
            let good = block;
            // The medium goes bad under the kept copy (as a scrub finds).
            cache.device_mut().inner.blocks[5] = filled(0xEE);
            let once = AtomicBool::new(true);
            cache.between = Some(Box::new(move |cache: &Cache<Counting>, number| {
                if number != 5 || !once.swap(false, Ordering::SeqCst) {
                    return;
                }
                let mut other = empty_block();
                if case == "kept again" {
                    cache.read_medium_shared(5, &mut other).unwrap();
                    cache.read_block_shared(5, &mut other).unwrap();
                    assert_eq!(other, filled(0xEE));
                } else {
                    cache.mend_shared(5, &filled(0x77)).unwrap();
                }
            }));
            assert!(cache.read_checked_block(5, &mut block, block_check(&good)).unwrap(), "{case}: the copy summed matched");
            assert_eq!(block, good);
            cache.between = None;
            // What the entry holds now is not what was summed: summed again,
            // and found not to match.
            assert!(!cache.read_checked_block(5, &mut block, block_check(&good)).unwrap(), "{case}, {shards} shards: a check kept for bytes never summed");
            assert_eq!(cache.sums_saved(), 0, "{case}");
            if shards == 1 {
                consistent(&cache);
            }
        }
    }

    /// The same rule for a run's blocks (`read_checked_blocks`).
    #[test]
    fn a_run_summed_outside_the_lock_keeps_no_check_for_bytes_put_there_since() {
        let mut cache = Cache::with_shards(numbered(32), 32, 16, 4);
        let run = read_run(&mut cache, 8, 4);
        let checks: Vec<u32> = (0..4).map(|n| block_check(block_of(&run, n))).collect();
        cache.between = Some(Box::new(|cache: &Cache<Counting>, number| {
            if number == 10 {
                cache.mend_shared(10, &filled(0x31)).unwrap();
            }
        }));
        let mut again = alloc::vec![0u8; 4 * BLOCK_SIZE];
        assert_eq!(cache.read_checked_blocks(8, &mut again, &checks).unwrap(), None);
        assert_eq!(again, run);
        cache.between = None;
        assert_eq!(cache.read_checked_blocks(8, &mut again, &checks).unwrap(), Some(2), "block 10 holds other bytes, and was checked as if not");
        // The others were kept with their checks: nothing summed for them.
        assert_eq!(cache.sums_saved(), 3);
    }

    /// A miss lets go of its shard while the device reads, and a block
    /// kept meanwhile - here a mend, held to be written - is the one given:
    /// the cache's copy, never the device's older one over it.
    #[test]
    fn a_miss_that_finds_the_block_kept_meanwhile_gives_the_kept_copy() {
        let mut cache = Cache::with_shards(numbered(8), 8, 4, 2);
        cache.missed = Some(Box::new(|cache: &Cache<Counting>, number| {
            if number == 3 {
                cache.mend_shared(3, &filled(0x99)).unwrap();
            }
        }));
        let mut block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(0x99), "the device's older bytes given over the kept copy");
        cache.missed = None;
        assert!(cache.read_checked_block(3, &mut block, block_check(&filled(0x99))).unwrap());
        assert_eq!((cache.held(), cache.len()), (1, 1));
        cache.flush().unwrap();
        assert_eq!(cache.d().inner.blocks[3], filled(0x99));
    }

    /// What a reader's mend can do while a miss reads the device
    /// (j78-cache-2): block 3 mended (held), the shard filled with mends
    /// until it writes them back and lets 3 go, and a scrub's look at 5
    /// letting that go too (room again, so a run's block would be kept).
    /// Once only: the miss read again must not do it again.
    fn mend_and_let_go() -> Between<Counting> {
        let done = core::sync::atomic::AtomicBool::new(false);
        Box::new(move |cache: &Cache<Counting>, number| {
            if number == 3 && !done.swap(true, Relaxed) {
                cache.mend_shared(3, &filled(0x99)).unwrap();
                cache.mend_shared(5, &filled(0x55)).unwrap();
                cache.mend_shared(6, &filled(0x66)).unwrap();
                assert!(!cache.s().blocks.contains_key(&3), "3 was not let go");
                assert_eq!(cache.d().inner.blocks[3], filled(0x99), "3 was not written back");
                let mut block = empty_block();
                cache.read_medium_shared(5, &mut block).unwrap();
            }
        })
    }

    /// j78-cache-2: a miss that comes back to its shard with the block
    /// not there keeps what it read only if no block was put there to be
    /// written meanwhile (`Shard::writes`). Else a mend, written back and
    /// let go while the device read, left the device's older bytes kept
    /// as the block - given to every read after, over the mended ones on
    /// the disk.
    #[test]
    fn a_miss_keeps_no_older_bytes_after_a_mend_written_back_and_let_go() {
        let mut cache = Cache::with_shards(numbered(8), 2, 0, 1);
        cache.missed = Some(mend_and_let_go());
        let mut block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(0x99), "the read gave the bytes from before the mend");
        cache.missed = None;
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(0x99), "the cache kept the bytes from before the mend");
        assert_eq!(cache.d().inner.blocks[3], filled(0x99));
        consistent(&cache);
    }

    /// The same for a run (`fetch_run`): its blocks are kept in the data
    /// share only if their shard saw no write while the device read.
    #[test]
    fn a_run_keeps_no_older_bytes_after_a_mend_written_back_and_let_go() {
        for checked in [false, true] {
            let mut cache = Cache::with_shards(numbered(8), 2, 1, 1);
            cache.missed = Some(mend_and_let_go());
            let mut run = alloc::vec![0u8; 2 * BLOCK_SIZE];
            if checked {
                let checks = [block_check(&filled(0x99)), block_check(&filled(5))];
                assert_eq!(cache.read_checked_blocks(3, &mut run, &checks).unwrap(), None, "the run read as damaged");
            } else {
                cache.read_blocks(3, &mut run).unwrap();
            }
            assert_eq!(block_of(&run, 0), &filled(0x99)[..], "the run gave block 3 from before the mend");
            assert_eq!(block_of(&run, 1), &filled(5)[..]);
            cache.missed = None;
            let mut block = empty_block();
            cache.read_block(3, &mut block).unwrap();
            assert_eq!(block, filled(0x99), "the cache kept block 3 from before the mend (checked: {checked})");
            consistent(&cache);
        }
    }

    /// A run's miss that finds one of its blocks kept meanwhile (a mend)
    /// gives the kept copy, as a single block's miss does (j78-cache-2:
    /// before, the run gave the device's older bytes for it).
    #[test]
    fn a_run_that_finds_a_block_kept_meanwhile_gives_the_kept_copy() {
        let mut cache = Cache::with_shards(numbered(8), 8, 4, 1);
        cache.missed = Some(Box::new(|cache: &Cache<Counting>, number| {
            if number == 3 {
                cache.mend_shared(4, &filled(0x44)).unwrap();
            }
        }));
        let run = read_run(&mut cache, 3, 2);
        assert_eq!(block_of(&run, 0), &filled(4)[..]);
        assert_eq!(block_of(&run, 1), &filled(0x44)[..], "the device's older bytes given over the kept copy");
        cache.missed = None;
        consistent(&cache);
    }

    /// The count `fetch` checks is the shard's, not the block's: mends of
    /// other blocks on every read again would keep a miss reading for
    /// ever. After `FETCH_TRIES` it gives what it read, keeping nothing.
    #[test]
    fn a_miss_beside_endless_mends_ends_and_keeps_nothing() {
        let mut cache = Cache::with_shards(numbered(8), 8, 0, 1);
        cache.missed = Some(Box::new(|cache: &Cache<Counting>, number| {
            if number == 3 {
                cache.mend_shared(4, &filled(0x44)).unwrap();
            }
        }));
        let mut block = empty_block();
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(4));
        assert_eq!(cache.stats().1, FETCH_TRIES as u64);
        assert!(!cache.s().blocks.contains_key(&3), "kept bytes read while the shard was written");
        cache.missed = None;
        cache.read_block(3, &mut block).unwrap();
        assert_eq!(block, filled(4));
        assert!(cache.s().blocks.contains_key(&3));
        consistent(&cache);
    }

    /// A cache in shards (J78) behaves as one: every read against a model
    /// of the device, with writes held and flushed, and a flush still one
    /// run for neighbouring blocks that lie in different shards.
    #[test]
    fn a_cache_in_shards_reads_and_writes_as_one_does() {
        for shards in [1, 2, 4, 16] {
            let mut cache = Cache::with_shards(Counting::new(96), 32, 16, shards);
            assert_eq!(cache.shards(), shards);
            let mut truth = alloc::vec![0u8; 96];
            let mut seed = 7u64 + shards as u64;
            let mut next = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed % n
            };
            let mut block = empty_block();
            for step in 0..4000 {
                let number = next(96);
                match next(10) {
                    0..=3 => {
                        cache.read_block(number, &mut block).unwrap();
                        assert_eq!(block, filled(truth[number as usize]), "{shards} shards, step {step}: block {number}");
                    }
                    4..=5 => {
                        let count = (next(8) + 1).min(96 - number) as usize;
                        let run = read_run(&mut cache, number, count);
                        for n in 0..count {
                            assert_eq!(block_of(&run, n), &filled(truth[number as usize + n])[..], "{shards} shards, step {step}: run block {n}");
                        }
                    }
                    6..=8 => {
                        let byte = next(250) as u8 + 1;
                        cache.write_block(number, &filled(byte)).unwrap();
                        truth[number as usize] = byte;
                    }
                    _ => cache.flush().unwrap(),
                }
                assert!(cache.len() <= 32, "{shards} shards: past the capacity");
            }
            cache.flush().unwrap();
            for (n, &byte) in truth.iter().enumerate() {
                assert_eq!(cache.d().inner.blocks[n], filled(byte), "{shards} shards: block {n} on the device");
            }
            // Eight neighbours written in eight shards: one run.
            let runs = cache.d().written_runs;
            for n in 40..48 {
                cache.write_block(n, &filled(0x10)).unwrap();
            }
            cache.flush().unwrap();
            assert_eq!(cache.d().written_runs - runs, 1, "{shards} shards: neighbours in different shards written as one run");
        }
    }

    /// A limit and the data share split among the shards add up to the
    /// whole cache's.
    #[test]
    fn a_limit_in_shards_is_the_whole_caches() {
        let mut cache = Cache::with_shards(numbered(256), 64, 32, 4);
        let mut block = empty_block();
        for number in 0..128 {
            cache.read_block(number, &mut block).unwrap();
        }
        assert_eq!(cache.len(), 64);
        assert_eq!(cache.set_limit(Some(30)), 34);
        assert_eq!((cache.len(), cache.limit()), (30, 30));
        assert_eq!(cache.set_limit(None), 0);
        for number in 128..256 {
            cache.read_block(number, &mut block).unwrap();
        }
        assert_eq!(cache.len(), 64);
        // A cache of SHARDED_FROM blocks or more is split, a smaller not.
        assert_eq!(Cache::new(MemDevice::new(4), SHARDED_FROM).shards(), SHARDS);
        assert_eq!(Cache::new(MemDevice::new(4), SHARDED_FROM - 1).shards(), 1);
    }

    /// Several readers at once, beside the writes a reader may make
    /// (`mend_shared`, and `read_medium_shared`, which lets a copy go):
    /// every block read whole, as one of its versions, and a read that
    /// says its check matched gives bytes that match it. At the end, every
    /// check kept is the check of the bytes kept with it. The cache is
    /// small, so blocks are let go and kept again all the time, and a
    /// shard full of held blocks writes them from a reader's call.
    #[test]
    fn readers_and_menders_at_once_never_see_a_torn_block_or_a_stale_check() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::Arc;
        const BLOCKS: u64 = 64;
        // Two versions of each block, each all one byte.
        let version = |number: u64, v: u64| filled((number as u8).wrapping_mul(2).wrapping_add(v as u8 + 1));
        let mut device = Counting::new(BLOCKS);
        for n in 0..BLOCKS {
            device.inner.blocks[n as usize] = version(n, 0);
        }
        let cache = Arc::new(Cache::with_shards(device, 24, 8, 4));
        let stop = Arc::new(AtomicBool::new(false));
        let checked = Arc::new(AtomicU64::new(0));
        let mut threads = Vec::new();
        for t in 0..4u64 {
            let (cache, stop, checked) = (cache.clone(), stop.clone(), checked.clone());
            threads.push(std::thread::spawn(move || {
                let mut seed = 0x9E37_79B9 ^ (t + 1);
                let mut block = empty_block();
                let mut run = alloc::vec![0u8; 4 * BLOCK_SIZE];
                while !stop.load(Ordering::Relaxed) {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    let number = seed % (BLOCKS - 4);
                    let v = (seed >> 20) % 2;
                    let check = block_check(&version(number, v));
                    match (seed >> 30) % 3 {
                        0 => {
                            let ok = cache.read_checked_block_shared(number, &mut block, check).unwrap();
                            assert!(block == version(number, 0) || block == version(number, 1), "block {number} torn or foreign");
                            assert_eq!(ok, block_check(&block) == check, "block {number}: the answer is not its bytes'");
                            checked.fetch_add(1, Ordering::Relaxed);
                        }
                        1 => {
                            let checks: Vec<u32> = (0..4).map(|n| block_check(&version(number + n, v))).collect();
                            let bad = cache.read_checked_blocks_shared(number, &mut run, &checks).unwrap();
                            let truth = (0..4).position(|n| block_check(block_of(&run, n)) != checks[n]);
                            assert_eq!(bad, truth, "run at {number}: the first mismatch is not its bytes'");
                        }
                        _ => {
                            cache.read_block_shared(number, &mut block).unwrap();
                            assert!(block == version(number, 0) || block == version(number, 1), "block {number} torn or foreign");
                        }
                    }
                }
            }));
        }
        {
            let (cache, stop) = (cache.clone(), stop.clone());
            threads.push(std::thread::spawn(move || {
                let mut seed = 12345u64;
                let mut block = empty_block();
                let started = std::time::Instant::now();
                while started.elapsed() < std::time::Duration::from_millis(if crate::covering() { 300 } else { 2000 }) {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    let number = seed % BLOCKS;
                    if seed.is_multiple_of(3) {
                        cache.read_medium_shared(number, &mut block).unwrap();
                    } else {
                        cache.mend_shared(number, &version(number, (seed >> 16) % 2)).unwrap();
                    }
                }
                stop.store(true, Ordering::Relaxed);
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
        assert!(checked.load(Ordering::Relaxed) > 100, "the readers hardly ran");
        let mut cache = Arc::try_unwrap(cache).ok().expect("the threads are done");
        for shard in cache.shards.iter_mut() {
            let shard = shard.get_mut();
            for (number, entry) in &shard.blocks {
                if let Some(check) = entry.checked {
                    assert_eq!(block_check(shard.arena.get(entry.slot)), check, "block {number} kept a check its bytes do not have");
                }
            }
        }
        cache.flush().unwrap();
    }

    /// Readers on several threads, and a writer between their turns
    /// (`&mut` through a write lock, as the file service's writer is to
    /// be): every read is the last write's, the checks hold.
    #[test]
    fn readers_through_a_read_lock_and_a_writer_through_the_write_lock() {
        use std::sync::{Arc, RwLock};
        let cache = Arc::new(RwLock::new(Cache::with_shards(Counting::new(32), 16, 8, 4)));
        let mut threads = Vec::new();
        for t in 0..3u64 {
            let cache = cache.clone();
            threads.push(std::thread::spawn(move || {
                let mut block = empty_block();
                let mut last = 0u8;
                loop {
                    let cache = cache.read().unwrap();
                    // Block 0 says which write was last; every block was
                    // written with it, flushed or held.
                    cache.read_block_shared(0, &mut block).unwrap();
                    let round = block[0];
                    assert!(round >= last, "a read went back in time");
                    last = round;
                    for n in 1..32 {
                        let mut other = empty_block();
                        let check = block_check(&filled(round));
                        let ok = cache.read_checked_block_shared((n + t) % 31 + 1, &mut other, check).unwrap();
                        assert!(ok && other == filled(round), "block {} not of round {round}", (n + t) % 31 + 1);
                    }
                    if round == 250 {
                        break;
                    }
                }
            }));
        }
        for byte in 1..=250u8 {
            let mut cache = cache.write().unwrap();
            for n in (0..32).rev() {
                cache.write_checked_block(n, &filled(byte), block_check(&filled(byte))).unwrap();
            }
            if byte % 7 == 0 {
                cache.flush().unwrap();
            }
        }
        for thread in threads {
            thread.join().unwrap();
        }
    }

    /// j115-commit-2: the cache's flush is one `write_runs_durable` of
    /// what it holds - and, with nothing held, the device's flush all the
    /// same: what was written to make room before is on the medium only
    /// then.
    #[test]
    fn a_flush_with_nothing_held_still_flushes_what_was_written_before() {
        let mut cache = Cache::new(crate::device::CachingDisk::new(vec![empty_block(); 64], None), 4);
        let mut block = empty_block();
        for n in 0..12u64 {
            block.fill(n as u8);
            cache.write_block(n, &block).unwrap();
        }
        // Written to make room, held in the disk's own cache.
        assert!(!cache.d().cached.is_empty());
        cache.flush().unwrap();
        assert!(cache.d().cached.is_empty(), "the disk's cache not flushed");
        assert_eq!(cache.held(), 0);
        // Nothing held now, nothing new: the flush still reaches the disk.
        let flushes = cache.d().flushes;
        cache.flush().unwrap();
        assert_eq!(cache.d().flushes, flushes + 1);
        // A block written past the cache (made room for), then nothing held.
        for n in 20..30u64 {
            block.fill(n as u8);
            cache.write_block(n, &block).unwrap();
        }
        let evicted_then_held: Vec<u64> = cache.s().held.iter().copied().collect();
        assert!(!evicted_then_held.is_empty());
        cache.flush().unwrap();
        assert!(cache.d().cached.is_empty(), "the disk's cache not flushed");
        for n in (0..12u64).chain(20..30) {
            assert!(cache.d().blocks[n as usize].iter().all(|&b| b == n as u8), "block {n} not on the medium");
        }
    }

    // ---- fs-cache-2: reads kept by nobody, and the cache given back -------

    /// stickinstall64's case: a run read once (the free map at mount) is
    /// given whole, and none of it is kept - no slot taken, so no page of
    /// the arena touched; read again, it comes from the device again.
    #[test]
    fn a_run_read_once_is_given_but_not_kept() {
        let mut cache = Cache::new(numbered(64), 32);
        let mut run = alloc::vec![0u8; 12 * BLOCK_SIZE];
        cache.read_blocks_once(10, &mut run).unwrap();
        for n in 0..12 {
            assert!(block_of(&run, n) == cache.d().inner.blocks[10 + n], "block {} read once wrong", 10 + n);
        }
        assert_eq!((cache.len(), cache.data_held(), cache.s().arena.fresh), (0, 0, 0));
        assert_eq!(cache.d().runs, 1, "one request for the run");
        cache.read_blocks_once(10, &mut run).unwrap();
        assert_eq!(cache.d().runs, 2, "a run read once came from memory the second time");
        assert_eq!(cache.stats(), (0, 24));
        consistent(&cache);
    }

    /// A run read once gives what the cache holds from memory - a block
    /// held to be written as written, not the device's older bytes - and
    /// reads only the rest, letting go of nothing to make room: a full
    /// cache stays as it was.
    #[test]
    fn a_run_read_once_gives_what_is_kept_and_lets_nothing_go() {
        let mut cache = Cache::new(numbered(64), 6);
        let mut block = empty_block();
        for number in [12, 13] {
            cache.read_block(number, &mut block).unwrap();
        }
        let written = filled(0xee);
        cache.write_block(15, &written).unwrap();
        read_run(&mut cache, 40, 3); // the data share (3 of 6): full
        let before: Vec<u64> = cache.s().blocks.keys().copied().collect();
        let runs = cache.d().runs;
        let mut run = alloc::vec![0u8; 8 * BLOCK_SIZE];
        cache.read_blocks_once(10, &mut run).unwrap();
        assert!(block_of(&run, 5) == written, "a held write read once as the device's older bytes");
        for n in [0, 1, 2, 3, 4, 6, 7] {
            assert!(block_of(&run, n) == cache.d().inner.blocks[10 + n], "block {} read once wrong", 10 + n);
        }
        // 10-11, 14 and 16-17 from the device (three runs); 12, 13 and
        // 15 from memory.
        assert_eq!(cache.d().runs - runs, 3);
        assert_eq!(cache.s().blocks.keys().copied().collect::<Vec<_>>(), before, "a read once let go of a block, or kept one");
        assert!(cache.s().blocks[&15].dirty);
        consistent(&cache);
        cache.flush().unwrap();
        assert!(cache.d().inner.blocks[15] == written);
    }

    /// The same through `Look` (mnt's disks looked at): a read once and
    /// a drop pass through to the cache under it.
    #[test]
    fn a_look_passes_a_read_once_and_a_drop_to_its_cache() {
        let mut look = crate::device::Look(Cache::new(numbered(64), 16));
        let mut run = alloc::vec![0u8; 4 * BLOCK_SIZE];
        look.read_blocks_once(20, &mut run).unwrap();
        assert_eq!(look.0.len(), 0, "a read once through Look was kept");
        look.read_blocks(20, &mut run).unwrap();
        assert_eq!(look.0.data_held(), 4);
        assert_eq!(look.cache_drop(), 4);
        assert_eq!(look.0.len(), 0);
    }

    /// DROP_CACHE: every clean block let go at once - metadata and data,
    /// each slot told to the hook - and a block held to be written kept,
    /// read back as written and flushed after. The limit is unchanged:
    /// the cache fills again as it is used.
    #[test]
    fn a_drop_lets_go_of_every_clean_block_and_keeps_held_writes() {
        discarded();
        let mut cache = Cache::new(numbered(64), 16).with_discard(zeroing_discard);
        let mut block = empty_block();
        for number in 0..4 {
            cache.read_block(number, &mut block).unwrap();
        }
        let written = filled(0xee);
        cache.write_block(5, &written).unwrap();
        read_run(&mut cache, 10, 4);
        read_run(&mut cache, 10, 2);
        assert_eq!((cache.len(), cache.data_held()), (9, 4));
        assert_eq!(cache.drop_clean(), 8);
        consistent(&cache);
        assert_eq!(cache.s().blocks.keys().copied().collect::<Vec<_>>(), [5]);
        assert!(cache.s().blocks[&5].dirty);
        assert_eq!(cache.limit(), 16, "a drop changed the limit");
        let told: usize = discarded().iter().map(|&(_, length)| length / BLOCK_SIZE).sum();
        assert_eq!(told, 8, "a slot let go was not told to the hook, or one kept was");
        kept_blocks_are_right(&mut cache, &[(5, written)]);
        // Nothing clean left: nothing more to let go, nothing told.
        assert_eq!(cache.drop_clean(), 0);
        assert!(discarded().is_empty());
        // Used again, it fills again: each block the device's, read from
        // the device once more.
        let runs = cache.d().runs;
        let again = read_run(&mut cache, 10, 4);
        assert_eq!(cache.d().runs, runs + 1);
        for n in 0..4 {
            assert!(block_of(&again, n) == cache.d().inner.blocks[10 + n]);
        }
        for number in 0..16 {
            cache.read_block(number, &mut block).unwrap();
        }
        assert_eq!(cache.len(), 16, "the cache did not fill to its capacity again");
        consistent(&cache);
        cache.flush().unwrap();
        assert!(cache.d().inner.blocks[5] == written);
        cache.read_block(5, &mut block).unwrap();
        assert!(block == written);
    }

    /// A drop in a sharded cache is the whole cache's: every shard gives
    /// back its clean blocks.
    #[test]
    fn a_drop_in_shards_lets_go_of_every_shards_clean_blocks() {
        let mut cache = Cache::with_shards(numbered(256), 64, 32, 4).with_discard(zeroing_discard);
        let mut block = empty_block();
        for number in 0..24 {
            cache.read_block(number, &mut block).unwrap();
        }
        read_run(&mut cache, 100, 16);
        cache.write_block(7, &filled(0xaa)).unwrap();
        assert_eq!(cache.len(), 40);
        assert_eq!(cache.drop_clean(), 39);
        assert_eq!((cache.len(), cache.held(), cache.data_held()), (1, 1, 0));
        discarded();
    }
}

