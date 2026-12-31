//! Where blocks come from.
//!
//! In C, tfscore takes two function pointers and a `void *Context`. The
//! Rust equivalent is a *trait*: a set of methods a type promises to
//! provide. `Volume` works with anything that implements `BlockDevice`,
//! and the compiler checks the promise - there is no `void *` to cast
//! back to the wrong thing.
//!
//! Implementations: a disk in memory, here, for tests; an image file, in
//! the host tool; virtio disk requests, in TheTaaJ's file service.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::format::{block_check, empty_block, Block, BLOCK_SIZE};

/// What a device reports when a block cannot be read or written: what
/// failed, and a number the device chose (an OS error code, a disk
/// status) - no `std::io::Error` here, as there is no `std`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceError {
    pub what: &'static str,
    pub code: Option<i64>,
}

impl DeviceError {
    pub const fn new(what: &'static str) -> DeviceError {
        DeviceError { what, code: None }
    }
}

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(code) => write!(f, "{} (error {code})", self.what),
            None => f.write_str(self.what),
        }
    }
}

impl core::error::Error for DeviceError {}

/// What a device without shared reads answers to one (it is never asked:
/// `SHARED` says so first).
const NOT_SHARED: DeviceError = DeviceError::new("this device has no reads through a shared reference");

/// What a device with no sides answers to `mend_sides` (it is never asked:
/// `read_checked_heal` gives it none to mend).
const NO_SIDES: DeviceError = DeviceError::new("this device has no sides to mend");

/// Which sides of a pool's column (fs-pool-1, `pool.rs`): a bit for each
/// member, by its place in the pool's configuration (at most 64 members).
/// Only ever used in the call that got it: a side set is never kept.
pub type Sides = u64;

/// What a checked read that may heal found (`read_checked_heal`, fs-pool-1,
/// docs/design/taajfs-pools.md part 2): whether the bytes given are the
/// ones the check names, and the sides that gave other bytes, or an error,
/// before a side that matched - to be written again with the good bytes
/// (`mend_sides`) if the volume's guard says the pointer is the current
/// one. A device with no sides says none: `read_checked_block`'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Heal {
    pub matched: bool,
    pub sides: Sides,
}

/// What a pool's scrub of one block found and did (`scrub_block`,
/// fs-pool-1, docs/design/taajfs-pools.md part 2, "Scrub, resilver,
/// replace"): every side of its column read below any cache, the bytes of
/// a matching ONLINE or OUTGOING side written to each side that did not
/// match. The default, a device with no sides: `read_checked_block`'s
/// answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scrubbed {
    /// The bytes given are the ones the check names (for a check of 0:
    /// a good side's, read).
    pub matched: bool,
    /// Sides written with the good bytes.
    pub mended: u64,
    /// Every side that may be a source was read and none matched: lost on
    /// every side, as `check` reports a lost block.
    pub lost: bool,
    /// A block whose check is 0 (unknown) whose good sides differ: none of
    /// them believed over another, none written.
    pub unknown: bool,
    /// A side needed writing - one that did not match, or a side being
    /// rebuilt - but the volume's guard said no (`mend` false), so it was
    /// not: a resilver is not finished by this walk.
    pub refused: bool,
}

/// Why a device would not take the generation a volume mounted
/// (`BlockDevice::mounted`): its own error, or a refusal in words - a
/// pool's split brain, a member missing without `degraded`, a column
/// with no side to read (taajfs-pools.md part 2, "Mount").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Device(DeviceError),
    Refused(alloc::string::String),
}

impl From<DeviceError> for Refusal {
    fn from(error: DeviceError) -> Refusal {
        Refusal::Device(error)
    }
}

pub trait BlockDevice {
    /// Whether the `*_shared` reads below are this device's own (J78):
    /// reads through `&self`, which several threads may make at once
    /// while nothing writes (a writer has `&mut`). A block cache keeps its
    /// own locks for them (`Cache`); a disk in memory needs none. A device
    /// that says false is read through `&mut` only, and a volume on it
    /// gives no `View` (volume.rs).
    const SHARED: bool = false;

    /// `read_block`, through `&self` (only where `SHARED`).
    fn read_block_shared(&self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        let _ = (number, buffer);
        Err(NOT_SHARED)
    }

    /// `read_checked_block`, through `&self` (only where `SHARED`).
    fn read_checked_block_shared(&self, number: u64, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        self.read_block_shared(number, buffer)?;
        Ok(block_check(buffer) == check)
    }

    /// `read_blocks`, through `&self` (only where `SHARED`).
    fn read_blocks_shared(&self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let mut block = empty_block();
        for (n, part) in buffer.chunks_exact_mut(block.len()).enumerate() {
            self.read_block_shared(first + n as u64, &mut block)?;
            part.copy_from_slice(&block);
        }
        Ok(())
    }

    /// `read_blocks_once`, through `&self` (only where `SHARED`).
    fn read_blocks_once_shared(&self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.read_blocks_shared(first, buffer)
    }

    /// `read_checked_blocks`, through `&self` (only where `SHARED`).
    fn read_checked_blocks_shared(&self, first: u64, buffer: &mut [u8], checks: &[u32]) -> Result<Option<usize>, DeviceError> {
        self.read_blocks_shared(first, buffer)?;
        Ok(first_mismatch(buffer, checks))
    }

    /// `read_medium`, through `&self` (only where `SHARED`).
    fn read_medium_shared(&self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.read_block_shared(number, buffer)
    }

    /// A metadata block found bad and read from its copy, written again
    /// from a read with only `&self` (j116-mend-1's mend, J78): sealed
    /// with the volume's key, as `key_block(number, 0)` then `write_block`.
    /// A device that cannot refuses, and the block stays bad until a
    /// change or a scrub mends it (only where `SHARED`).
    fn mend_shared(&self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        let _ = (number, buffer);
        Err(NOT_SHARED)
    }

