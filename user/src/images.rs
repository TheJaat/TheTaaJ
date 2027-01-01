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
//! **Unchanged**: the same path, change stamp, size and change time,
//! on the same TaajFS volume - and only TaajFS's files are kept. Its
//! stamp is one counter for the whole volume, given at every change and
//! never set back, so a file with the same stamp is the same file. Other
//! stores' stamps are not that (images-1's review): ext4's is the
//! modification time, which `touch -r`, tar or a copy keeping times set
//! back, with whole seconds on old inodes; FAT's and exFAT's are the
//! time to 2 seconds for a file not written since the mount; packages'
//! restart at 1 with their service; the memory store's restart with
//! it. (The file service's own `mapcache` can use such stamps because
//! it also hears every change, removal and rename; a spawner does not.)
//! TaajFS is told by its volume id (SPACE, TaajFS version 20 on), which
//! is part of the key: two TaajFS disks mounted at one path in turn are
//! told apart too. The STAT and the SPACE are asked at every start (the
//! size was asked before); only the read is saved.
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
//! TOTAL in all, the least recently started let go first. And by the
//! spawner's own memory limit: a kept object stays counted against its
//! maker (MEMORY_CREATE), so the kept images may take at most an eighth
//! of the room the spawner has left under its limit, and an object that
//! does not fit for want of memory lets every kept image go and is made
//! again - a spawner under a tight limit gets back what it had before
//! (images-1's review). Programs are
//! small (2026-12-18: of 190, the median 47 KB, nine in ten under
//! 490 KB, the biggest 1.8 MB), so this holds nearly every program one
//! process starts again, and at most TOTAL bytes stay held after their
//! programs have ended. Held where they are used: each spawner keeps its
//! own, and they go with it.
//!
//! **And one for every spawner, in the file service**
//! (k212-shared-images-1, K212). A cache per spawner reads each file
//! once per spawner: two shells, or a shell and `make`, each read it. So
//! the file service's image of the file - MAP's sealed copy (J79), kept
//! by the service for everyone, forgotten at any change - is asked for
//! before a file is read here, and made the spawner's own by a one-piece
//! MEMORY_COMPOSE: the kernel takes a program's priority and memory
//! limit from its image's maker, and the composer is the maker
//! (`image_with` says the whole of it).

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
    /// The TaajFS volume it is on; None for any other store.
    pub volume: Option<[u8; fileserver::protocol::VOLUME_ID_BYTES]>,
}

impl Version {
    /// Whether an image of this version may be kept: on TaajFS, stamped,
    /// not too big, and its priority known.
    pub fn keepable(&self) -> bool {
        self.volume.is_some() && self.stamp != 0 && self.size <= ENTRY_MAX && self.priority.is_some()
    }
}

/// This process's priority now, as the kernel records it in an object it
/// makes.
pub fn priority() -> Option<u64> {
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
    /// Starts served from a kept image, for the tests (schedbench's
    /// `images`, through libc's `__taaj_spawn_images_hits`).
    hits: u64,
    /// Starts given the file service's image instead
    /// (k212-shared-images-1; libc's `__taaj_spawn_images_shared`).
    shared: u64,
    namespace: Option<Weak<Files>>,
    /// Programs from packages found to be the bytes their package signed
    /// (spawn-fast-1, `pkg::verified`): kept by that digest, beside the
    /// images kept by path above. The two share TOTAL and the room's
    /// eighth.
    verified: pkg::verified::Verified<Handle>,
}

impl Default for Images {
    fn default() -> Images {
        Images::new()
    }
}

impl Images {
    pub const fn new() -> Images {
        Images { entries: Vec::new(), bytes: 0, clock: 0, generation: 0, hits: 0, shared: 0, namespace: None, verified: pkg::verified::Verified::new() }
    }

