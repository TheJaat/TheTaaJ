//! Backups (K303, backup-1): TheTaaJ's backup repository and the walks
//! over it - a backup run, restore, compare, verify and prune - written
//! against three small traits, so that the same code is tested on the
//! host (with failures injected into every operation) and runs in the
//! `backup` program (user/src/bin/backup.rs):
//!
//! - [`Target`]: the repository's directory - create, read, rename,
//!   remove, list, make a directory, sync. Any disk TheTaaJ mounts.
//! - [`Source`]: the tree backed up - list, look at, read.
//! - [`Sink`]: the directory a restore writes into, reached through a
//!   channel confined to it.
//!
//! The design, and the format in full: `docs/design/backup.md`.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod chunker;
pub mod compare;
pub mod format;
pub mod glob;
pub mod prune;
pub mod repo;
pub mod restore;
pub mod run;
pub mod verify;

use alloc::format;
use alloc::string::String;

pub use format::{Damage, Id};
pub use repo::Repository;

/// How a target's operation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetErrorKind {
    NotFound,
    Exists,
    /// No room on the disk.
    Full,
    /// Not writable here: a read-only disk or no right to (what lets a
    /// reader go on without a lock; nothing else does: code review 1,
    /// finding 9).
    ReadOnly,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetError {
    pub kind: TargetErrorKind,
    /// What the store said, for a person.
    pub message: String,
}

impl TargetError {
    pub fn new(kind: TargetErrorKind, message: &str) -> TargetError {
        TargetError { kind, message: String::from(message) }
    }
}

/// The repository's directory: paths are from it, names joined by "/".
/// Every operation a target needs - nothing that FAT, exFAT, ext4, NTFS
/// or TaajFS lacks (no links, modes, attributes, or rename over a name).
pub trait Target {
    /// A whole file: refused (Other) if it is larger than `max`, before
    /// it is read.
    fn read(&mut self, path: &str, max: usize) -> Result<alloc::vec::Vec<u8>, TargetError>;
    /// A new file made with `data` in it. Its name is one nothing has.
    fn write_new(&mut self, path: &str, data: &[u8]) -> Result<(), TargetError>;
    /// `from` given the name `to`. `to` may already be there: then the
    /// target may replace it, or refuse with Exists (callers rename only
    /// onto names whose contents would be the same).
    fn rename(&mut self, from: &str, to: &str) -> Result<(), TargetError>;
    fn remove(&mut self, path: &str) -> Result<(), TargetError>;
    /// The names in a directory.
    fn list(&mut self, directory: &str) -> Result<alloc::vec::Vec<String>, TargetError>;
    /// A directory made; Exists if there is one.
    fn make_dir(&mut self, path: &str) -> Result<(), TargetError>;
    /// Everything written so far on the disk before this returns.
    fn sync(&mut self) -> Result<(), TargetError>;
    /// Bytes free on the target's disk, if it says.
    fn free(&mut self) -> Option<u64>;
}

/// The time and random bytes.
pub trait Env {
    /// Nanoseconds since 1970 (UTC); 0 if there is no clock.
    fn now(&mut self) -> u64;
    /// Random bytes from a generator fit for keys.
    fn random(&mut self, out: &mut [u8]);
}

/// Why an operation on a repository failed. Each says what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The target failed at `path`.
    Target { path: String, error: TargetError },
    /// The target's disk is full.
    Full { free: Option<u64> },
    /// Something read from the repository cannot be used.
    Damaged { what: String, damage: Damage },
    /// No repository there (no config), or the directory is not empty
    /// (init).
    NotARepository(String),
    /// No key file opens with this password.
    WrongPassword,
    /// Another process holds the repository.
    Locked(String),
    /// What was asked cannot be done (a restore's directory not empty, a
    /// backup that is not there, a prune without a rule).
    Refused(String),
    /// Argon2id could not have its memory, or another failure of the
    /// cryptography that is not the data's.
    Crypto(String),
}