    /// `read_checked_heal`, through `&self` (only where `SHARED`): a
    /// device that keeps blocks reaches the one under it under its lock.
    fn read_checked_heal_shared(&self, number: u64, buffer: &mut Block, check: u32) -> Result<Heal, DeviceError> {
        Ok(Heal { matched: self.read_checked_block_shared(number, buffer, check)?, sides: 0 })
    }

    /// `mend_sides`, through `&self` (only where `SHARED`).
    fn mend_sides_shared(&self, number: u64, buffer: &Block, sides: Sides) -> Result<(), DeviceError> {
        let _ = (number, buffer, sides);
        Err(NOT_SHARED)
    }

    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError>;
    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError>;

    /// Whether this device is a pool (fs-pool-1, `pool.rs`): its slot
    /// blocks carry labels, a checked read looks at another side when one
    /// does not match, and a volume on it mends sides through
    /// `read_checked_heal` and `mend_sides`. A volume whose superblock
    /// says FEATURE_POOL is mounted only on one. False, the default.
    fn is_pool(&self) -> bool {
        false
    }

    /// Whether this pool is a volume on one device being made one
    /// (fs-pool-1, `pool::Pool::convert`): its slots plain superblocks
    /// until its first commit, which a volume mounted on it makes as a
    /// pool's. False, the default.
    fn makes_pool(&self) -> bool {
        false
    }

    /// The least generation a commit may take, less one (fs-pool-1): the
    /// highest generation any slot carrying the pool's id holds on any of
    /// its devices, and every generation the pool has written or tried to
    /// write in a slot block since - so that no two states ever share a
    /// generation, after a fallback or a failed final flush either. The
    /// volume's next generation is one past the higher of this and its
    /// own. 0, the default: the volume's own is the only one.
    fn generation_floor(&self) -> u64 {
        0
    }

    /// The volume chose the slot of `generation` and mounted it
    /// (fs-pool-1, mount step 3): a pool takes that generation's
    /// configuration, judges its members by it, and writes that slot to
    /// every current member that lacks it (the slot rule) before it takes
    /// any write. Called once, before the volume writes anything. Ok, the
    /// default: a device with no slots of its own.
    fn mounted(&mut self, generation: u64) -> Result<(), Refusal> {
        let _ = generation;
        Ok(())
    }

    /// `read_checked_block`, saying which sides gave other bytes (or an
    /// error) before one matched (fs-pool-1): a pool reads the side its
    /// rotation chooses, then each other current side, then the sides
    /// being rebuilt; the volume mends the sides named, at once, if its
    /// guard holds (`mend_sides`). A side that matched only while being
    /// rebuilt names none: its bytes are never another side's source. The
    /// default: `read_checked_block`'s answer, and no sides.
    fn read_checked_heal(&mut self, number: u64, buffer: &mut Block, check: u32) -> Result<Heal, DeviceError> {
        Ok(Heal { matched: self.read_checked_block(number, buffer, check)?, sides: 0 })
    }

    /// Block `number`'s good bytes - the ones its current pointer's check
    /// names, as `read_checked_heal` just gave them - written to exactly
    /// `sides` (fs-pool-1). Not held in a cache as a write: the bytes are
    /// the committed tree's, so no order matters. A device with no sides
    /// refuses, the default.
    fn mend_sides(&mut self, number: u64, buffer: &Block, sides: Sides) -> Result<(), DeviceError> {
        let _ = (number, buffer, sides);
        Err(NO_SIDES)
    }

    /// Block `number` scrubbed through its pointer's `check` (fs-pool-1,
    /// the pool's scrub and resilver): a pool reads every ONLINE, OUTGOING
    /// and RESILVERING side of its column below any cache and, if `mend`
    /// (the volume's guard: the pointer is the committed tree's, and
    /// nothing since was handed or written there), writes the bytes of a
    /// matching ONLINE or OUTGOING side to every side that did not match.
    /// The good bytes are left in `buffer`. An error only when no side
    /// matched and a side that may be a source gave one (a disk gone for a
    /// moment is not damage). The default, a device with no sides:
    /// `read_checked_block`'s answer, nothing written.
    fn scrub_block(&mut self, number: u64, buffer: &mut Block, check: u32, mend: bool) -> Result<Scrubbed, DeviceError> {
        let _ = mend;
        let matched = if check == 0 {
            self.read_block(number, buffer)?;
            true
        } else {
            self.read_checked_block(number, buffer, check)?
        };
        Ok(Scrubbed { matched, lost: !matched, ..Scrubbed::default() })
    }

    /// Whether a pool's members are being rebuilt (fs-pool-1, the
    /// resilver): None if no member is RESILVERING; else the generation of
    /// the commit that made the last of them so - a walk that ends having
    /// started at or after it, with no marks, rebuilt them all - or
    /// u64::MAX while a member made RESILVERING waits for its commit. The
    /// default: None.
    fn resilver_stamp(&self) -> Option<u64> {
        None
    }

    /// A walk that started with no marks at or after the commit `stamp`
    /// names ended (fs-pool-1): the members being rebuilt are ONLINE from
    /// the next commit, and the OUTGOING members they replace leave the
    /// configuration. Whether anything changed (false if the stamp is no
    /// longer the device's). The default: nothing.
    fn resilver_done(&mut self, stamp: u64) -> bool {
        let _ = stamp;
        false
    }

    /// The change of a pool's members that its public change checked and
    /// staged, made (`apply`) or dropped (fs-pool-1, phase 3:
    /// `Volume::pool_change` commits the changes it holds between the two,
    /// only once the change is known to be taken). For `pool add`, the
    /// volume's size after commit B and whether commit A is to be made.
    /// The default, a device with no pool below it, refuses: a wrapper that
    /// does not pass this down would otherwise lose the change unseen.
    fn pool_staged(&mut self, apply: bool) -> Result<Option<(u64, bool)>, alloc::string::String> {
        let _ = apply;
        Err(alloc::string::String::from("the device holds no pool to change"))
    }

