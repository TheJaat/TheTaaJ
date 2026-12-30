//! TaajFS, in Rust: the format and the volume, with no operating system
//! underneath.
//!
//!   format  - the on-disk structures, bytes <-> values; no I/O
//!   jama    - version 26's free map past about 10.6 TiB: a radix tree
//!             of bitmap leaves with holes and counts (fs-pool-1)
//!   device  - where blocks come from: the BlockDevice trait, and a disk
//!             in memory for tests (which can pretend to lose power)
//!   volume  - mount, read, and copy-on-write changes
//!   check   - the whole volume checked block by block, and repaired
//!             (E1: fsck); its walk is what `tfstool dump` prints
//!   query   - the query language of J112: parsed, matched and planned
//!   btree   - an index as a B+tree of its file's blocks (version 12)
//!   names   - the names map as such a tree, by directory (version 13)
//!   seal    - an encrypted volume's device (version 21, K184): every
//!             block sealed, the seals in a tree up to the superblock
//!   boot_state - an installed disk's kernels A and B (K132): boot.state
//!             and what a start or an update makes of it (J102)
//!   partition - where the volume is on a disk: from sector 0, or in an
//!             MBR partition of type 0x7F (a USB stick to boot from)
//!   sync    - a lock with nothing under it but `core` (J78): what the
//!             block cache and the name cache take in a read through
//!             `&self`, so that several threads read one volume (`View`)
//!
//! Only `core` and `alloc`, so one implementation serves two places:
//! the host tool (tools/tfstool-rs, which adds an image-file device, a
//! dumper and a command line) and the file service inside TheTaaJ
//! (which adds a device made of virtio disk requests). A format read and
//! written by the same code on both sides cannot drift.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod bitmap;
pub mod boot_state;
pub mod btree;
pub mod cache;
pub mod check;
pub mod device;
pub mod format;
pub mod jama;
pub mod lz4;
pub mod names;
pub mod partition;
pub mod query;
pub mod seal;
pub mod slots;
pub mod sync;
pub mod volume;

pub use cache::Cache;

/// Whether the tests run under `tools/coverage.py`, which sets
/// TAAJ_COVERAGE (taajfs-cov-speed-1): there, the longest tests run
/// fewer rounds of the same work - the same lines, so the same coverage -
/// and `cargo test` runs them whole.
#[cfg(test)]
pub(crate) fn covering() -> bool {
    std::env::var_os("TAAJ_COVERAGE").is_some()
}
pub use device::{discard_pieces, BlockDevice, CachingDisk, DeviceError, MemDevice, SparseCachingDisk};
pub use volume::{format as format_volume, format17 as format_volume17, format26 as format_volume26, format8 as format_volume8, format_encrypted, format_encrypted_with, Error, FileInfo, HeldVersion, Metadata, Scrub, ScrubCounts, Trim, View, Volume, WipeBegun, Wiped, Reseal};
