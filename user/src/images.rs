//! Prepared program images (K212, images-1): a program file read once
//! and sealed, then kept, so the next start of the same file skips the
//! read.
//!
//! Every start used to read the whole file into a new memory object
//! (READ_INTO) and seal it: 292 µs of a start's ~450 on one CPU (the
//! median of 61, `spawn times`, 2026-12-18), more than init's own part.
//! The sealed object is read-only for good, and the kernel shares its
//! pages between every process started from it (J58), copying a page
//! only when one is written (K87, the kernel's own writes too). So the
//! object can be handed out again, as a new handle, for as long as the
//! file is unchanged.
//!
//! **Unchanged** is the file service's own test for its copies
//! (fileserver's `mapcache`): the path, the change stamp - a number
//! that only grows, given at every change - and the size; here the
//! change time too, which comes in the same STAT reply, so that two
//! stores whose stamps happen to agree at one path (one disk unmounted,
//! another mounted there) are still told apart. A file with stamp 0 -
//! one the store never stamped - is never kept. The STAT is made at
//! every start, as the size was asked before; only the read is saved.
//!
//! **And the priority it was made at.** The kernel gives a program
//! started from an object its maker's priority, taken when the object
//! was made (`made_at`, in MEMORY_CREATE): how a nice program's children
//! are nice too, though init starts them. A kept object keeps the
//! priority of the start that made it, so it is handed out only to a
//! start at that same priority - the spawner's now, asked of the kernel
//! (SCHED_GET) - and one made while the priority changed (asked again
//! after the object is made) is not kept at all.
//!
//! **Each cache serves one namespace.** A path means a file only in
//! the namespace it was looked up in, and a process's namespace can be
//! replaced (a mount, an unmount, a change of directory in libc). So the
//! caller says when its namespace changed: libc's `posix_spawn` by the
//! `Arc<Files>` it uses (`serve`, a weak reference: the old namespace
//! is not kept alive, and its address can't be taken by a new one while
//! it is held), `start` and the shell by `clear` where they replace
//! theirs. A clear in the middle of a start - another thread - is seen
//! by its generation: what that start read is then handed out, not kept.
//!
//! **Bounded**: at most ENTRIES files, each at most ENTRY_MAX bytes, and
//! TOTAL in all, the least recently started let go first. Programs are
//! small (2026-12-18: of 190, the median 47 KB, nine in ten under
//! 490 KB, the biggest 1.8 MB), so this holds nearly every program one
//! process starts again, and at most TOTAL bytes stay held after their
//! programs have ended. Held where they are used: each spawner keeps its
//! own, and they go with it.

use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use crate::files::{FileError, Files, Kind};
use crate::sync::Mutex;
use crate::Handle;

/// At most this many files kept.
pub const ENTRIES: usize = 16;
/// No file bigger than this is kept (it is still started, read as before).
pub const ENTRY_MAX: u64 = 8 << 20;
/// At most this many bytes kept in all.
pub const TOTAL: u64 = 16 << 20;

/// The rights on a handle handed out: enough for init to make a process
/// from it (READ) and to pass it on (TRANSFER, DUPLICATE - libc's
/// `prepared` gives imaged a copy). Never WRITE: it is shared.
const GIVEN: u32 = abi::rights::READ | abi::rights::DUPLICATE | abi::rights::TRANSFER;

/// What a file is, by STAT, and the priority a program started from it
/// inherits: the key a kept image is checked against.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Version {
    pub size: u64,
    pub stamp: u64,
    pub time: u64,
    /// The spawner's priority (SCHED_GET's level), None if not known.
    pub priority: Option<u64>,
}

impl Version {
    /// Whether an image of this version may be kept: the store stamped
    /// it, it is not too big, and its priority is known.
    pub fn keepable(&self) -> bool {
        self.stamp != 0 && self.size <= ENTRY_MAX && self.priority.is_some()
    }
}

/// This process's priority now, as the kernel records it in an object it
/// makes.
fn priority() -> Option<u64> {
    crate::sched_get(abi::sched::PROCESS, 0, abi::sched::PRIORITY).ok()
}

struct Image {
    path: String,
    version: Version,
    memory: Handle,
    /// When last handed out (the cache's own count), for which to let go.
    used: u64,
}

/// The images one namespace's starts have read.
pub struct Images {
    entries: Vec<Image>,
    bytes: u64,
    clock: u64,
    /// Counts the clears: a start that saw another number when it began
    /// does not keep what it read.
    generation: u64,
    namespace: Option<Weak<Files>>,
}

impl Default for Images {
    fn default() -> Images {
        Images::new()
    }
}

impl Images {
    pub const fn new() -> Images {
        Images { entries: Vec::new(), bytes: 0, clock: 0, generation: 0, namespace: None }
    }