    /// Lets every kept image go (the caller's namespace was replaced, or
    /// its file service started again).
    pub fn clear(&mut self) {
        for image in self.entries.drain(..) {
            let _ = crate::close(image.memory);
        }
        for handle in self.verified.clear() {
            let _ = crate::close(handle);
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

    /// How many starts were served from a kept image.
    pub fn hits(&self) -> u64 {
        self.hits
    }

    /// How many starts were given the file service's image
    /// (k212-shared-images-1).
    pub fn shared(&self) -> u64 {
        self.shared
    }

    /// How many starts of a package's program were handed an image kept
    /// as checked (spawn-fast-1), and how many such images are kept.
    pub fn signed_hits(&self) -> (u64, usize) {
        (self.verified.hits(), self.verified.held().0)
    }

    /// A new handle to the image of `path`, a package's program, kept
    /// because it hashed to `digest` - the SHA-256 /system says its
    /// package signs for it now (`taaj::signed::grants_of`, asked just
    /// before) - made at `priority` (`priority`, asked before too), and
    /// its size. None if none is; one kept for `path` under another
    /// digest or priority is let go: the file changed.
    ///
    /// The object is sealed, so its bytes are the ones that were hashed
    /// for as long as it lives (J58): handed out, it needs no hash again
    /// (`taaj::signed::package_names`). A handle table full: None, and
    /// the file is read and hashed as before.
    pub fn signed_lookup(&mut self, path: &str, digest: &[u8; 32], priority: Option<u64>) -> Option<(Handle, u64)> {
        match self.verified.lookup(path, digest, priority) {
            pkg::verified::Lookup::Hit(handle, size) => crate::duplicate(handle, GIVEN).ok().map(|given| (given, size)),
            pkg::verified::Lookup::Miss { stale } => {
                if let Some(handle) = stale {
                    let _ = crate::close(handle);
                }
                None
            }
        }
    }

    /// Keeps a copy of `memory` - read here (never the file service's:
    /// `image_with`'s "Not kept here"), sealed, and just found by
    /// `taaj::signed::package_with` to hash to `digest` over `size` bytes
    /// - for `path`, made at `priority`, if it may be (`pkg::verified`'s
    /// bounds; `room` as `keep`'s). `memory` stays the caller's either
    /// way.
    pub fn signed_keep(&mut self, path: &str, digest: [u8; 32], size: u64, priority: Option<u64>, memory: Handle, room: u64) {
        // What the images kept by path hold already is taken off both
        // bounds: the two together stay within TOTAL and the eighth. An
        // image both keep (read here from a TaajFS volume) is counted in
        // each - one object, so the bound is tighter than it need be,
        // never looser.
        let room = room.saturating_sub(self.bytes.saturating_mul(8)).min(TOTAL.saturating_sub(self.bytes).saturating_mul(8));
        let Ok(copy) = crate::duplicate(memory, GIVEN) else { return };
        let (kept, gone) = self.verified.keep(path, digest, size, priority, copy, room);
        for handle in gone {
            let _ = crate::close(handle);
        }
        if !kept {
            let _ = crate::close(copy);
        }
    }

    /// Whether an image of `path` is kept, of whatever version: only then
    /// is the rest of its key (the volume, SPACE) worth asking for.
    fn has(&self, path: &str) -> bool {
        self.entries.iter().any(|image| image.path == path)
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
        let given = crate::duplicate(self.entries[at].memory, GIVEN).ok();
        self.hits += u64::from(given.is_some());
        given
    }

    /// Keeps `memory` (just read and sealed) for `path` at `version`, if
    /// it may be kept: the handle to hand out, a new one to the same
    /// object - or `memory` itself, if it is not kept.
    /// `room`: what the spawner has left under its memory limit, with
    /// this object already counted.
    fn keep(&mut self, path: &str, version: Version, memory: Handle, generation: u64, room: u64) -> Handle {
        if generation != self.generation || !version.keepable() || version.size > room / 8 {
            return memory;
        }
        let Ok(given) = crate::duplicate(memory, GIVEN) else {
            return memory;
        };
        if let Some(at) = self.entries.iter().position(|image| image.path == path) {
            self.forget(at);
        }
        // Less what the checked programs hold (spawn-fast-1): the two
        // together stay within TOTAL and the eighth.
        let most = TOTAL.min(room / 8).saturating_sub(self.verified.held().1);
        if version.size > most {
            let _ = crate::close(given);
            return memory;
        }
        while !self.entries.is_empty() && (self.entries.len() >= ENTRIES || self.bytes + version.size > most) {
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
///
/// The file service's own image of the file is asked for first
/// (`image_with`, k212-shared-images-1).
pub fn image(cache: &Mutex<Images>, files: &Files, path: &str) -> Result<(Handle, u64), ImageError> {
    image_with(cache, files, path, true)
}

/// The most MAPs one image is asked for in (k212-images-2): a file past
/// one MAP (protocol::MAP_MAX, 4 MiB) is asked for in pieces, each a copy
/// the service keeps of its own, and composed into one image. Four: 16
/// MiB, as much as the service keeps of copies at once
/// (mapcache::CACHE_MAX) - a bigger file would only push out every other
/// copy it keeps, and be read again next time all the same.
const SHARED_PIECES: u64 = 4;
/// The most a file may be to be asked of the file service, one byte
/// more than the file asked for (below).
const SHARED_MAX: u64 = SHARED_PIECES * fileserver::protocol::MAP_MAX - 1;

/// `image`, asking the file service for the image it keeps of the file
/// (k212-shared-images-1) only if `shared` - libc's `posix_spawn` asks
/// without it when the new program's environment says
/// TAAJ_SPAWN_SHARED=0, to measure what a start costs without it.
///
/// **The order.** STAT, as before (the size is needed, and a directory
/// is not started). Then this spawner's own kept image, if it keeps one
/// of this path (only then is SPACE asked, for the volume in its key).
/// Then the file service's: MAP of the whole file (J79) - one request,
/// answered from the copy the service keeps for everyone who asks for
/// the same bytes of the same unchanged file, or made now and kept. The
/// service forgets its copy at any write, rename or removal of the file
/// or a directory it is in, and keys it by change stamp and size too;
/// it checks the asker as for a READ_INTO of the same name, on the same
/// channel (its view, its private root): an image is only ever given to
/// one who could have read the file. Last, the file read here, as
/// before - and kept here, if it may be: where the service keeps no
/// images (NotPermitted: the memory store, ext4, FAT), holds all it may
/// (Busy), or the file is past SHARED_MAX (16 MiB, in four MAPs:
/// k212-images-2).
///
/// **Made this spawner's own.** The kernel gives a program its image's
/// maker's priority and memory limit (ipc.rs, `spawn_from`): the
/// service's image would give every program the file service's. So the
/// image is composed (MEMORY_COMPOSE, one piece: the whole object), and
/// the composed object - its pages the service's, shared, not copied -
/// is made by this spawner, at its priority now, under its limit, and
/// sealed, with the service's handle's rights less WRITE (READ,
/// DUPLICATE, TRANSFER). Nothing is charged to the spawner for it: the
/// pages are the service's, counted against it while any program runs
/// from them, within its MAP budget (fileserver::mapcache, MAP_BUDGET
/// and PROGRAM_BUDGET).
///
/// **Not kept here.** An image from the service is not put in `cache`:
/// the service keeps it already, for everyone, and a spawner's cache
/// holding it would hold the service's budget for as long as the
/// spawner lives - a busy shell could fill it, and every other spawner
/// would then be answered Busy.
pub fn image_with(cache: &Mutex<Images>, files: &Files, path: &str, shared: bool) -> Result<(Handle, u64), ImageError> {
    image_from(cache, files, path, shared).map(|(memory, size, _)| (memory, size))
}

/// `image_with`, saying too whether the image is the file service's
/// (true) - a composition of its pages, never kept by a spawner (above)
/// - rather than kept or read here (false).
pub fn image_from(cache: &Mutex<Images>, files: &Files, path: &str, shared: bool) -> Result<(Handle, u64, bool), ImageError> {
    let (kind, size, stamp, time) = files.stat_timed(path).map_err(ImageError::Stat)?;
    if kind != Kind::File {
        return Err(ImageError::NotFile);
    }
    if size == 0 || size > abi::PROGRAM_IMAGE_MAX {
        return Err(ImageError::Size(size));
    }
    // Kept only on TaajFS (above): asked only of a file that could be.
    let volume = || if stamp != 0 && size <= ENTRY_MAX { files.space(path).ok().and_then(|space| space.volume_id) } else { None };
    let mut asked = None;
    let version = |volume: Option<_>| Version { size, stamp, time, priority: priority(), volume };
    // This spawner's own, if it keeps one of this path.
    if cache.lock().has(path) {
        let known = version(volume());
        asked = Some(known);
        if let Some(memory) = cache.lock().lookup(path, known) {
            return Ok((memory, size, false));
        }
    }
    // The file service's, paged (J29 part 2): a file past one MAP, in one
    // MAP_PAGED - none of it read now, each page when the program first
    // touches it. Refused (a store that cannot keep a file's old bytes,
    // an older service): in pieces, or read here, as before.
    if shared && size > fileserver::protocol::PAGED_MIN {
        match paged_image(files, path, size) {
            Ok(memory) => {
                cache.lock().shared += 1;
                return Ok((memory, size, true));
            }
            Err(Shared::Changed(got)) => return Err(ImageError::Read(Ok(got))),
            Err(Shared::Unreachable(error)) => return Err(ImageError::Read(Err(error))),
            Err(Shared::NotGiven) => {}
        }
    }
    // The file service's.
    if shared && size <= SHARED_MAX {
        match shared_image(files, path, size, stamp) {
            Ok(memory) => {
                cache.lock().shared += 1;
                return Ok((memory, size, true));
            }
            // Another size than STAT's: the file changed meanwhile. Said
            // as a read that brought another size is.
            Err(Shared::Changed(got)) => return Err(ImageError::Read(Ok(got))),
            // The service ended or is not answering: a read would wait
            // as long again for the same.
            Err(Shared::Unreachable(error)) => return Err(ImageError::Read(Err(error))),
            // Not offered, refused, or not made this spawner's: read here.
            Err(Shared::NotGiven) => {}
        }
    }
    let version = match asked {
        Some(version) => version,
        None => version(volume()),
    };
    let generation = cache.lock().generation;
    read_image(cache, files, path, version, generation).map(|(memory, size)| (memory, size, false))
}

/// Why the file service's image was not had.
enum Shared {
    /// The file is now this many bytes, not STAT's.
    Changed(u64),
    /// The service did not answer (ended, or not in its patience).
    Unreachable(FileError),
    /// Refused - the service keeps no images (NotPermitted), holds all it
    /// may (Busy), the file is too big for one (TooBig), or anything else
    /// it says no to - or it could not be made this spawner's: the file
    /// is read here instead.
    NotGiven,
}

/// The file service's image of the whole file (protocol::MAP, with
/// MAP_PROGRAM: room of its own in the service, k212-images-2), made this
/// spawner's own (MEMORY_COMPOSE: `image_with` says why). A file past one
/// MAP is asked for in pieces (`mapcache::pieces`), composed in order
/// into one object - only of a file with a change stamp, which is looked
/// at again after the last piece: the same, and nothing changed the file
/// between the pieces (the service forgets a copy at a change before it
/// answers the next MAP, and keys its copies by stamp), so all are of one
/// version. A stamp changed: read here, as for any refusal.
fn shared_image(files: &Files, path: &str, size: u64, stamp: u64) -> Result<Handle, Shared> {
    // One byte more than the file: a file grown since the STAT then
    // answers more bytes than `size`, not exactly `size` - its first
    // bytes would be a program that never was. (A file the same size, its
    // bytes changed, is a whole file, the newer: as a read would give.)
    let pieces = fileserver::mapcache::pieces(size, fileserver::protocol::MAP_MAX, SHARED_PIECES).ok_or(Shared::NotGiven)?;
    let mut theirs: [(Handle, u64, u64); SHARED_PIECES as usize] = [(0, 0, 0); SHARED_PIECES as usize];
    let mut count = 0;
    let mut more = false;
    let close = |theirs: &[(Handle, u64, u64)]| {
        for &(object, _, _) in theirs {
            let _ = crate::close(object);
        }
    };
    for piece in pieces {
        if piece.offset > 0 && stamp == 0 {
            close(&theirs[..count]);
            return Err(Shared::NotGiven);
        }
        more |= piece.offset > 0;
        let (object, got) = files.map(path, piece.offset, piece.length, fileserver::protocol::MAP_PROGRAM).map_err(|error| {
            close(&theirs[..count]);
            match error {
                FileError::Unreachable(_) => Shared::Unreachable(error),
                _ => Shared::NotGiven,
            }
        })?;
        if got != piece.file_bytes {
            let _ = crate::close(object);
            close(&theirs[..count]);
            return Err(Shared::Changed(piece.offset + got));
        }
        // The one byte more alone: zeros past the end, not composed.
        if piece.file_bytes == 0 {
            let _ = crate::close(object);
            continue;
        }
        match crate::memory_size(object) {
            Ok(bytes) => theirs[count] = (object, 0, bytes / crate::page_size()),
            Err(_) => {
                let _ = crate::close(object);
                close(&theirs[..count]);
                return Err(Shared::NotGiven);
            }
        }
        count += 1;
    }
    // In pieces: still the version the first STAT saw.
    if more && !files.stat_timed(path).is_ok_and(|(kind, now, again, _)| kind == Kind::File && now == size && again == stamp) {
        close(&theirs[..count]);
        return Err(Shared::NotGiven);
    }
    let mine = crate::memory_compose(&theirs[..count]);
    // The composed object holds the service's pages itself.
    close(&theirs[..count]);
    mine.map_err(|_| Shared::NotGiven)
}

/// The file service's paged image of the whole file (protocol::MAP with
/// MAP_PROGRAM and MAP_PAGED, J29 part 2): a clean paged object of the
/// file as it is now - its pages read by the service as the program
/// touches them, and the file's old bytes kept for it if the file is
/// written meanwhile - made this spawner's own as `shared_image`'s are
/// (MEMORY_COMPOSE of the whole object: an alias, the spawner its maker).
/// One byte more than the file is asked for, as there: a file grown
/// since the STAT answers more bytes than `size`.
fn paged_image(files: &Files, path: &str, size: u64) -> Result<Handle, Shared> {
    let flags = fileserver::protocol::MAP_PROGRAM | fileserver::protocol::MAP_PAGED;
    let (object, got) = files.map(path, 0, size + 1, flags).map_err(|error| match error {
        FileError::Unreachable(_) => Shared::Unreachable(error),
        _ => Shared::NotGiven,
    })?;
    if got != size {
        let _ = crate::close(object);
        return Err(Shared::Changed(got));
    }
    let mine = crate::memory_size(object).and_then(|bytes| crate::memory_compose(&[(object, 0, bytes / crate::page_size())]));
    let _ = crate::close(object);
    mine.map_err(|_| Shared::NotGiven)
}

/// The file read here into a new object of this spawner's, sealed, and
/// kept in `cache` if it may be (images-1).
fn read_image(cache: &Mutex<Images>, files: &Files, path: &str, version: Version, generation: u64) -> Result<(Handle, u64), ImageError> {
    let size = version.size;
    // No memory for it: the kept images are this spawner's too - let go,
    // and asked once more.
    let memory = match crate::memory_create(size) {
        Ok(memory) => memory,
        Err(_) => {
            cache.lock().clear();
            crate::memory_create(size).map_err(|_| ImageError::Memory)?
        }
    };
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
    let room = crate::memory_limit(0).saturating_sub(crate::memory_used());
    Ok((cache.lock().keep(path, version, memory, generation, room), size))
}