    /// Every block written so far, on the medium - not only in the
    /// device's cache, where a power cut would lose it, or let a later
    /// write land before an earlier one. A disk answers a write as soon
    /// as it has the data; this is how a file system knows the order
    /// it wrote in is the order that survives (Volume's commit).
    ///
    /// No default: each device says what it means for it - a disk
    /// sends a FLUSH, an image file on the host may leave it to the
    /// host, a disk in memory has nothing to do.
    fn flush(&mut self) -> Result<(), DeviceError>;

    /// Block `number` read into `buffer`, and whether its bytes sum to
    /// `check` (`block_check`) - a metadata block's pointer's check. A
    /// device that keeps blocks (`Cache`) remembers a check it saw match
    /// for as long as it keeps those bytes unchanged, and answers again
    /// without summing them (J115: summing was half of a small file's
    /// commit on the CPU, most of it on blocks read again from memory).
    fn read_checked_block(&mut self, number: u64, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        self.read_block(number, buffer)?;
        Ok(block_check(buffer) == check)
    }

    /// `write_block`, from a writer that has summed `buffer` already:
    /// `check` is `block_check(buffer)`. A device that keeps blocks may
    /// remember it, so that reading the block back sums nothing.
    fn write_checked_block(&mut self, number: u64, buffer: &Block, check: u32) -> Result<(), DeviceError> {
        let _ = check;
        self.write_block(number, buffer)
    }

    /// Per-user keys (K184): the next write of block `number` is sealed
    /// with `user`'s key (0: the volume's). Only an encrypted device with
    /// per-user keys does anything; layers between pass it on.
    fn key_block(&mut self, _number: u64, _user: u16) {}

    /// Per-user keys (K184): whether `user`'s key is loaded, so that blocks
    /// can be sealed with it - None where the device has no per-user keys.
    fn user_key(&self, _user: u16) -> Option<bool> {
        None
    }

    /// Per-user keys (K184): every block opened and kept above the disk
    /// forgotten - a user's key was let go, and their blocks must not be
    /// read from memory after. Blocks waiting to be written stay.
    fn forget_cached(&mut self) {}

    /// Blocks `numbers` free again before anything was committed in them
    /// (write-batch-1): a cache above the disk lets go of what it holds
    /// to be written there - nothing will read them, and writing them
    /// would only cost the disk's time. Layers between pass it on.
    fn drop_unwritten(&mut self, _numbers: &[u64]) {}

    /// Per-user keys (K184): `user`'s key loaded on the encrypted device
    /// below. False where there is none with per-user keys.
    fn load_user_key(&mut self, _user: u16, _key: &[u8; 32]) -> bool {
        false
    }

    /// Per-user keys (K184): `user`'s key let go below. Whether it was
    /// loaded.
    fn drop_user_key(&mut self, _user: u16) -> bool {
        false
    }

    /// Per-user keys (K184, k184-3): whether `key` is the one loaded for
    /// `user` - a second session of theirs must bring the same key. None
    /// where none is loaded for them, or the device has no per-user keys.
    fn user_key_is(&mut self, _user: u16, _key: &[u8; 32]) -> Option<bool> {
        None
    }

    /// Blocks `first`, `first + 1`, ... into `buffer`, whose length is a
    /// whole number of blocks. One block at a time unless a device can
    /// do better - a disk, in one request (journal entry 080).
    fn read_blocks(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let mut block = empty_block();
        for (n, part) in buffer.chunks_exact_mut(block.len()).enumerate() {
            self.read_block(first + n as u64, &mut block)?;
            part.copy_from_slice(&block);
        }
        Ok(())
    }

    /// `read_blocks`, for blocks read once and not asked for again
    /// (fs-cache-2): a device that keeps blocks (`Cache`) gives those it
    /// holds, and keeps none of the others. The volume's free map is read
    /// so at mount - 8192 blocks for a disk of 1 TiB, kept in memory by
    /// the volume itself; kept by the cache too, each was a page of the
    /// cache's touched for the first time, and stickinstall64's mount
    /// went from 550 ms to 1.8 s once the cache was a quarter of fs's
    /// memory (j115-11). By default, `read_blocks`.
    fn read_blocks_once(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.read_blocks(first, buffer)
    }

    /// `read_blocks`, each block then checked against its entry in
    /// `checks` (one per block; 0: not checked, as a pointer of a volume
    /// before version 8 says): the first block, by its place in the run,
    /// whose bytes do not sum to its check - None if all do. A device
    /// that keeps blocks (`Cache`) answers a block it saw match that
    /// check, its bytes unchanged since, without summing it again
    /// (j115-files-1: a file's data was summed on every read, ~2 us a block
    /// from memory on TheTaaJ, where `read_checked_block` already spared
    /// metadata that since j115-5).
    fn read_checked_blocks(&mut self, first: u64, buffer: &mut [u8], checks: &[u32]) -> Result<Option<usize>, DeviceError> {
        self.read_blocks(first, buffer)?;
        Ok(first_mismatch(buffer, checks))
    }

    /// `buffer` - a whole number of blocks - written as blocks `first`,
    /// `first + 1`, ... One block at a time unless a device can do
    /// better: a disk, in one request (J78).
    fn write_blocks(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        let mut block = empty_block();
        for (n, part) in buffer.chunks_exact(block.len()).enumerate() {
            block.copy_from_slice(part);
            self.write_block(first + n as u64, &block)?;
        }
        Ok(())
    }