    /// Lets every kept image go (the caller's namespace was replaced, or
    /// its file service started again).
    pub fn clear(&mut self) {
        for image in self.entries.drain(..) {
            let _ = crate::close(image.memory);
        }
        self.bytes = 0;
        self.generation += 1;
    }

    /// Serves the namespace `files` from now on: if it is not the one
    /// served so far, everything kept is let go.
    pub fn serve(&mut self, files: &Arc<Files>) {
        let same = self.namespace.as_ref().is_some_and(|served| Weak::ptr_eq(served, &Arc::downgrade(files)));
        if !same {
            self.clear();
            self.namespace = Some(Arc::downgrade(files));
        }
    }

    /// How many images are kept, and their bytes (tests, and anyone
    /// curious).
    pub fn held(&self) -> (usize, u64) {
        (self.entries.len(), self.bytes)
    }

    /// A new handle to the image kept for `path` at `version`, if there
    /// is one. One kept for another version is let go: the file changed.
    fn lookup(&mut self, path: &str, version: Version) -> Option<Handle> {
        let at = self.entries.iter().position(|image| image.path == path)?;
        if self.entries[at].version != version {
            self.forget(at);
            return None;
        }
        self.clock += 1;
        self.entries[at].used = self.clock;
        // A handle table full: read it again, as before there was a cache.
        crate::duplicate(self.entries[at].memory, GIVEN).ok()
    }

    /// Keeps `memory` (just read and sealed) for `path` at `version`, if
    /// it may be kept: the handle to hand out, a new one to the same
    /// object - or `memory` itself, if it is not kept.
    fn keep(&mut self, path: &str, version: Version, memory: Handle, generation: u64) -> Handle {
        if generation != self.generation || !version.keepable() {
            return memory;
        }
        let Ok(given) = crate::duplicate(memory, GIVEN) else {
            return memory;
        };
        if let Some(at) = self.entries.iter().position(|image| image.path == path) {
            self.forget(at);
        }
        while !self.entries.is_empty() && (self.entries.len() >= ENTRIES || self.bytes + version.size > TOTAL) {
            let oldest = self.entries.iter().enumerate().min_by_key(|(_, image)| image.used).map_or(0, |(at, _)| at);
            self.forget(oldest);
        }
        self.clock += 1;
        self.bytes += version.size;
        self.entries.push(Image { path: String::from(path), version, memory, used: self.clock });
        given
    }

    fn forget(&mut self, at: usize) {
        let image = self.entries.swap_remove(at);
        self.bytes -= image.version.size;
        let _ = crate::close(image.memory);
    }
}

/// Why a program's image could not be had.
#[derive(Debug)]
pub enum ImageError {
    /// STAT failed: no such file, or the file service not answering.
    Stat(FileError),
    /// Not a file (a directory, a link STAT did not follow).
    NotFile,
    /// Empty, or bigger than a program may be (`abi::PROGRAM_IMAGE_MAX`).
    Size(u64),
    /// No memory for the object.
    Memory,
    /// The read failed, or brought another size than STAT said (the file
    /// changed while it was being read).
    Read(Result<u64, FileError>),
}

/// The sealed image of the program file `path` in `files` - kept from
/// an earlier start if the file is unchanged, otherwise read now (and
/// kept, if it may be) - and its size. The handle is the caller's, to
/// hand to init or close. `cache` is locked only to look and to keep,
/// never across the read: two threads starting programs at once read at
/// once.
pub fn image(cache: &Mutex<Images>, files: &Files, path: &str) -> Result<(Handle, u64), ImageError> {
    let (kind, size, stamp, time) = files.stat_timed(path).map_err(ImageError::Stat)?;
    if kind != Kind::File {
        return Err(ImageError::NotFile);
    }
    if size == 0 || size > abi::PROGRAM_IMAGE_MAX {
        return Err(ImageError::Size(size));
    }
    let version = Version { size, stamp, time, priority: priority() };
    let generation = {
        let mut images = cache.lock();
        if let Some(memory) = images.lookup(path, version) {
            return Ok((memory, size));
        }
        images.generation
    };
    let memory = crate::memory_create(size).map_err(|_| ImageError::Memory)?;
    // Made at the priority asked above? If it changed meanwhile, the
    // object's is not known for sure: handed out, not kept.
    let version = if priority() == version.priority { version } else { Version { priority: None, ..version } };
    match files.read_into(path, memory) {
        Ok(got) if got == size => {}
        other => {
            let _ = crate::close(memory);
            return Err(ImageError::Read(other));
        }
    }
    // Read-only for good: the kernel may then use its pages as they are
    // (J58). If the file service still has it mapped writable, the seal
    // is refused and nothing is wrong - but such an object is not kept:
    // only one nobody can write may be shared by later starts.
    if crate::memory_seal(memory).is_err() {
        return Ok((memory, size));
    }
    Ok((cache.lock().keep(path, version, memory, generation), size))
}