impl Error {
    pub fn describe(&self) -> String {
        match self {
            Error::Target { path, error } => format!("{path}: {}", error.message),
            Error::Full { free: Some(free) } => format!("the target is full ({} MiB free)", free >> 20),
            Error::Full { free: None } => String::from("the target is full"),
            Error::Damaged { what, damage } => format!("{what}: {}", damage.describe()),
            Error::NotARepository(why) => why.clone(),
            Error::WrongPassword => String::from("the password does not open this repository (or its key files are damaged)"),
            Error::Locked(why) => why.clone(),
            Error::Refused(why) => why.clone(),
            Error::Crypto(why) => why.clone(),
        }
    }

    pub(crate) fn target(path: &str, error: TargetError) -> Error {
        match error.kind {
            TargetErrorKind::Full => Error::Full { free: None },
            _ => Error::Target { path: String::from(path), error },
        }
    }
}

/// What a source's or a sink's operation said when it failed.
pub type Said = String;

/// What a source's entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    File,
    Directory,
    Symlink,
    /// A socket's name, or anything else with no bytes to keep.
    Other,
}

/// What a source says of an entry, without following a link at its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub kind: SourceKind,
    pub size: u64,
    pub mode: u32,
    pub owner: u32,
    pub group: u32,
    /// Nanoseconds since 1970; 0 if not known.
    pub modified: u64,
    /// When its contents or metadata last changed (ctime); 0 if not known.
    pub changed: u64,
    /// Which file it is on its volume (0: not known), and how many names
    /// it has.
    pub file: u64,
    pub links: u32,
}

/// The tree a backup reads. Paths are the source's own, absolute.
pub trait Source {
    /// The names in a directory.
    fn list(&mut self, directory: &str) -> Result<alloc::vec::Vec<String>, Said>;
    /// An entry, a symbolic link at the end not followed.
    fn meta(&mut self, path: &str) -> Result<Meta, Said>;
    /// The file's bytes, a piece at a time; its length.
    fn read(&mut self, path: &str, each: &mut dyn FnMut(&[u8])) -> Result<u64, Said>;
    fn read_link(&mut self, path: &str) -> Result<String, Said>;
    /// Its attributes (J111); none where the store keeps none.
    fn attributes(&mut self, path: &str) -> Result<alloc::vec::Vec<format::Attribute>, Said>;
}

/// The directory a restore writes into. Paths are from it. A sink must
/// never follow a symbolic link out of it (the guest's is a channel
/// confined to the directory, `Files::confined`).
pub trait Sink {
    /// A directory made where nothing is.
    fn make_dir(&mut self, path: &str) -> Result<(), Said>;
    /// A file made where nothing is - not through a link - and held open
    /// as the one `write` and `finish` go to.
    fn create(&mut self, path: &str) -> Result<(), Said>;
    /// Bytes at `offset` of the file held.
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), Said>;
    /// The file held made `size` bytes long (a hole at its end where the
    /// store keeps them), and let go.
    fn finish(&mut self, size: u64) -> Result<(), Said>;
    /// A second name for a file: `path` for what `existing` names.
    fn hard_link(&mut self, existing: &str, path: &str) -> Result<(), Said>;
    fn symlink(&mut self, target: &str, path: &str) -> Result<(), Said>;
    fn set_mode(&mut self, path: &str, mode: u32) -> Result<(), Said>;
    fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<(), Said>;
    fn set_modified(&mut self, path: &str, modified: u64) -> Result<(), Said>;
    fn set_attribute(&mut self, path: &str, attribute: &format::Attribute) -> Result<(), Said>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Said>;
    /// Remove an empty directory.
    fn remove_dir(&mut self, path: &str) -> Result<(), Said>;
    /// Whether anything - a link too - has this name.
    fn exists(&mut self, path: &str) -> bool;
    /// The names in a directory (to tell an empty one).
    fn list(&mut self, path: &str) -> Result<alloc::vec::Vec<String>, Said>;
}

/// `a/b`, or `b` when `a` is "".
pub fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        String::from(b)
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}