    /// Several runs of blocks written, each as `write_blocks` - in any
    /// order, perhaps at once (J78: a disk keeps several requests in
    /// flight). Done when every one is written, or an error; then which
    /// were is not known. The order a file system needs is kept by
    /// `flush`, never by the order of these.
    fn write_runs(&mut self, runs: &[(u64, &[u8])]) -> Result<(), DeviceError> {
        for &(first, buffer) in runs {
            self.write_blocks(first, buffer)?;
        }
        Ok(())
    }

    /// The runs written as `write_runs` does, and - once this returns
    /// Ok - they and every write before them on the medium: what
    /// `write_runs` then `flush` give, the default. A device may do better
    /// (j115-commit-2): a disk with Force Unit Access writes the runs so,
    /// and needs no FLUSH if nothing else was written since the last.
    /// The order a file system needs is kept as with `flush`: nothing of
    /// these runs is known to be on the medium before this returns, and
    /// all of it is after.
    fn write_runs_durable(&mut self, runs: &[(u64, &[u8])]) -> Result<(), DeviceError> {
        self.write_runs(runs)?;
        self.flush()
    }

    /// Runs of blocks given as the blocks themselves, wherever each lies
    /// (a cache's slots): written as `write_runs` - or, with `durable`,
    /// `write_runs_durable` - writes them. The default puts each run's
    /// blocks side by side first, in one buffer of its size, and writes
    /// that. A device that copies the bytes anyway on their way to the
    /// disk (a driver's window) copies each block there instead
    /// (fs-bulk-1): one copy of a commit's blocks fewer, and no memory
    /// taken - touched for the first time, on TheTaaJ a fault a page -
    /// for the buffers.
    fn write_block_runs(&mut self, runs: &[(u64, &[&Block])], durable: bool) -> Result<(), DeviceError> {
        let owned: Vec<(u64, Vec<u8>)> = runs
            .iter()
            .map(|&(first, blocks)| {
                let mut bytes = Vec::with_capacity(blocks.len() * core::mem::size_of::<Block>());
                for block in blocks {
                    bytes.extend_from_slice(&block[..]);
                }
                (first, bytes)
            })
            .collect();
        let views: Vec<(u64, &[u8])> = owned.iter().map(|(first, bytes)| (*first, &bytes[..])).collect();
        if durable {
            self.write_runs_durable(&views)
        } else {
            self.write_runs(&views)
        }
    }

    /// Blocks `first` to `first + count - 1` hold nothing anyone will
    /// read again (J117): an SSD may forget them (TRIM, NVMe's
    /// deallocate), an image file may give their space back. After it,
    /// what they read as is not known - zeros, or what was there. A
    /// hint: a device that cannot does nothing, which is the default.
    fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
        let _ = (first, count);
        Ok(())
    }

    /// Whether `discard` tells the medium anything (fstools-1): a disk
    /// that takes no discards does nothing with one.
    fn discards(&mut self) -> bool {
        false
    }

    /// How many blocks the device holds now, if it can say (fstools-1:
    /// what a volume on it may grow to).
    fn blocks(&mut self) -> Option<u64> {
        None
    }

    /// Block `number` as the medium holds it (J116's scrub): not a copy
    /// a cache kept from an earlier read, which could hide that the disk
    /// has since gone bad - nor make good what is bad there. A block held
    /// to be written is still the medium's to be: that is returned. A
    /// device with no cache of its own: `read_block`, the default.
    fn read_medium(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.read_block(number, buffer)
    }

    /// A cache's reads so far: answered from memory, and gone to the
    /// device under it (`Cache::stats`). None for a device that is not
    /// a cache. For the file service's times (smallfiles-3).
    fn cache_counts(&self) -> Option<(u64, u64)> {
        None
    }

    /// How many blocks a cache keeps now (`Cache::len`); 0 for a device
    /// that is not a cache (j115-9).
    fn cache_held(&self) -> usize {
        0
    }

    /// A cache's limit set (Some: at most that many blocks, letting go
    /// of what it must) or lifted (None) - `Cache::set_limit`. How many
    /// blocks it let go; 0 for a device that is not a cache.
    fn cache_limit(&mut self, _blocks: Option<usize>) -> usize {
        0
    }

    /// Every block a cache keeps only to be read again let go at once,
    /// and its page given back - those held to be written stay
    /// (`Cache::drop_clean`, fs-cache-2). How many; 0 for a device that
    /// is not a cache.
    fn cache_drop(&mut self) -> usize {
        0
    }

    /// What the device keeps of its own, scrubbed (K184: an encrypted
    /// volume's seal tree, read in all its copies and mended): pieces
    /// read, copies mended, pieces lost. None for a device with nothing
    /// of its own, the default. The volume's scrub calls it as it ends.
    fn scrub_own(&mut self) -> Result<Option<(u64, u64, u64)>, DeviceError> {
        Ok(None)
    }

    /// The most blocks a volume on it may be made smaller to, if what
    /// the device keeps after the volume's end must first move inside
    /// the old end (shrink-2: an encrypted volume's seal tree). None, the
    /// default: any size.
    fn shrinks_to(&mut self) -> Option<u64> {
        None
    }

    /// The volume is being made `total` blocks (shrink-2): the next
    /// superblock of that size is written with what the device keeps
    /// after the end moved to after the new end. Refused past
    /// `shrinks_to`. Nothing to do, the default.
    fn shrink_own(&mut self, total: u64) -> Result<(), DeviceError> {
        let _ = total;
        Ok(())
    }

    /// The fewest blocks a volume on it may be grown to, if what the
    /// device keeps after the volume's end must be written again past
    /// itself first (grow-crypt-1: an encrypted volume's seal tree).
    /// None, the default: any bigger size.
    fn grows_from(&mut self) -> Option<u64> {
        None
    }

    /// The volume is being made `total` blocks, bigger (grow-crypt-1):
    /// the next superblock of that size is written with what the device
    /// keeps after the end written again after the new end. The device
    /// checks it has the room. A device that keeps nothing there: its
    /// block `total - 1` must read, the default.
    fn grow_own(&mut self, total: u64) -> Result<(), DeviceError> {
        let mut block = empty_block();
        self.read_block(total - 1, &mut block)
    }

    /// The user slot block the device keeps (K109) to be written again by
    /// the next commits, at both its places (`Volume::rewrite_user_slots`:
    /// `tfstool fsck --repair`). Whether the device keeps one; false, the
    /// default.
    fn rewrite_own_slots(&mut self) -> bool {
        false
    }

    /// Whether the user slot block still waits for a commit to be written
    /// (`seal::Sealed::user_slots_pending`). False, the default.
    fn own_slots_pending(&self) -> bool {
        false
    }

    /// The user slot block checked as it is on the disk, each copy's MAC
    /// too (`seal::Sealed::check_user_slots`). None, the default: the
    /// device keeps none, or cannot check it.
    fn check_own_slots(&mut self) -> Option<crate::seal::SlotsReport> {
        None
    }
}

