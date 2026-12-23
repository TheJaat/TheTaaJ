//! FAT, in Rust: the file system of USB sticks made elsewhere, of SD
//! cards, and of every EFI system partition (TheTaaJ J68).
//!
//!   device  - where sectors come from: the `Sectors` trait, and a disk
//!             in memory for tests
//!   boot    - the boot sector: what kind of FAT, and where its parts
//!             are; and `format`, which makes a new one
//!   name    - long names and the 8.3 short names beside them
//!   volume  - mount, and every change: files, directories, renames
//!   exfat   - exFAT, read only (J119): its own boot region, bitmap,
//!             up-case table and entry sets, on the same `Sectors`
//!
//! FAT12, FAT16 and FAT32, read and written, with long names (VFAT).
//! Only `core` and `alloc`, as TaajFS: the same code serves the host
//! (the `fattool` example, which `tools/fat-check.sh` holds to mtools
//! and fsck.fat) and TheTaaJ's file service.
//!
//! FAT is not copy-on-write. Each change is written in the order that
//! leaves the least wrong if the power goes: a file's data, then the
//! table's links, then its directory entry. What a cut can leave is
//! what FAT's own checkers find and mend - clusters lost, never a file
//! with another's data.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod boot;
pub mod device;
pub mod exfat;
pub mod name;
mod upcase;
pub mod volume;

pub use boot::{format, format_as_mkfs_fat, Kind, MKFS_FAT_SECTORS};
pub use exfat::{ExEntry, ExFat};
pub use device::{DeviceError, MemDisk, Sectors, SECTOR};
pub use volume::{unix_to_fat, Entry, Error, Volume};