/// Of the blocks in `buffer`, the first whose bytes do not sum to its
/// entry in `checks` (0: not checked) - `read_checked_blocks`' default.
pub fn first_mismatch(buffer: &[u8], checks: &[u32]) -> Option<usize> {
    buffer.chunks_exact(core::mem::size_of::<Block>()).zip(checks).position(|(block, &check)| check != 0 && block_check(block) != check)
}

/// What MemDevice leaves in a block it is told to discard: bytes no
/// volume writes, so a test finds a discarded block that was still in
/// use as damage.
pub const DISCARDED: u8 = 0xD5;

/// A block number as an index into a test device's blocks: past what
/// `usize` holds is past any end (`usize::MAX`), never a wrapped index.
fn at(number: u64) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

/// A disk held in memory, for tests.
///
/// `writes_left` simulates a power cut: once it reaches zero, every
/// further write fails and changes nothing. Running an operation with
/// every possible cut-off point is how the tests prove copy-on-write
/// really leaves the old state intact.
pub struct MemDevice {
    pub blocks: Vec<Block>,
    pub writes_left: Option<usize>,
}

impl MemDevice {
    pub fn new(count: u64) -> MemDevice {
        MemDevice { blocks: vec![empty_block(); at(count)], writes_left: None }
    }
}

impl BlockDevice for MemDevice {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        let block = self.blocks.get(at(number)).ok_or(DeviceError::new("read past the end"))?;
        *buffer = *block;
        Ok(())
    }

    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        if let Some(left) = self.writes_left.as_mut() {
            if *left == 0 {
                return Err(DeviceError::new("simulated power loss"));
            }
            *left -= 1;
        }
        let block = self.blocks.get_mut(at(number)).ok_or(DeviceError::new("write past the end"))?;
        *block = *buffer;
        Ok(())
    }

    /// Memory has no cache in front of it: every write is "on the
    /// medium" when it returns.
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }

    /// Each block filled with DISCARDED. After a power cut, nothing (as
    /// a write).
    fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
        if self.writes_left == Some(0) {
            return Err(DeviceError::new("simulated power loss"));
        }
        let blocks = self.blocks.get_mut(at(first)..at(first.saturating_add(count))).ok_or(DeviceError::new("discard past the end"))?;
        for block in blocks {
            block.fill(DISCARDED);
        }
        Ok(())
    }

    fn discards(&mut self) -> bool {
        true
    }

    fn blocks(&mut self) -> Option<u64> {
        u64::try_from(self.blocks.len()).ok()
    }
}

/// A disk in memory with a write cache, for tests: what a real disk
/// does, and what MemDevice does not.
///
/// A write goes into the cache and is answered; it reaches `blocks` -
/// the medium - only when `flush` says so. A power cut (`lose_power`)
/// loses the cache, except for the writes the disk happened to have
/// written out already - any of them, in any order, which the test
/// chooses. Reads see the cache, as a real disk's do.
pub struct CachingDisk {
    pub blocks: Vec<Block>,
    /// Writes answered but not yet on the medium, oldest first.
    pub cached: Vec<(u64, Block)>,
    /// Like MemDevice's `writes_left`, but counting flushes too: once it
    /// reaches zero, every write and every flush fails. The power can go
    /// while a flush is under way - after the last write of a change
    /// and before the disk has written it out - and that moment is the
    /// one an order of writes is for.
    pub requests_left: Option<usize>,
    pub flushes: usize,
}

impl CachingDisk {
    pub fn new(blocks: Vec<Block>, requests_left: Option<usize>) -> CachingDisk {
        CachingDisk { blocks, cached: Vec::new(), requests_left, flushes: 0 }
    }

    /// One more request, if the power holds.
    fn request(&mut self) -> Result<(), DeviceError> {
        if let Some(left) = self.requests_left.as_mut() {
            if *left == 0 {
                return Err(DeviceError::new("simulated power loss"));
            }
            *left -= 1;
        }
        Ok(())
    }

    /// The power goes: of the cached writes, those for which `landed`
    /// says yes reached the medium, the rest are lost. Then the power
    /// is back, with nothing cached and no limit on writes.
    pub fn lose_power(&mut self, mut landed: impl FnMut(u64) -> bool) {
        for (number, block) in core::mem::take(&mut self.cached) {
            if landed(number) {
                self.blocks[at(number)] = block;
            }
        }
        self.requests_left = None;
    }
}

impl BlockDevice for CachingDisk {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        let on_medium = self.blocks.get(at(number)).ok_or(DeviceError::new("read past the end"))?;
        let newest = self.cached.iter().rev().find(|(n, _)| *n == number).map(|(_, block)| block);
        *buffer = *newest.unwrap_or(on_medium);
        Ok(())
    }

    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.request()?;
        if at(number) >= self.blocks.len() {
            return Err(DeviceError::new("write past the end"));
        }
        self.cached.push((number, *buffer));
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        self.request()?;
        for (number, block) in core::mem::take(&mut self.cached) {
            self.blocks[at(number)] = block;
        }
        self.flushes += 1;
        Ok(())
    }
}

/// `CachingDisk` over a sparse medium (fs-pool-1): blocks in a map, a
/// block never written reading as zeros, so a test may cut the power on
/// a volume of 20 TiB, or 8 EiB, in a few MiB of memory
/// (docs/design/taajfs-pools.md, Part 5, test 5). `total` is how many
/// blocks the disk has; a test that grows a volume makes it more first.
/// A block written as zeros is dropped from the map, as it reads the
/// same.
pub struct SparseCachingDisk {
    pub blocks: BTreeMap<u64, Block>,
    pub total: u64,
    /// Writes answered but not yet on the medium, oldest first.
    pub cached: Vec<(u64, Block)>,
    /// As CachingDisk's: requests (writes and flushes) until the power
    /// goes.
    pub requests_left: Option<usize>,
    pub flushes: usize,
}

impl SparseCachingDisk {
    pub fn new(blocks: BTreeMap<u64, Block>, total: u64, requests_left: Option<usize>) -> SparseCachingDisk {
        SparseCachingDisk { blocks, total, cached: Vec::new(), requests_left, flushes: 0 }
    }

    /// One more request, if the power holds.
    fn request(&mut self) -> Result<(), DeviceError> {
        if let Some(left) = self.requests_left.as_mut() {
            if *left == 0 {
                return Err(DeviceError::new("simulated power loss"));
            }
            *left -= 1;
        }
        Ok(())
    }

    fn put(&mut self, number: u64, block: Block) {
        if block.iter().all(|&b| b == 0) {
            self.blocks.remove(&number);
        } else {
            self.blocks.insert(number, block);
        }
    }

    /// The power goes, as `CachingDisk::lose_power`: of the cached
    /// writes, those `landed` says yes to reached the medium.
    pub fn lose_power(&mut self, mut landed: impl FnMut(u64) -> bool) {
        for (number, block) in core::mem::take(&mut self.cached) {
            if landed(number) {
                self.put(number, block);
            }
        }
        self.requests_left = None;
    }
}

impl BlockDevice for SparseCachingDisk {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        if number >= self.total {
            return Err(DeviceError::new("read past the end"));
        }
        let newest = self.cached.iter().rev().find(|(n, _)| *n == number).map(|(_, block)| block);
        *buffer = newest.or_else(|| self.blocks.get(&number)).copied().unwrap_or([0; BLOCK_SIZE]);
        Ok(())
    }

    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.request()?;
        if number >= self.total {
            return Err(DeviceError::new("write past the end"));
        }
        self.cached.push((number, *buffer));
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        self.request()?;
        for (number, block) in core::mem::take(&mut self.cached) {
            self.put(number, block);
        }
        self.flushes += 1;
        Ok(())
    }

    fn blocks(&mut self) -> Option<u64> {
        Some(self.total)
    }
}

/// What a disk is asked to discard for the blocks `first..first+count`
/// of a volume that starts at sector `offset`, `per_block` sectors a
/// block (J117): pieces of sectors, (first, count), on the disk's own
/// numbering. Rounded inward to the disk's `granularity` - a piece of a
/// discard unit is not thrown away, since the rest of it may hold what is
/// live - and none longer than `max` sectors (0: no limit), each a whole
/// number of units: none, if a unit is longer than `max`.
pub fn discard_pieces(offset: u64, per_block: u64, first: u64, count: u64, granularity: u32, max: u32) -> alloc::vec::Vec<(u64, u32)> {
    let unit = u64::from(granularity.max(1));
    let start = (offset + first * per_block).div_ceil(unit) * unit;
    let end = (offset + (first + count) * per_block) / unit * unit;
    let limit = if max == 0 { u64::from(u32::MAX) } else { u64::from(max) };
    let most = (limit / unit * unit).min(u64::from(u32::MAX) / unit * unit);
    let mut pieces = alloc::vec::Vec::new();
    if most == 0 {
        return pieces;
    }
    let mut at = start;
    while at < end {
        let n = (end - at).min(most);
        pieces.push((at, n as u32));
        at += n;
    }
    pieces
}

/// A device only looked at (mnt-disks-1): reads go through, and every
/// write is refused here, whatever is asked of the volume on it. For
/// another system's disk - hibernated, it trusts that nothing on its
/// disk has changed.
pub struct Look<D>(pub D);

const LOOK_ONLY: DeviceError = DeviceError::new("only looked at: nothing is written");

impl<D: BlockDevice> BlockDevice for Look<D> {
    /// As the device looked at: reads pass through, the mend is refused
    /// as every write is.
    const SHARED: bool = D::SHARED;
    fn read_block_shared(&self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.0.read_block_shared(number, buffer)
    }
    fn read_checked_block_shared(&self, number: u64, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        self.0.read_checked_block_shared(number, buffer, check)
    }
    fn read_blocks_shared(&self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.0.read_blocks_shared(first, buffer)
    }
    fn read_blocks_once_shared(&self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.0.read_blocks_once_shared(first, buffer)
    }
    fn read_checked_blocks_shared(&self, first: u64, buffer: &mut [u8], checks: &[u32]) -> Result<Option<usize>, DeviceError> {
        self.0.read_checked_blocks_shared(first, buffer, checks)
    }
    fn read_medium_shared(&self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.0.read_medium_shared(number, buffer)
    }
    fn mend_shared(&self, _: u64, _: &Block) -> Result<(), DeviceError> {
        Err(LOOK_ONLY)
    }
    fn read_checked_heal_shared(&self, number: u64, buffer: &mut Block, check: u32) -> Result<Heal, DeviceError> {
        self.0.read_checked_heal_shared(number, buffer, check)
    }
    fn mend_sides_shared(&self, _: u64, _: &Block, _: Sides) -> Result<(), DeviceError> {
        Err(LOOK_ONLY)
    }
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.0.read_block(number, buffer)
    }
    fn write_block(&mut self, _: u64, _: &Block) -> Result<(), DeviceError> {
        Err(LOOK_ONLY)
    }
    /// A pool looked at is read as one: its checked reads go to another
    /// side when one does not match. It is never told a generation was
    /// mounted (`mounted`, the default here): that would write the slot
    /// rule's slots, and nothing is written.
    fn is_pool(&self) -> bool {
        self.0.is_pool()
    }
    fn generation_floor(&self) -> u64 {
        self.0.generation_floor()
    }
    fn makes_pool(&self) -> bool {
        self.0.makes_pool()
    }
    fn read_checked_heal(&mut self, number: u64, buffer: &mut Block, check: u32) -> Result<Heal, DeviceError> {
        self.0.read_checked_heal(number, buffer, check)
    }
    fn mend_sides(&mut self, _: u64, _: &Block, _: Sides) -> Result<(), DeviceError> {
        Err(LOOK_ONLY)
    }
    /// Read on every side, nothing written.
    fn scrub_block(&mut self, number: u64, buffer: &mut Block, check: u32, _: bool) -> Result<Scrubbed, DeviceError> {
        self.0.scrub_block(number, buffer, check, false)
    }
    fn resilver_stamp(&self) -> Option<u64> {
        self.0.resilver_stamp()
    }
    /// Nothing was written: nothing to wait for.
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
    fn read_blocks(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.0.read_blocks(first, buffer)
    }
    fn read_blocks_once(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.0.read_blocks_once(first, buffer)
    }
    fn read_checked_block(&mut self, number: u64, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        self.0.read_checked_block(number, buffer, check)
    }
    fn read_checked_blocks(&mut self, first: u64, buffer: &mut [u8], checks: &[u32]) -> Result<Option<usize>, DeviceError> {
        self.0.read_checked_blocks(first, buffer, checks)
    }
    fn blocks(&mut self) -> Option<u64> {
        self.0.blocks()
    }
    fn read_medium(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.0.read_medium(number, buffer)
    }
    fn cache_counts(&self) -> Option<(u64, u64)> {
        self.0.cache_counts()
    }
    fn cache_held(&self) -> usize {
        self.0.cache_held()
    }
    fn cache_limit(&mut self, blocks: Option<usize>) -> usize {
        self.0.cache_limit(blocks)
    }
    fn cache_drop(&mut self) -> usize {
        self.0.cache_drop()
    }
    fn drop_unwritten(&mut self, numbers: &[u64]) {
        self.0.drop_unwritten(numbers)
    }
    fn user_key(&self, user: u16) -> Option<bool> {
        self.0.user_key(user)
    }
    fn forget_cached(&mut self) {
        self.0.forget_cached()
    }
    fn load_user_key(&mut self, user: u16, key: &[u8; 32]) -> bool {
        self.0.load_user_key(user, key)
    }
    fn drop_user_key(&mut self, user: u16) -> bool {
        self.0.drop_user_key(user)
    }
    fn user_key_is(&mut self, user: u16, key: &[u8; 32]) -> Option<bool> {
        self.0.user_key_is(user, key)
    }
}

/// How much of each superblock's block `Watched` compares: its first
/// sector, which holds every field (as mnt's look at an installed disk).
pub const WATCHED_BYTES: usize = 512;

/// The two superblocks a volume on someone else's disk was last seen
/// with (j67-taajfs-1): as mounted, then as this side itself wrote them.
/// Shared by the `Guard` that writes and whoever asks, between writes,
/// whether the volume is still the one mounted (mnt's listing). Once
/// they differ from the medium's - the installer wrote the disk, or
/// mkvol, or another machine - it is "replaced" for good: nothing more
/// is written, as what this side knows of the volume would land on
/// whatever is there now.
#[derive(Clone)]
pub struct Watched(alloc::rc::Rc<core::cell::RefCell<Option<[[u8; WATCHED_BYTES]; 2]>>>);

impl Watched {
    pub fn new(supers: [[u8; WATCHED_BYTES]; 2]) -> Watched {
        Watched(alloc::rc::Rc::new(core::cell::RefCell::new(Some(supers))))
    }

    /// Whether `now`, the superblocks' first sectors as the medium holds
    /// them, are the ones last seen. No: replaced, from now on.
    pub fn still(&self, now: &[[u8; WATCHED_BYTES]; 2]) -> bool {
        let mut seen = self.0.borrow_mut();
        let same = seen.as_ref() == Some(now);
        if !same {
            *seen = None;
        }
        same
    }

    pub fn replaced(&self) -> bool {
        self.0.borrow().is_none()
    }

    /// Superblock `slot` written by this side: what it is seen with now.
    fn wrote(&self, slot: usize, block: &[u8]) {
        if let Some(seen) = self.0.borrow_mut().as_mut() {
            seen[slot].copy_from_slice(&block[..WATCHED_BYTES]);
        }
    }
}

/// A device on a disk someone else may write meanwhile (j67-taajfs-1:
/// a second TaajFS disk at /mnt/disk, which the installer and mkvol may
/// take): before the first write after each flush - a commit's first -
/// and before each write of a superblock - its last, the one that makes
/// it count - the medium's superblocks are read and must be the ones
/// `Watched` last saw. Else the write is refused, and every one after.
/// A commit begun before an install and ended after it is refused at its
/// superblock: what it wrote before lands in blocks the new volume does
/// not yet hold as its own only if the install has not got to them.
pub struct Guard<D> {
    pub device: D,
    watched: Watched,
    /// Looked at since the last flush.
    checked: bool,
}

const REPLACED: DeviceError = DeviceError::new("the volume on the disk is not the one mounted (written by another): nothing written");

impl<D: BlockDevice> Guard<D> {
    /// `device`, its superblocks read now as the ones to keep finding.
    pub fn new(mut device: D) -> Result<(Guard<D>, Watched), DeviceError> {
        let watched = Watched::new(Guard::supers(&mut device)?);
        Ok((Guard { device, watched: watched.clone(), checked: false }, watched))
    }

    fn supers(device: &mut D) -> Result<[[u8; WATCHED_BYTES]; 2], DeviceError> {
        let mut supers = [[0u8; WATCHED_BYTES]; 2];
        let mut block = empty_block();
        for (slot, number) in [crate::format::SUPER_A, crate::format::SUPER_B].into_iter().enumerate() {
            device.read_medium(number, &mut block)?;
            supers[slot].copy_from_slice(&block[..WATCHED_BYTES]);
        }
        Ok(supers)
    }

    /// Before blocks `first` to `first + count - 1` are written.
    fn before(&mut self, first: u64, count: usize) -> Result<(), DeviceError> {
        if self.watched.replaced() {
            return Err(REPLACED);
        }
        let superblock = count > 0 && first <= crate::format::SUPER_B;
        if !self.checked || superblock {
            let now = Guard::supers(&mut self.device)?;
            if !self.watched.still(&now) {
                return Err(REPLACED);
            }
            self.checked = true;
        }
        Ok(())
    }

    /// After `buffer` was written from block `first` on.
    fn after(&mut self, first: u64, buffer: &[u8]) {
        for (n, block) in buffer.chunks_exact(crate::format::BLOCK_SIZE).enumerate() {
            let number = first.saturating_add(n as u64);
            if number <= crate::format::SUPER_B {
                self.watched.wrote(number as usize, block);
            }
        }
    }
}

impl<D: BlockDevice> BlockDevice for Guard<D> {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.device.read_block(number, buffer)
    }
    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.before(number, 1)?;
        self.device.write_block(number, buffer)?;
        self.after(number, buffer);
        Ok(())
    }
    fn write_checked_block(&mut self, number: u64, buffer: &Block, check: u32) -> Result<(), DeviceError> {
        self.before(number, 1)?;
        self.device.write_checked_block(number, buffer, check)?;
        self.after(number, buffer);
        Ok(())
    }
    fn write_blocks(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        self.before(first, buffer.len() / crate::format::BLOCK_SIZE)?;
        self.device.write_blocks(first, buffer)?;
        self.after(first, buffer);
        Ok(())
    }
    fn write_runs(&mut self, runs: &[(u64, &[u8])]) -> Result<(), DeviceError> {
        let lowest = runs.iter().filter(|(_, buffer)| !buffer.is_empty()).map(|&(first, _)| first).min();
        if let Some(lowest) = lowest {
            self.before(lowest, 1)?;
        }
        self.device.write_runs(runs)?;
        for &(first, buffer) in runs {
            self.after(first, buffer);
        }
        Ok(())
    }
    fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
        self.before(first, usize::try_from(count).unwrap_or(usize::MAX))?;
        self.device.discard(first, count)
    }
    fn discards(&mut self) -> bool {
        self.device.discards()
    }
    /// The next write is a new commit's: looked at again.
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.checked = false;
        self.device.flush()
    }
    fn read_blocks(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.device.read_blocks(first, buffer)
    }
    fn read_blocks_once(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.device.read_blocks_once(first, buffer)
    }
    fn read_checked_block(&mut self, number: u64, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        self.device.read_checked_block(number, buffer, check)
    }
    fn blocks(&mut self) -> Option<u64> {
        self.device.blocks()
    }
    fn read_medium(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.device.read_medium(number, buffer)
    }
    fn cache_counts(&self) -> Option<(u64, u64)> {
        self.device.cache_counts()
    }
    fn cache_held(&self) -> usize {
        self.device.cache_held()
    }
    fn cache_limit(&mut self, blocks: Option<usize>) -> usize {
        self.device.cache_limit(blocks)
    }
    fn cache_drop(&mut self) -> usize {
        self.device.cache_drop()
    }
    fn drop_unwritten(&mut self, numbers: &[u64]) {
        self.device.drop_unwritten(numbers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discards_are_rounded_inward_and_split() {
        // Blocks of 8 sectors, a volume from sector 0, any granularity
        // a block holds: as they are.
        assert_eq!(discard_pieces(0, 8, 10, 3, 1, 0), [(80, 24)]);
        assert_eq!(discard_pieces(0, 8, 10, 3, 8, 0), [(80, 24)]);
        // A partition that starts at sector 2048 + 3: whole blocks are no
        // longer whole units of 8, and only what lies in whole units goes.
        assert_eq!(discard_pieces(2051, 8, 0, 4, 8, 0), [(2056, 24)]);
        // A unit bigger than the range: nothing at all.
        assert_eq!(discard_pieces(0, 8, 1, 2, 64, 0), []);
        // Units of 64 sectors (8 blocks): blocks 5..30 keep 8..24 only.
        assert_eq!(discard_pieces(0, 8, 5, 25, 64, 0), [(64, 128)]);
        // At most 100 sectors a request: pieces of 96, whole units of 8.
        assert_eq!(discard_pieces(0, 8, 0, 30, 8, 100), [(0, 96), (96, 96), (192, 48)]);
        // A limit below one unit: no request could be right.
        assert_eq!(discard_pieces(0, 8, 0, 2, 16, 4), []);
        // Nothing asked: nothing.
        assert_eq!(discard_pieces(0, 8, 7, 0, 1, 0), []);
        // The volume's last blocks on a huge disk: no overflow.
        assert_eq!(discard_pieces(1 << 40, 8, u64::from(u32::MAX) - 1, 1, 8, 0), [((1 << 40) + (u64::from(u32::MAX) - 1) * 8, 8)]);
    }
}
