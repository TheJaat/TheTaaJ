//! Files: the client side of the file service's protocol.
//!
//! A program that was given a channel to the `fs` service makes a
//! `Files` from it. Each call is one or more request-reply exchanges:
//! a request goes out on the shared request channel together with one
//! end of a fresh channel, and the reply comes back on the other end -
//! so replies cannot get mixed up between clients, and if the service
//! dies before answering, its end of the reply channel dies with it and
//! the wait ends in PeerClosed instead of lasting forever. And if the
//! service is alive but never answers - stuck - the wait ends anyway,
//! after `patience` ticks, in TimedOut: a client is not obliged to hang
//! because its server did.
//!
//! Files bigger than one message are read and written a message's worth
//! at a time.
//!
//! The service takes one kind of name: a path from the root,
//! "docs/notes/today". It remembers nothing about its clients, so "the
//! directory I am in" is not something it could hold. A `Files` holds
//! it instead: the directory the program was started in. Every name
//! given to the calls below is resolved against it here, on the
//! client's side (fileserver::path) - "today", "../plan", "/welcome" -
//! and what goes out in the request is always the whole path.
//!
//! An open file (`File`, from `Files::open`) is a channel of its own to
//! the service, which knows which file it is: its requests carry no
//! name, and it stays the same file when the file is renamed, or even
//! removed (fileserver's `nodes`). Its handle can be handed to another
//! program, which then has that one file - and no other.
//!
//! Since that channel is this program's alone, a request on it is
//! answered on it, where the service says it may (j115-13): no answer
//! channel is made, and the request and its wait are one system call.
//! `fileserver::here` says what keeps that safe - one exchange at a
//! time, no late answer taken for the next, never once the handle has
//! been handed on; anything else goes the old way.
//!
//! A `Files` is also the program's **namespace** (J62): directories
//! mounted at paths of its own (`mounted`). A name under a mount goes
//! to that directory's channel, with the rest of the path; the deepest
//! mount wins, and anything under none goes to the service's root. The
//! service never sees the program's paths, only names inside the
//! directory it was given, so ".." is worked out here, in the namespace
//! - it can go up past a mount, and back down somewhere else - and a
//! rename between two mounts is refused here (CrossMount, C's EXDEV),
//! as Unix refuses one between two file systems. A program hands its
//! mounts down to the programs it starts (libc's posix_spawn), so a
//! namespace is the parent's to give. No kernel is involved: a mount is
//! a handle and a path, in the program's own memory.
//!
//! Every request and reply here is a `MessageBuffer` (K295,
//! files-heap-1): 16 KiB on the heap, from a few kept spares, not on the
//! stack. On the stack, one call's frames held two or three of them, and
//! threads with small stacks ran past their ends (message_buffer.rs).

use alloc::string::String;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};

pub use fileserver::path;
pub use fileserver::protocol::{flock, lock, open, Kind, Space, Status, COMPONENT_MAX, MAP_ALIGN, MAP_MAX, MAP_PAGED, MAP_SHARE, MAP_SHARE_WRITE, NAME_MAX, PAGED_MAX, PATH_ROOM, SPACE_READ_ONLY};
/// /shm's flags and names (J59), for `Files::shm_open`.
pub use fileserver::protocol::{shm_name_ok, SHM_CREATE, SHM_EXCLUSIVE, SHM_SIZE_MAX, SHM_WRITE};
pub use fileserver::protocol::{SOCK_CONNECTION, SOCK_CONNECTION_BYTES, SOCK_TYPE_SEQPACKET, SOCK_TYPE_STREAM};
use fileserver::here::Line;
use fileserver::protocol::{self, Request, MESSAGE_MAX};

use crate::message_buffer::MessageBuffer;
use crate::sync::Mutex;
use crate::{CallReplyError, Error, Handle};

/// What `Files::shm_open` answers (J59).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShmOpened {
    /// Its size: 0 until sized.
    pub size: u64,
    /// Its permission bits.
    pub mode: u32,
    /// Which object of that name: never given twice while the file
    /// service runs (the Described's stamp).
    pub id: u64,
    /// The object, once it has a size.
    pub object: Option<Handle>,
}

/// Most symbolic links one path is followed through (J77): past it,
/// Link is the answer - ELOOP.
pub const LINKS_MAX: usize = 8;

/// How many WRITE_FROMs (a megabyte each) one write sends before it
/// takes their answers (cp-big-1). The file service serves the requests
/// already waiting as one group, one commit (J71): sent one at a time,
/// each waiting for its answer, they were a commit each. (Since
/// write-batch-1 a write is answered before its commit, held with the
/// writes around it; `File::sync` waits for the disk.) Well under what a channel
/// queues (CHANNEL_QUEUE_MAX, 32) and the service groups (32).
pub const WRITES_IN_FLIGHT: usize = 8;

/// Attribute types, and what a value of each may be (J111): TaajFS's.
/// (ATTRIBUTE_VALUE_MAX is what TaajFS keeps, 64 KiB less a byte;
/// ATTRIBUTE_SENT_MAX what a request carries - taajfs-attrs-2.)
pub use taajfs::format::{attribute_type, valid_attribute_value, ATTRIBUTE_VALUE_MAX};
pub use fileserver::protocol::ATTRIBUTE_SENT_MAX;

/// One attribute of a file, as ATTRS lists it (J111).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeInfo {
    pub name: String,
    /// Four letters, as taajfs::format::attribute_type.
    pub kind: u32,
    pub size: usize,
}

fn attribute_infos(payload: &[u8]) -> Vec<AttributeInfo> {
    protocol::attribute_entries(payload).map(|(name, kind, size)| AttributeInfo { name: String::from(name), kind, size }).collect()
}

/// An ATTR_READ answer: the type and the value.
fn typed_value(payload: &[u8]) -> Result<(u32, Vec<u8>), FileError> {
    let kind = payload.get(..4).ok_or(FileError::Refused(Status::BadRequest))?;
    Ok((u32::from_le_bytes(kind.try_into().expect("4 bytes")), payload[4..].to_vec()))
}

/// Everything STAT says of a file, a directory or a symbolic link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    pub kind: Kind,
    pub size: u64,
    pub stamp: u64,
    /// When its contents last changed, nanoseconds since 1970; 0 if not
    /// known.
    pub modified: u64,
    pub meta: protocol::FileMeta,
    /// Which file it is on its service's volume (protocol::file,
    /// k264-3): the same for each of its names; 0 where the path that
    /// reached it says which (`Files::metadata_reached`).
    pub file: u64,
}

impl Metadata {
    fn of(payload: &[u8]) -> Result<Metadata, FileError> {
        let (kind, size) = protocol::stat(payload).ok_or(FileError::Refused(Status::BadRequest))?;
        Ok(Metadata {
            kind,
            size,
            stamp: protocol::stamp(payload),
            modified: protocol::time(payload),
            meta: protocol::meta(payload),
            file: protocol::file(payload),
        })
    }
}

/// Why a file operation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileError {
    /// The service answered: no.
    Refused(Status),
    /// It could not be asked, or did not answer.
    Unreachable(Error),
}

impl FileError {
    pub fn describe(self) -> &'static str {
        match self {
            FileError::Refused(status) => status.describe(),
            // Also what is left of a stream after the service was started
            // again: open files and watches are taken back (K146), streams
            // are not.
            FileError::Unreachable(Error::PeerClosed) => "the file service stopped before answering - if it was started again, open the file again",
            FileError::Unreachable(Error::TimedOut) => "the file service is not answering",
            FileError::Unreachable(_) => "the file service cannot be reached",
        }
    }
}

/// No `Drop`, on purpose: `start` wraps the process's kept file-service
/// handle (`start::kept`) in a `Files` for each start, and a Drop that
/// closed `requests` would close the kept handle at the end of every
/// start (TheJat-WSL's review of spawn-10, mail 290). Give it one only
/// with a way to say the handle is borrowed.
pub struct Files {
    requests: Handle,
    /// Ticks to wait for each answer.
    patience: u64,
    /// Where names that do not start with '/' start from: a resolved
    /// path from the root, "" for the root itself.
    directory: String,
    /// This program's namespace (J62): directories mounted at paths of
    /// its own. A name under one goes to that directory's channel, with
    /// the rest of the path; any other name goes to `requests`.
    mounts: Vec<Mount>,
    /// The memory objects a read of a file past one message goes on
    /// through (j115-10), kept from one such read to the next: one for
    /// each service channel a read went to (`requests`, a mount's), made
    /// at its first such read, KEPT_FIRST bytes then, grown up to
    /// KEPT_MAX by a read that fills it. One per channel because each
    /// READ_INTO_AT lends the service a duplicate it could keep: a
    /// service may then see, or write into, only the bytes of files it
    /// serves itself - never another's (the root disk's, through a window
    /// lent before to /mnt's service). The channels are this `Files`'s
    /// own for as long as it lives (`requests`, and its mounts' open
    /// directories), so a handle names one service here. Each `Files`
    /// has its own: those made from this one (`moved_to`, `mounted`)
    /// start without.
    windows: Mutex<Vec<(Handle, ReadWindow)>>,
    /// A directory seen at a path, as a mount is, whose channel this
    /// `Files` does not own (`beside`): libc's *at calls' directory
    /// descriptor, held open by the descriptor while this lives. Never
    /// closed here, never handed down (`mounts`).
    borrowed: Option<(String, Handle)>,
    /// Only `requests`' directory is there (`confined`): a symbolic link
    /// leading out of it is refused, not followed.
    confined: bool,
    /// A service refused open::HERE (j115-13): one from before it, which
    /// cannot answer in place. Files are opened without it from then on,
    /// rather than asking twice each time.
    no_here: AtomicBool,
    /// A channel of this program's own to the directory `requests` is,
    /// for path requests answered in place (`PrivateRoot`, j115-13).
    /// Shared by every `Files` made from this one with the same
    /// `requests` (`moved_to`, `mounted`, `beside`...): closed with the
    /// last of them.
    root: Arc<PrivateRoot>,
    /// This program's own twin of `requests` for named sockets' requests
    /// (unix-named-2's reviews): the file service counts a bind's port
    /// against the client of the channel it came on, and `requests` - a
    /// root's - is every program's that was given it. A bind or connect
    /// whose way is `requests` goes on a twin (open::SOCKETS), never on
    /// `requests` itself (`socket_exchange`). The lock is only ever
    /// tried, and held for no system call and no wait: a thread that
    /// finds it held - another thread, or itself in a signal handler -
    /// opens a twin of its own for the one request. Kept as an `Arc` so
    /// a twin replaced is closed only once no thread asks on it any
    /// more. Shared as `root` is, with whether the service took
    /// open::SOCKETS (`SocketTwin`).
    socket_twin: Arc<SocketTwin>,
    /// The channels whose service answered a MAP NotPermitted - it keeps
    /// no copies: the memory store, ext4, FAT, packages - and until when
    /// (`monotonic_ns`) that is believed (`map`, k212-images-2): a start
    /// from there then reads its file without a refused round trip
    /// first. For MAPS_REFUSED_FOR only, since /mnt's service may later
    /// stand for a volume that keeps them, and a handle closed may be
    /// another channel later; at most MAPS_REFUSED_MAX are kept. Each
    /// `Files` has its own, as `windows`.
    maps_refused: Mutex<Vec<(Handle, u64)>>,
    /// The channels whose service is from before REMOVE_KIND - it
    /// refused one (fs-small-1) - and until when (`monotonic_ns`) that is
    /// believed: unlink and rmdir there look and then remove, as before,
    /// without a refused round trip first. For KIND_REFUSED_FOR only, as
    /// the service may be started again from a newer build; at most
    /// KIND_REFUSED_MAX. A handle closed and given to another channel
    /// later only costs that channel the slower way. Only tried, never
    /// waited for: unlink is called from signal handlers, and a handler
    /// that found it held by the thread it stopped would wait forever
    /// (a held one: not known, asked as REMOVE_KIND; not kept). Shared by
    /// the `Files` moved from this one, as `root` is (libc's *at calls
    /// make one each call, `beside`).
    kind_refused: Arc<Mutex<Vec<(Handle, u64)>>>,
}

/// How long a refused MAP is remembered for its channel (`Files::map`).
const MAPS_REFUSED_FOR: u64 = 10_000_000_000;
/// The most channels remembered at once: the oldest goes first.
const MAPS_REFUSED_MAX: usize = 8;
/// How long a REMOVE_KIND refused is remembered for its channel
/// (`Files::remove_kind`).
const KIND_REFUSED_FOR: u64 = 10_000_000_000;
/// How many channels `kind_refused` keeps: the oldest goes first.
const KIND_REFUSED_MAX: usize = 8;

/// Path requests made the old way on `requests` before a private root
/// is opened (j115-13): a `Files` made for one or two requests - libc's
/// for one *at call, a program's for one look - would pay an OPEN and a
/// close more than it saves.
const PRIVATE_ROOT_AFTER: u32 = 3;

/// Not opened yet; being opened (by one thread); open; never (the
/// service refused it, or it failed - not asked again).
const ROOT_NOT_YET: u8 = 0;
const ROOT_OPENING: u8 = 1;
const ROOT_OPEN: u8 = 2;
const ROOT_NEVER: u8 = 3;

/// A `Files`' private root (j115-13): a twin of the directory its
/// `requests` channel is (OPEN of "" with open::TWIN), the same in every
/// way - path, what it allows, the user's view - made by the service
/// for this program alone, so that path requests on it can be answered
/// in place: the root's own channel is shared by every program the
/// registry gave it to, and never answers so. Opened once, by the first
/// thread to find it not opened yet past PRIVATE_ROOT_AFTER requests;
/// any failure - a service from before, the open files' table full
/// (Busy), a timeout - and the `Files` goes on with `requests` for good.
struct PrivateRoot {
    state: AtomicU8,
    asked: AtomicU32,
    /// Written once, by the thread that moved `state` from NOT_YET to
    /// OPENING, before it says OPEN (Release); read only after OPEN is
    /// seen (Acquire); never written again until dropped.
    file: UnsafeCell<Option<File>>,
    /// Answers kept to STATs asked on it (j115-rest-1).
    kept: Kept,
    /// Its service refused open::FIRST (one from before fs-meta-1):
    /// files are opened on it without the flag from then on.
    no_first: AtomicBool,
}

// SAFETY: `file` is written by one thread only, before `state` says
// OPEN with Release ordering, and only read - shared - after a load of
// OPEN with Acquire; a `File` itself is Sync (its `Line` is atomics).
unsafe impl Sync for PrivateRoot {}

impl PrivateRoot {
    fn new() -> Arc<PrivateRoot> {
        Arc::new(PrivateRoot { state: AtomicU8::new(ROOT_NOT_YET), asked: AtomicU32::new(0), file: UnsafeCell::new(None), kept: Kept::new(), no_first: AtomicBool::new(false) })
    }

    /// The private root, if it is open - opened now if its time has
    /// come and no other thread is opening it (that one's caller, and
    /// this one, go on with `requests` meanwhile).
    fn get(&self, requests: Handle, patience: u64) -> Option<&File> {
        match self.state.load(Ordering::Acquire) {
            ROOT_OPEN => {
                // SAFETY: OPEN seen with Acquire: written before, never again.
                let file = unsafe { (*self.file.get()).as_ref() }?;
                // Answered in place, a call at a time: between requests
                // nothing waits on the twin - ready means the service
                // that made it has ended (or a late answer came). An fs
                // started again serves the root's channel (init's hold),
                // never the old twin: kept, every path request went to a
                // closed channel, and the shell found no program again
                // (boot64-test, the review of j115-13). Retired for good
                // then - not closed: another thread may be asking on it
                // now; it goes with the `Files` - and `requests` used.
                // (A twin is an open node like any other, kept in the
                // hold and served again by the next fs. The twins found
                // closed were ones the next fs's take-back let go - its
                // new keys overwrote old ones not yet taken - fixed
                // there, `ids_past` in serve.rs. This stays for a twin
                // that is really gone.)
                if !matches!(crate::poll(&[file.channel]), Ok(None)) {
                    let _ = self.state.compare_exchange(ROOT_OPEN, ROOT_NEVER, Ordering::AcqRel, Ordering::Relaxed);
                    return None;
                }
                return Some(file);
            }
            ROOT_NOT_YET => {}
            _ => return None,
        }
        if self.asked.fetch_add(1, Ordering::Relaxed) < PRIVATE_ROOT_AFTER {
            return None;
        }
        if self.state.compare_exchange(ROOT_NOT_YET, ROOT_OPENING, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return None;
        }
        let Ok(file) = open_twin(requests, patience, 0) else {
            self.state.store(ROOT_NEVER, Ordering::Release);
            return None;
        };
        // SAFETY: this thread alone moved the state to OPENING; nobody
        // reads `file` until OPEN is stored, below.
        unsafe { *self.file.get() = Some(file) };
        self.state.store(ROOT_OPEN, Ordering::Release);
        // SAFETY: as above, written and published by this thread.
        unsafe { (*self.file.get()).as_ref() }
    }
}

/// Answers kept to STATs (J115, j115-rest-1): a lookup asked again on a
/// private root answered from what was kept, with no message, as long
/// as the service's table of changes (`fileserver::changes`, asked once
/// by CHANGES) says nothing it depends on changed since. A lookup was a
/// round trip of 12-15 us under KVM, against Linux's 1.5 from its dentry
/// cache.
///
/// What is kept: an answer Ok of a directory or of a file with one name
/// (a change through a file's other name marks that name only), and
/// NotFound - each tagged with the table's count read before it was
/// asked (`Table::seq`), and from an OPEN's answer, which is the file's
/// STAT, as `fileserver::changes` says. Never kept: any other answer
/// (Link among them), anything asked on another channel. And from a
/// file's WRITE, whose answer is its STAT after it (fs-meta-1,
/// `Opened::write`). At most `fileserver::changes::ANSWERS`, in sets by
/// the path's hash; a new one takes the place of the set's oldest
/// (`fileserver::changes::Answers`, tested there with the OPEN's tag,
/// `open_tag`, and the WRITE's, `write_tag`).
///
/// The table is mapped once, read-only (the service's 512 KiB), and
/// unmapped with the private root (the last clone of the `Files`).
///
/// Only on 64-bit machines: the table's numbers are 64-bit atomics,
/// which a 32-bit one reads with a write (i686's cmpxchg8b - a fault on
/// a page mapped to read) or behind a lock of its own process (RV32),
/// which the service does not take.
///
/// The answers' lock is only tried: a STAT from a signal handler that
/// came while its thread held it is asked, not waited for.
struct Kept {
    state: AtomicU8,
    /// Written once, by the thread that moved `state` to ASKING, before
    /// it says OPEN (Release); read only after OPEN is seen (Acquire).
    table: UnsafeCell<Option<fileserver::changes::Table>>,
    /// Where the table is mapped, written with it: unmapped on drop.
    mapped: UnsafeCell<Option<*mut u8>>,
    answers: Mutex<fileserver::changes::Answers>,
}

const KEPT_NOT_YET: u8 = 0;
const KEPT_ASKING: u8 = 1;
const KEPT_OPEN: u8 = 2;
const KEPT_NEVER: u8 = 3;

// SAFETY: `table` is written by one thread only, before `state` says OPEN
// with Release, and only read after a load of OPEN with Acquire; a
// `Table` is Sync (atomics into a mapping that is never unmapped).
unsafe impl Sync for Kept {}
// SAFETY: `mapped` is an address only, unmapped once, by the thread that
// drops the last owner.
unsafe impl Send for Kept {}

impl Kept {
    fn new() -> Kept {
        Kept { state: AtomicU8::new(KEPT_NOT_YET), table: UnsafeCell::new(None), mapped: UnsafeCell::new(None), answers: Mutex::new(fileserver::changes::Answers::new()) }
    }

    /// The service's table, asked for on the private root `root` the
    /// first time (by one thread; the others keep nothing meanwhile).
    /// None if the service has none to give (a service from before, a
    /// view's root, tmp or dev): asked once only.
    fn table(&self, root: &File, patience: u64) -> Option<fileserver::changes::Table> {
        match self.state.load(Ordering::Acquire) {
            // SAFETY: OPEN seen with Acquire: written before, never again.
            KEPT_OPEN => return unsafe { *self.table.get() },
            KEPT_NOT_YET => {}
            _ => return None,
        }
        if cfg!(not(target_pointer_width = "64")) {
            return None;
        }
        if self.state.compare_exchange(KEPT_NOT_YET, KEPT_ASKING, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return None;
        }
        let asked = Self::ask(root, patience);
        let table = asked.map(|(table, _)| table);
        // SAFETY: this thread alone moved the state to ASKING; nobody
        // reads `table` or `mapped` until OPEN or NEVER is stored.
        unsafe {
            *self.table.get() = table;
            *self.mapped.get() = asked.map(|(_, at)| at);
        }
        self.state.store(if table.is_some() { KEPT_OPEN } else { KEPT_NEVER }, Ordering::Release);
        table
    }

    fn ask(root: &File, patience: u64) -> Option<(fileserver::changes::Table, *mut u8)> {
        let mut reply = MessageBuffer::zeroed();
        let mut memory = [0 as Handle; 1];
        let (_, count) = exchange_for(root.way(), patience, Request::new(protocol::CHANGES, "", 0), &[], &mut reply, &mut memory).ok()?;
        if count != 1 {
            return None;
        }
        let memory = memory[0];
        let size = crate::memory_size(memory).ok();
        let at = size.and_then(|_| crate::memory_map(memory, false).ok());
        // The mapping stays without the handle.
        let _ = crate::close(memory);
        let at = at?;
        // SAFETY: mapped to read, `size` bytes, unmapped only with this
        // `Kept` (`Drop`) or here, if it is not a table.
        match usize::try_from(size?).ok().and_then(|size| unsafe { fileserver::changes::Table::reader(at, size) }) {
            Some(table) => Some((table, at)),
            None => {
                let _ = crate::memory_unmap(at);
                None
            }
        }
    }

    /// The answer kept for STAT of `path` with `number`, if it is still
    /// the answer: put in `reply` as the service would, and returned as
    /// `exchange` returns it.
    fn answer(&self, table: fileserver::changes::Table, path: &str, number: u64, reply: &mut [u8; MESSAGE_MAX]) -> Option<Result<usize, FileError>> {
        let answers = self.answers.try_lock()?;
        let (status, payload) = answers.answer(table, path, number)?;
        reply[0] = status as u8;
        reply[1..=payload.len()].copy_from_slice(payload);
        Some(match status {
            Status::Ok => Ok(payload.len()),
            status => Err(FileError::Refused(status)),
        })
    }

    /// `answered` (as `exchange` returned it, with `reply`) kept for STAT
    /// of `path` with `number`, tagged `tag` - if it is one to keep
    /// (`Answers::keep`).
    fn keep(&self, path: &str, number: u64, tag: u64, answered: &Result<usize, FileError>, reply: &[u8; MESSAGE_MAX]) {
        let (status, payload) = match answered {
            Ok(n) => (Status::Ok, &reply[1..=*n]),
            Err(FileError::Refused(status)) => (*status, &reply[1..1]),
            Err(_) => return,
        };
        if let Some(mut answers) = self.answers.try_lock() {
            answers.keep(path, number, tag, status, payload);
        }
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        // The last of its `Files` gone (the private root's `Arc`): nobody
        // reads the table now.
        if let Some(at) = self.mapped.get_mut().take() {
            let _ = crate::memory_unmap(at);
        }
    }
}

/// A twin of the directory `requests` is (open::TWIN, with open::HERE,
/// and `more`: open::SOCKETS or nothing), asked the old way on
/// `requests`: answered in place from then on. The refusal if the
/// service refuses it or does not answer.
fn open_twin(requests: Handle, patience: u64, more: u64) -> Result<File, FileError> {
    let (ours, theirs) = crate::channel_create().map_err(FileError::Unreachable)?;
    let mut reply = MessageBuffer::zeroed();
    match exchange(requests, patience, Request::new(protocol::OPEN, "", open::TWIN | open::HERE | more), &[theirs], &mut reply) {
        Ok(_) => Ok(File { channel: ours, kind: Kind::Directory, patience, line: Line::on(), opened: None, locked: AtomicBool::new(false) }),
        Err(error) => {
            let _ = crate::close(ours);
            Err(error)
        }
    }
}

/// `Files::socket_twin`: the twin kept for named sockets' requests, and
/// whether the service refused open::SOCKETS once (BadRequest: one from
/// before the flag) - asked with plain TWIN from then on.
struct SocketTwin {
    slot: Mutex<Option<Arc<File>>>,
    plain: AtomicBool,
}

/// Whether a path request `op` (with `number`) may go on the private
/// root (j115-13): every request about files that an open directory
/// answers exactly as the root does (`Nodes::twin`'s tests). Not the
/// ones the service treats the root's channel apart for - its admin
/// requests, user keys, scrub, trim, quotas, snapshots and clones, /shm,
/// STALL and CRASH, VIEW opens - nor locks, watches, live queries and
/// streams, which have no need of it.
fn private_root_takes(op: u8, number: u64) -> bool {
    match op {
        protocol::OPEN => number & (open::VIEW | open::TWIN) == 0,
        protocol::LIST
        | protocol::READ
        | protocol::WRITE
        | protocol::TRUNCATE
        | protocol::REMOVE
        | protocol::REMOVE_KIND
        | protocol::STAT
        | protocol::MKDIR
        | protocol::RENAME
        | protocol::READ_INTO
        | protocol::TOUCH
        | protocol::WRITE_FROM
        | protocol::CHMOD
        | protocol::CHOWN
        | protocol::UTIMES
        | protocol::SYMLINK
        | protocol::READLINK
        | protocol::LINK
        | protocol::MAP
        | protocol::ATTRS
        | protocol::ATTR_READ
        | protocol::ATTR_WRITE
        | protocol::ATTR_REMOVE
        | protocol::WRITE_WHOLE
        | protocol::READ_INTO_AT => true,
        // (A named socket's requests go on `socket_twin`, never here.)
        _ => false,
    }
}

/// A directory, seen at `at` in this program's namespace.
#[derive(Clone)]
pub struct Mount {
    /// Where: a resolved path from the root ("" is the root itself: the
    /// whole namespace is that directory).
    pub at: String,
    /// What: an open directory (`Files::open` with open::DIRECTORY),
    /// shared by every `Files` that has the mount - the channel closes
    /// when the last one lets it go.
    pub directory: Arc<File>,
}

/// What `whole` (a resolved path) is called under `at`: the rest of the
/// path, "" for `at` itself, or None if it is not under it.
fn under<'a>(at: &str, whole: &'a str) -> Option<&'a str> {
    if at.is_empty() {
        return Some(whole);
    }
    match whole.strip_prefix(at)? {
        "" => Some(""),
        rest => rest.strip_prefix('/'),
    }
}

/// Saving beside a file (fileserver::save, chooser-1): what it needs,
/// through the file service. A store that keeps no modes or attributes
/// (NotSupported) has nothing to keep, and is not an error.
impl fileserver::save::Beside for &Files {
    type Error = FileError;
    fn follow(&mut self, name: &str) -> Result<String, FileError> {
        Files::follow(self, name)
    }
    fn mode(&mut self, path: &str) -> Option<u32> {
        self.metadata(path, false).ok().filter(|m| m.kind == Kind::File).map(|m| m.meta.mode)
    }
    fn set_mode(&mut self, path: &str, mode: u32) -> Result<(), FileError> {
        Files::set_mode(self, path, mode & 0o7777).or_else(not_kept)
    }
    fn copy_attributes(&mut self, from: &str, to: &str) -> Result<(), FileError> {
        Files::copy_attributes(self, from, to).or_else(not_kept)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), FileError> {
        Files::rename(self, from, to)
    }
    fn remove(&mut self, path: &str) -> Result<(), FileError> {
        Files::remove(self, path)
    }
    fn is_directory(&mut self, path: &str) -> bool {
        self.metadata(path, false).is_ok_and(|m| m.kind == Kind::Directory)
    }
}

/// NotSupported: the store keeps none of it - nothing lost.
fn not_kept(error: FileError) -> Result<(), FileError> {
    match error {
        FileError::Refused(Status::NotSupported) => Ok(()),
        error => Err(error),
    }
}

impl Files {
    pub fn new(requests: Handle) -> Files {
        Files {
            requests,
            patience: crate::ANSWER_WAIT,
            directory: String::new(),
            mounts: Vec::new(),
            windows: Mutex::new(Vec::new()),
            borrowed: None,
            confined: false,
            no_here: AtomicBool::new(false),
            root: PrivateRoot::new(),
            socket_twin: Arc::new(SocketTwin { slot: Mutex::new(None), plain: AtomicBool::new(false) }),
            maps_refused: Mutex::new(Vec::new()),
            kind_refused: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// The files of `directory` alone - an open directory's channel, all
    /// a program was given (libc's *at calls with no namespace, k264-3):
    /// names from it, as `new`; a symbolic link met on the way whose
    /// target leads out of it - an absolute one, or one with more ".."
    /// than it is deep - is refused CrossMount (EXDEV, as Linux's openat2
    /// with RESOLVE_BENEATH says), not followed inside it. There is no
    /// root to follow it from, and taking the directory for the root
    /// (what `new` does) would hand the program a different file than
    /// the link names - "/etc/x" read as the directory's own etc/x -
    /// without a word.
    pub fn confined(requests: Handle) -> Files {
        Files { confined: true, ..Files::new(requests) }
    }

    /// The same namespace, with names taken from `at` and the open
    /// directory `channel` seen there - over whatever the namespace has
    /// at `at` - for as long as this lives: what libc's *at calls ask a
    /// directory descriptor's names on (k264-2). A name in the
    /// directory goes on `channel`, as on a `Files::new(channel)`, but a
    /// symbolic link met on the way is followed in the namespace, as a
    /// link met by any other name is: an absolute target ("/usr/lib")
    /// from the namespace's root, a relative one from the link's own
    /// directory, ".." in it up from `at`. On `Files::new(channel)` the
    /// directory was the root, so an absolute target was looked for
    /// inside it (os.fwalk saw a link to /tmp/x as a file, test_os).
    /// The namespace's own mounts under `at` are seen as anywhere else
    /// in it. `channel` is borrowed: the caller keeps it open while the
    /// result lives; it is neither closed nor handed down here.
    pub fn beside(&self, at: &str, channel: Handle) -> Files {
        let at = path::resolve("", at);
        Files { borrowed: Some((at.clone(), channel)), ..self.moved_to(&alloc::format!("/{at}")) }
    }

    /// The same, for someone in `directory`: names are taken from there.
    pub fn in_directory(requests: Handle, directory: &str) -> Files {
        Files { directory: path::resolve("", directory), ..Files::new(requests) }
    }

    /// The same, giving up on an answer after `ticks`.
    pub fn with_patience(requests: Handle, ticks: u64) -> Files {
        Files { patience: ticks, ..Files::new(requests) }
    }

    /// The same files - the same mounts, the same directory - giving up
    /// on each answer after `ticks` (k268-paths-1: the shell's look-ups
    /// while a line is typed, which must not hold the keys up for the
    /// usual ANSWER_WAIT if a service is slow).
    pub fn impatient(&self, ticks: u64) -> Files {
        Files { directory: self.directory.clone(), mounts: self.mounts.clone(), borrowed: self.borrowed.clone(), patience: ticks, confined: self.confined, ..Files::new(self.requests) }
    }

    /// The same files - the same mounts - with names taken from
    /// `directory` (a name, resolved from where names are taken now):
    /// chdir.
    pub fn moved_to(&self, directory: &str) -> Files {
        Files { directory: self.path(directory), mounts: self.mounts.clone(), patience: self.patience, confined: self.confined, root: Arc::clone(&self.root), socket_twin: Arc::clone(&self.socket_twin), kind_refused: Arc::clone(&self.kind_refused), ..Files::new(self.requests) }
    }

    /// The same, with `directory` - an open directory - seen at `at`
    /// from now on, in place of whatever was there: what is at `at` and
    /// under it before is out of sight until it is unmounted. NotDirectory
    /// if `directory` is a file.
    pub fn mounted(&self, at: &str, directory: File) -> Result<Files, FileError> {
        if directory.kind() != Kind::Directory {
            return Err(FileError::Refused(Status::NotDirectory));
        }
        let at = self.path(at);
        let mut mounts: Vec<Mount> = self.mounts.iter().filter(|mount| mount.at != at).cloned().collect();
        mounts.push(Mount { at, directory: Arc::new(directory) });
        Ok(Files { mounts, ..self.moved_to(".") })
    }

    /// The same, without the mount at `at`: what was there before is
    /// seen again. NotFound if nothing is mounted there.
    pub fn unmounted(&self, at: &str) -> Result<Files, FileError> {
        let at = self.path(at);
        if !self.mounts.iter().any(|mount| mount.at == at) {
            return Err(FileError::Refused(Status::NotFound));
        }
        let mounts = self.mounts.iter().filter(|mount| mount.at != at).cloned().collect();
        Ok(Files { mounts, ..self.moved_to(".") })
    }

    /// Whether its path requests go on a private root now (j115-13):
    /// for tests and measurements.
    pub fn has_private_root(&self) -> bool {
        self.root.state.load(Ordering::Acquire) == ROOT_OPEN
    }

    /// Opens its private root now (j115-13), not at the fourth path
    /// request. For a service that lives as long as the system and keeps
    /// one `Files`: PRIVATE_ROOT_AFTER spares a `Files` made for one or
    /// two requests an OPEN and a close, which such a service never is -
    /// it pays the one OPEN either way. Opened lazily, its twin came into
    /// being whenever the service's third request after its start did:
    /// auditd's at the second record, packages' at its second reading of
    /// the set - after boot64-test's first `ps`, which then counted one
    /// handle more in each, and one channel more, at the last
    /// (check-boot.sh's "left processes, threads or channels behind",
    /// m5-all-1). Opened here, at the start, it is there in both. Nothing
    /// if the root is open already, retired, or refused (the service is
    /// one from before j115-13, or its table is full): those `Files` go
    /// on as they would have.
    pub fn open_private_root(&self) {
        // Past the count, so `get` opens it at its next look - this one.
        self.root.asked.fetch_max(PRIVATE_ROOT_AFTER, Ordering::Relaxed);
        let _ = self.root.get(self.requests, self.patience);
    }

    /// How many windows this `Files` keeps for reads past a message
    /// (j115-10): one for each service channel such a read went to. For
    /// tests: two routes to two services never share one.
    pub fn kept_windows(&self) -> usize {
        self.windows.lock().len()
    }

    /// Every mount, in the order they were made: to hand them down to a
    /// program this one starts.
    pub fn mounts(&self) -> &[Mount] {
        &self.mounts
    }

    /// The directory names are taken from, as a path from the root.
    pub fn directory(&self) -> &str {
        &self.directory
    }

    /// The whole path, from the root, that `name` means here.
    fn path(&self, name: &str) -> String {
        path::resolve(&self.directory, name)
    }

    /// Where in the namespace the resolved path `whole` is mounted: the
    /// deepest mount it is under, its place ("tmp"); None for the
    /// root's own files. What libc's st_dev tells apart (k264-3) - a
    /// directory `beside` borrows is not a mount: what is under it is
    /// on whatever the namespace has there.
    pub fn mount_of(&self, whole: &str) -> Option<&str> {
        self.mounts.iter().filter(|mount| under(&mount.at, whole).is_some()).max_by_key(|mount| mount.at.len()).map(|mount| mount.at.as_str())
    }

    /// `route`, for request `op` (with `number`): on the private root
    /// (j115-13) where `route` says `requests`, if the request is one it
    /// takes, names something inside the root - a request about the root
    /// itself stays there - and the private root is open.
    fn route_for(&self, op: u8, number: u64, name: &str) -> (Way<'_>, String, bool) {
        let (way, sent, mount) = self.route(name);
        (self.privately(way, op, number, &sent), sent, mount)
    }

    /// A named socket's `request` whose way is `requests`, on this
    /// program's twin of it (`socket_twin`), with the far end of a
    /// channel `make` makes: this end, and how the request went. Never
    /// on `requests`, where the bind would count against every root
    /// holder's one client (the third review). The twin kept, or one
    /// opened now. If the one kept is found gone - the request not sent,
    /// PeerClosed: its channel closed - one more is opened and the
    /// request asked once more on it. A request that was sent is never
    /// asked again: the twin is kept in init's hold and served by the
    /// next file service, so a PeerClosed after the send is a request a
    /// dying one took, which may have been done (a bind's node made) -
    /// it is returned as it failed, the twin kept (libc: EIO for a
    /// bind, ECONNRESET for a connect). Busy if the service will not
    /// make a twin (its open-files table full, a timeout): libc says
    /// ENOBUFS for a bind, EAGAIN - not asked again - for a connect.
    fn socket_exchange(&self, request: Request, make: fn() -> Result<(Handle, Handle), crate::Error>, reply: &mut [u8; MESSAGE_MAX]) -> Result<(Handle, Result<usize, FileError>), FileError> {
        // Only tried, and held for a clone: never a wait (`socket_twin`).
        let seen = self.socket_twin.slot.try_lock().map(|slot| slot.clone());
        let (mut twin, mut fresh) = match seen {
            Some(Some(file)) => (file, false),
            Some(None) => (self.socket_twin_opened(Some(None))?, true),
            None => (self.socket_twin_opened(None)?, true),
        };
        loop {
            let (ours, theirs) = make().map_err(FileError::Unreachable)?;
            match exchange_for_noting(twin.way(), self.patience, request, &[theirs], reply, &mut []) {
                // Not sent, the channel closed: the twin is gone (`ids_past`
                // in serve.rs says how one was). Readiness would not say
                // so - an answer to another thread may lie there.
                Err((FileError::Unreachable(crate::Error::PeerClosed), false)) if !fresh => {
                    let _ = crate::close(ours);
                    twin = self.socket_twin_opened(Some(Some(&twin)))?;
                    fresh = true;
                }
                done => return Ok((ours, done.map(|(n, _)| n).map_err(|(error, _)| error))),
            }
        }
    }

    /// A twin for sockets opened now (`socket_exchange`): put in
    /// `socket_twin` if the slot still holds what was `seen` there (None:
    /// the slot was not looked at, or is held now - then the twin serves
    /// this request alone, and is closed after it). What it replaces is
    /// closed after the lock is let go, once nobody asks on it.
    fn socket_twin_opened(&self, seen: Option<Option<&Arc<File>>>) -> Result<Arc<File>, FileError> {
        let busy = |_| FileError::Refused(Status::Busy);
        let plain = &self.socket_twin.plain;
        let file = match plain.load(Ordering::Relaxed) {
            true => open_twin(self.requests, self.patience, 0).map_err(busy)?,
            false => match open_twin(self.requests, self.patience, open::SOCKETS) {
                // A service from before open::SOCKETS: plain TWIN, held
                // to its three quarters, from now on.
                Err(FileError::Refused(Status::BadRequest)) => {
                    plain.store(true, Ordering::Relaxed);
                    open_twin(self.requests, self.patience, 0).map_err(busy)?
                }
                opened => opened.map_err(busy)?,
            },
        };
        let file = Arc::new(file);
        let mut replaced = None;
        if let (Some(seen), Some(mut slot)) = (seen, self.socket_twin.slot.try_lock()) {
            let same = match (slot.as_ref(), seen) {
                (None, None) => true,
                (Some(there), Some(seen)) => Arc::ptr_eq(there, seen),
                _ => false,
            };
            if same {
                replaced = slot.replace(Arc::clone(&file));
            }
        }
        drop(replaced);
        Ok(file)
    }

    /// The table of changes, if `way` is this `Files`' private root and
    /// its service gives one (j115-rest-1): then STATs on it may be
    /// answered from what was kept.
    fn kept_on(&self, way: &Way<'_>) -> Option<fileserver::changes::Table> {
        if self.root.state.load(Ordering::Acquire) != ROOT_OPEN {
            return None;
        }
        // SAFETY: OPEN seen with Acquire: written before, never again.
        let root = unsafe { (*self.root.file.get()).as_ref() }?;
        if way.channel != root.channel {
            return None;
        }
        self.root.kept.table(root, self.patience)
    }

    /// `way`, or the private root in its place: where `route_for` says.
    fn privately<'a>(&'a self, way: Way<'a>, op: u8, number: u64, sent: &str) -> Way<'a> {
        if way.line.is_none() && way.channel == self.requests && !sent.is_empty() && private_root_takes(op, number) {
            if let Some(root) = self.root.get(self.requests, self.patience) {
                return root.way();
            }
        }
        way
    }

    /// Where a request about `name` goes: the channel, and the name to
    /// send on it - the whole path on the root's, the rest of it on a
    /// mounted directory's. The deepest mount the path is under wins;
    /// and the third answer is whether `name` is a mount itself. A
    /// mount's way may be answered in place (j115-13); the root's, a
    /// channel many share, never is.
    fn route(&self, name: &str) -> (Way<'_>, String, bool) {
        let whole = self.path(name);
        let deepest = self
            .mounts
            .iter()
            .filter_map(|mount| under(&mount.at, &whole).map(|rest| (mount, rest)))
            .max_by_key(|(mount, _)| mount.at.len());
        // The borrowed directory (`beside`) is over a mount at the same
        // place, under any deeper one.
        if let Some((at, channel)) = &self.borrowed {
            if let Some(rest) = under(at, &whole) {
                if deepest.as_ref().map_or(true, |(mount, _)| mount.at.len() <= at.len()) {
                    return ((*channel).into(), String::from(rest), rest.is_empty());
                }
            }
        }
        match deepest {
            Some((mount, rest)) => (mount.directory.way(), String::from(rest), rest.is_empty()),
            None => (self.requests.into(), whole, false),
        }
    }

    /// The request channel - to pass a copy of it on.
    pub fn channel(&self) -> Handle {
        self.requests
    }

    /// One exchange about `name`, with `more` handles (at most one) sent
    /// after the reply channel: the reply's payload length (in `reply`
    /// after the status byte). The handles are the service's once sent;
    /// if sending fails they are closed here.
    ///
    /// A path through a symbolic link (J77) is followed here: the
    /// service answers Link, and the request goes again to where the
    /// link points - through this program's own mounts, which the
    /// service does not know. At most LINKS_MAX of them, then Link is
    /// the answer (ELOOP). With `more` handles - gone with the first
    /// request - Link is the answer at once, for the caller to go on.
    fn call(&self, op: u8, name: &str, number: u64, more: &[Handle], reply: &mut [u8; MESSAGE_MAX]) -> Result<usize, FileError> {
        self.call_reaching(op, name, number, more, reply).map(|(n, _)| n)
    }

    /// `call`, and where it was answered: the path the links met led to
    /// - the name itself if none - as a path from the root (`path`).
    fn call_reaching(&self, op: u8, name: &str, number: u64, more: &[Handle], reply: &mut [u8; MESSAGE_MAX]) -> Result<(usize, String), FileError> {
        self.call_reaching_in(op, name, number, more, reply, true)
    }

    /// `call_reaching`, into a `reply` that is zeros (`cleared`) or not
    /// (fs-cache-1): one that is not is cleared before a request is sent
    /// - a Link refusal's payload is read from the whole buffer - and not
    /// for an answer kept, which writes all it says: a STAT answered from
    /// what was kept costs no 16 KiB of zeros.
    fn call_reaching_in(&self, op: u8, name: &str, number: u64, more: &[Handle], reply: &mut [u8; MESSAGE_MAX], cleared: bool) -> Result<(usize, String), FileError> {
        let mut cleared = cleared;
        let mut clear = |reply: &mut [u8; MESSAGE_MAX]| {
            if !cleared {
                reply.fill(0);
                cleared = true;
            }
        };
        let mut name = String::from(name);
        for _ in 0..=LINKS_MAX {
            let (channel, sent, _) = self.route_for(op, number, &name);
            // A STAT on the private root: answered from what was kept if
            // it may be (j115-rest-1), else asked - and kept.
            // (A plain STAT or STAT_FOLLOW only: STAT_SYNC, say, asks the
            // service for more than what is there.)
            let kept = (op == protocol::STAT && number <= protocol::STAT_FOLLOW && more.is_empty()).then(|| self.kept_on(&channel)).flatten();
            let answered = match kept {
                Some(table) => match self.root.kept.answer(table, &sent, number, reply) {
                    Some(answered) => answered,
                    None => {
                        let tag = table.seq();
                        clear(reply);
                        let answered = exchange(channel, self.patience, Request::new(op, &sent, number), more, reply);
                        self.root.kept.keep(&sent, number, tag, &answered, reply);
                        answered
                    }
                },
                None => {
                    clear(reply);
                    exchange(channel, self.patience, Request::new(op, &sent, number), more, reply)
                }
            };
            match answered {
                Err(FileError::Refused(Status::Link)) if more.is_empty() => name = self.linked(&name, &sent, &reply[1..])?,
                answered => return answered.map(|n| (n, self.path(&name))),
            }
        }
        Err(FileError::Refused(Status::Link))
    }

    /// As `call`, with data: a request that follows symbolic links on its
    /// way, the last one too.
    fn call_with(&self, op: u8, name: &str, number: u64, data: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> Result<usize, FileError> {
        let mut name = String::from(name);
        for _ in 0..=LINKS_MAX {
            let (channel, sent, _) = self.route_for(op, number, &name);
            match exchange(channel, self.patience, Request { op, name: &sent, number, data }, &[], reply) {
                Err(FileError::Refused(Status::Link)) => name = self.linked(&name, &sent, &reply[1..])?,
                answered => return answered,
            }
        }
        Err(FileError::Refused(Status::Link))
    }

    /// Where a Link answer to a request about `name` (sent as `sent`)
    /// leads: the path up to the link, its last name replaced by the
    /// link's target, the rest after it - a path from the root.
    fn linked(&self, name: &str, sent: &str, payload: &[u8]) -> Result<String, FileError> {
        let bad = || FileError::Refused(Status::BadRequest);
        let whole = self.path(name);
        let (consumed, target) = protocol::link(payload).ok_or_else(bad)?;
        let target = core::str::from_utf8(target).map_err(|_| bad())?;
        let end = whole.len().checked_sub(sent.len()).ok_or_else(bad)? + consumed;
        if end > whole.len() || !whole.is_char_boundary(end) {
            return Err(bad());
        }
        let (head, rest) = whole.split_at(end);
        let parent = head.rsplit_once('/').map_or("", |(parent, _)| parent);
        let onward = alloc::format!("{target}{rest}");
        if self.confined && path::leads_out(parent, &onward) {
            return Err(FileError::Refused(Status::CrossMount));
        }
        Ok(alloc::format!("/{}", path::resolve(parent, &onward)))
    }

    /// `name` with every symbolic link on its way followed - the last
    /// one too - as a path from the root; or as it was, if it goes
    /// through none (or does not exist past where it does). For the
    /// requests that send a handle, and cannot be sent twice.
    pub fn follow(&self, name: &str) -> Result<String, FileError> {
        let mut name = String::from(name);
        for _ in 0..=LINKS_MAX {
            let (channel, sent, _) = self.route_for(protocol::STAT, protocol::STAT_FOLLOW, &name);
            let mut reply = MessageBuffer::zeroed();
            match exchange(channel, self.patience, Request::new(protocol::STAT, &sent, protocol::STAT_FOLLOW), &[], &mut reply) {
                Err(FileError::Refused(Status::Link)) => name = self.linked(&name, &sent, &reply[1..])?,
                _ => return Ok(name),
            }
        }
        Err(FileError::Refused(Status::Link))
    }

    /// Opens the file or directory `name` names: a channel of its own to
    /// it (see `File`). `flags` are `open`'s: READ, WRITE, DIRECTORY,
    /// CREATE, EXCLUSIVE, TRUNCATE.
    /// Watches `name` - a file or a directory - for changes (J69): what
    /// changed comes on the `Watch`, once it is on the disk. A
    /// directory's watch hears of the names in it; a file's, of itself.
    /// Dropping the `Watch` ends it.
    pub fn watch(&self, name: &str) -> Result<Watch, FileError> {
        self.with_channel(protocol::WATCH, name, 0).map(|(channel, _)| Watch { channel })
    }

    pub fn open(&self, name: &str, flags: u64) -> Result<File, FileError> {
        self.open_reached(name, flags).map(|(file, _)| file)
    }

    /// `open`, and the path it was opened at once the links on the way
    /// were followed (as `metadata_reached`): what libc's descriptor
    /// remembers, so that fstat says what stat of the same name does
    /// (k264-3). With open::NOFOLLOW a link as the last name is refused
    /// IsLink by the service (ELOOP).
    ///
    /// Asked with open::HERE (j115-13): a service that takes it answers
    /// the file's requests on its own channel when asked so. One from
    /// before refuses it - BadRequest, having done nothing - and is
    /// asked again without; this `Files` asks so from then on.
    pub fn open_reached(&self, name: &str, flags: u64) -> Result<(File, String), FileError> {
        let asked = !self.no_here.load(Ordering::Relaxed) && flags & open::HERE == 0;
        let opened = match self.with_made_channel_tagged(protocol::OPEN, name, flags | if asked { open::HERE } else { 0 }, &[], crate::channel_create) {
            Err(FileError::Refused(Status::BadRequest)) if asked => {
                let again = self.with_made_channel_tagged(protocol::OPEN, name, flags, &[], crate::channel_create);
                // Only if it was the flag: a request bad for another
                // reason is refused again.
                if again.is_ok() {
                    self.no_here.store(true, Ordering::Relaxed);
                }
                again.map(|opened| (opened, false))
            }
            opened => opened.map(|opened| (opened, asked)),
        };
        let ((channel, reply, reached, opened, parked), here) = opened?;
        let (kind, _) = protocol::stat(&reply).unwrap_or((Kind::File, 0));
        // A parked file taken back (fs-cache-1): parked only with its line
        // in place and idle.
        let line = if here || parked { Line::on() } else { Line::off() };
        Ok((File { channel, kind, patience: self.patience, line, opened, locked: AtomicBool::new(false) }, reached))
    }

    /// A request that sends one end of a new channel: our end, and the
    /// answer's payload. Through a symbolic link it goes again, with a
    /// new channel - the first went with the first request.
    fn with_channel(&self, op: u8, name: &str, number: u64) -> Result<(Handle, Vec<u8>), FileError> {
        self.with_channel_data(op, name, number, &[])
    }

    /// The same, with data.
    fn with_channel_data(&self, op: u8, name: &str, number: u64, data: &[u8]) -> Result<(Handle, Vec<u8>), FileError> {
        self.with_channel_reaching(op, name, number, data).map(|(ours, reply, _)| (ours, reply))
    }

    /// The same, and where it was answered (as `call_reaching`).
    fn with_channel_reaching(&self, op: u8, name: &str, number: u64, data: &[u8]) -> Result<(Handle, Vec<u8>, String), FileError> {
        self.with_made_channel(op, name, number, data, crate::channel_create)
    }

    /// `with_channel_reaching`, the channel made by `make` (unix-named-1:
    /// a stream channel for a SOCK_STREAM connection).
    fn with_made_channel(&self, op: u8, name: &str, number: u64, data: &[u8], make: fn() -> Result<(Handle, Handle), crate::Error>) -> Result<(Handle, Vec<u8>, String), FileError> {
        self.with_made_channel_tagged(op, name, number, data, make).map(|(ours, reply, reached, _, _)| (ours, reply, reached))
    }

    /// `with_made_channel`, and for an OPEN of a file with one name on
    /// the private root, kept (j115-rest-1), what it was answered at its
    /// tag (fs-pages-2, `Opened`); and whether it was a parked file taken
    /// back, with no message (fs-cache-1, `take_parked`).
    #[allow(clippy::type_complexity)]
    fn with_made_channel_tagged(&self, op: u8, name: &str, number: u64, data: &[u8], make: fn() -> Result<(Handle, Handle), crate::Error>) -> Result<(Handle, Vec<u8>, String, Option<Box<Opened>>, bool), FileError> {
        let mut name = String::from(name);
        for _ in 0..=LINKS_MAX {
            let (channel, sent, _) = self.route_for(op, number, &name);
            // A file of the path this program closed, kept open, on the
            // private root: the answer, with no message, if nothing about
            // it changed since (fs-cache-1). Before anything is made.
            if op == protocol::OPEN && data.is_empty() && fileserver::changes::reopens_as(number) {
                if let Some((parked, opened)) = self.kept_on(&channel).and_then(|table| take_parked(&self.root, table, &sent, number)) {
                    return Ok((parked, opened.payload.clone(), self.path(&name), Some(opened), true));
                }
            }
            let mut reply = MessageBuffer::zeroed();
            // A named socket's request on `requests`: on this program's
            // own twin, or not at all (`socket_exchange`).
            let socket = matches!(op, protocol::SOCK_BIND | protocol::SOCK_CONNECT) && channel.line.is_none() && channel.channel == self.requests;
            let mut opened = None;
            let (ours, done) = if socket {
                self.socket_exchange(Request { op, name: &sent, number, data }, make, &mut reply)?
            } else {
                let (ours, theirs) = make().map_err(FileError::Unreachable)?;
                // An OPEN on the private root: its answer is the file's
                // STAT, kept (j115-rest-1) - tagged with the count before
                // it, or, for an open that may make or empty the file,
                // the count after it if that is exactly one more: the
                // service marked that open's change alone, ahead
                // (`Store::mark_ahead`), so nothing else came between.
                let kept = (op == protocol::OPEN && number & (open::TWIN | open::VIEW) == 0).then(|| self.kept_on(&channel)).flatten();
                // An open only to read, on the private root: its answer
                // asked to carry a small file whole (fs-meta-1,
                // open::FIRST), for its reads to need no message.
                let first = kept.is_some()
                    && number & (open::WRITE | open::CREATE | open::TRUNCATE | open::DIRECTORY) == 0
                    && !self.root.no_first.load(Ordering::Relaxed);
                let before = kept.map(|table| table.seq());
                let asked = if first { number | open::FIRST } else { number };
                let mut done = exchange(channel, self.patience, Request { op, name: &sent, number: asked, data }, &[theirs], &mut reply);
                // A service from before refuses the flag (BadRequest,
                // having done nothing, `theirs` closed with the request):
                // asked again without it, on a new channel, and never
                // again of it.
                let mut ours = ours;
                if first && matches!(done, Err(FileError::Refused(Status::BadRequest))) {
                    let _ = crate::close(ours);
                    let (again, theirs) = make().map_err(FileError::Unreachable)?;
                    ours = again;
                    done = exchange(channel, self.patience, Request { op, name: &sent, number, data }, &[theirs], &mut reply);
                    // Any other answer (NotFound too) says it was the flag.
                    if !matches!(done, Err(FileError::Refused(Status::BadRequest)) | Err(FileError::Unreachable(_))) {
                        self.root.no_first.store(true, Ordering::Relaxed);
                    }
                }
                // The STAT alone is the open's answer; what came after it
                // is the file's bytes.
                let mut carried = 0..0;
                if let Ok(n) = done.as_mut() {
                    if first && *n > protocol::STAT_SIZE {
                        carried = 1 + protocol::STAT_SIZE..*n + 1;
                        *n = protocol::STAT_SIZE;
                    }
                }
                if let (Some(table), Some(before), Ok(_)) = (kept, before, &done) {
                    let changes = number & (open::CREATE | open::TRUNCATE) != 0;
                    if let Some(tag) = fileserver::changes::open_tag(before, table.seq(), changes) {
                        for stat in [0, protocol::STAT_FOLLOW] {
                            self.root.kept.keep(&sent, stat, tag, &done, &reply);
                        }
                        if let Ok(n) = done {
                            opened = Opened::of(&self.root, table, &sent, tag, asked, &reply[1..=n], &reply[carried.clone()]);
                        }
                    }
                }
                (ours, done)
            };
            match done {
                Ok(n) => return Ok((ours, reply[1..=n].to_vec(), self.path(&name), opened, false)),
                Err(FileError::Refused(Status::Link)) => {
                    let _ = crate::close(ours);
                    name = self.linked(&name, &sent, &reply[1..])?;
                }
                Err(error) => {
                    let _ = crate::close(ours);
                    return Err(error);
                }
            }
        }
        Err(FileError::Refused(Status::Link))
    }

    /// The name, kind and size of everything in `directory` ("" or "."
    /// is the one names are taken from), in name order. Returns how
    /// many there were. A mount directly in it is listed too, as a
    /// directory, if the directory has nothing of that name - as a
    /// mount point is seen on Unix.
    pub fn list(&self, directory: &str, mut each: impl FnMut(&str, Kind, u64)) -> Result<usize, FileError> {
        self.list_as(directory, &[], &mut |name, kind, size, _| each(name, kind, size))
    }

    /// `list`, with each one's file (protocol::LIST_IDS, k264-3) - 0 where
    /// its path says which file it is, and from a service of version 2:
    /// readdir's d_ino, which must be what stat says (`Metadata::file`).
    /// A mount listed in it: 0.
    pub fn list_identified(&self, directory: &str, mut each: impl FnMut(&str, Kind, u64, u64)) -> Result<usize, FileError> {
        self.list_as(directory, &[protocol::LIST_IDS], &mut each)
    }

    /// `list` with LIST's `data`.
    fn list_as(&self, directory: &str, data: &[u8], each: &mut dyn FnMut(&str, Kind, u64, u64)) -> Result<usize, FileError> {
        let whole = self.path(directory);
        // The mounts one step below it: their names, unless listed.
        let mut extra: Vec<&str> = self
            .mounts
            .iter()
            .filter_map(|mount| under(&whole, &mount.at))
            .filter(|rest| !rest.is_empty() && !rest.contains('/'))
            .collect();
        let mut reply = MessageBuffer::zeroed();
        let mut count = 0;
        loop {
            let n = self.call_with(protocol::LIST, directory, count as u64, data, &mut reply)?;
            let before = count;
            for (name, kind, size, file) in protocol::entries_identified(&reply[1..=n]) {
                extra.retain(|mounted| *mounted != name);
                each(name, kind, size, file);
                count += 1;
            }
            if count == before {
                break;
            }
        }
        extra.sort_unstable();
        extra.dedup();
        for name in &extra {
            each(name, Kind::Directory, 0, 0);
        }
        Ok(count + extra.len())
    }

    /// `name` as a stream to write to (protocol::STREAM_OUT): a channel
    /// on which every stream DATA message sent is added to the file -
    /// what to give a program as its standard output, to have what it
    /// prints in the file. `keep` false empties the file first (a
    /// shell's `>`), true adds to it (`>>`); either makes it if it is
    /// missing. Closing the channel (every copy of it) ends the stream.
    pub fn stream_out(&self, name: &str, keep: bool) -> Result<Handle, FileError> {
        self.stream(protocol::STREAM_OUT, name, u64::from(keep))
    }

    /// `name` as a stream to read from (protocol::STREAM_IN): a channel
    /// on which the service sends the file's bytes, from the start, as
    /// stream DATA messages, and which ends with the file - what to give
    /// a program as its standard input (a shell's `<`).
    pub fn stream_in(&self, name: &str) -> Result<Handle, FileError> {
        self.stream_in_from(name, 0)
    }

    /// The same, from byte `offset` on: a descriptor that had read part
    /// of the file, handed to a program as its input, goes on from where
    /// it was.
    pub fn stream_in_from(&self, name: &str, offset: u64) -> Result<Handle, FileError> {
        self.stream(protocol::STREAM_IN, name, offset)
    }

    /// A stream opened: our end of a new channel, whose other end the
    /// service keeps.
    fn stream(&self, op: u8, name: &str, number: u64) -> Result<Handle, FileError> {
        self.with_channel(op, name, number).map(|(channel, _)| channel)
    }

    /// The whole file, a piece at a time. Returns its size.
    ///
    /// A file that fits a message - most - is one READ: the first READ
    /// itself meets a symbolic link on the way, and the request goes
    /// again where it leads, as `call` does (j115-10: no READ asked
    /// first only to find links, whose answer was thrown away). One that
    /// does not fit goes on through a window of memory (cp-big-2):
    /// READ_INTO_AT, into an object this `Files` keeps for it (j115-10:
    /// no STAT, and no object made and mapped, for each file), read again
    /// while a read fills it. A service from before refuses that, and the
    /// READs go on.
    pub fn read(&self, name: &str, mut each: impl FnMut(&[u8])) -> Result<u64, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let mut name = String::from(name);
        let mut first = None;
        for _ in 0..=LINKS_MAX {
            let (channel, sent, _) = self.route_for(protocol::READ, 0, &name);
            match exchange(channel, self.patience, Request::new(protocol::READ, &sent, 0), &[], &mut reply) {
                Err(FileError::Refused(Status::Link)) => name = self.linked(&name, &sent, &reply[1..])?,
                answered => {
                    first = Some(answered?);
                    break;
                }
            }
        }
        let n = first.ok_or(FileError::Refused(Status::Link))?;
        let (channel, name, _) = self.route_for(protocol::READ, 0, &name);
        if n > 0 {
            each(&reply[1..=n]);
        }
        let mut offset = n as u64;
        if n < protocol::READ_MAX {
            return Ok(offset);
        }
        // Past a message. The kept window, unless another thread is
        // reading through it (or this one is, from inside `each`): then
        // an object for this read alone, as before.
        let rest = match self.windows.try_lock() {
            Some(mut windows) => {
                let at = match windows.iter().position(|(kept, _)| *kept == channel.channel) {
                    Some(at) => at,
                    None => {
                        windows.push((channel.channel, ReadWindow::new()));
                        windows.len() - 1
                    }
                };
                read_through_kept(&mut windows[at].1, channel, self.patience, &name, offset, &mut each)?
            }
            None => read_through_window(channel, self.patience, &name, offset, &mut each)?.map_or(Rest::Reads(offset), Rest::Done),
        };
        match rest {
            Rest::Done(size) => return Ok(size),
            Rest::Reads(from) => offset = from,
        }
        loop {
            let n = exchange(channel, self.patience, Request::new(protocol::READ, &name, offset), &[], &mut reply)?;
            if n > 0 {
                each(&reply[1..=n]);
            }
            offset += n as u64;
            if n < protocol::READ_MAX {
                return Ok(offset);
            }
        }
    }

    /// The file, into the memory object `memory`, each byte at its own
    /// offset: as much as fits, protocol::READ_INTO_MAX bytes an
    /// exchange (protocol::READ_INTO). The object is lent to the service
    /// for each: a duplicate goes, and the service closes it. Returns
    /// how many bytes were read - the file's size, if it fits.
    ///
    /// No READ is asked first to find symbolic links (j115-10). A first
    /// READ_INTO that is refused - Link for a link the path ends in, but
    /// NotDirectory or NotFound for one inside it: a lent object's
    /// request is not answered with where a link leads - has its path
    /// followed (`follow`), and if that leads elsewhere, is asked again
    /// there. The cost of a link is paid only by a path that fails
    /// without following.
    pub fn read_into(&self, name: &str, memory: Handle) -> Result<u64, FileError> {
        let size = crate::memory_size(memory).map_err(FileError::Unreachable)?;
        let mut name = String::from(name);
        let mut followed = false;
        let mut offset = 0u64;
        loop {
            let (channel, sent, _) = self.route_for(protocol::READ_INTO, offset, &name);
            let lent = crate::duplicate(memory, crate::rights::READ | crate::rights::WRITE | crate::rights::TRANSFER)
                .map_err(FileError::Unreachable)?;
            let mut reply = MessageBuffer::zeroed();
            let n = match exchange(channel, self.patience, Request::new(protocol::READ_INTO, &sent, offset), &[lent], &mut reply) {
                Err(FileError::Refused(status)) if offset == 0 && !followed => {
                    followed = true;
                    let there = self.follow(&name)?;
                    if there == name {
                        return Err(FileError::Refused(status));
                    }
                    name = there;
                    continue;
                }
                answered => answered?,
            };
            if n < 8 {
                return Err(FileError::Refused(Status::BadRequest));
            }
            let got = u64::from_le_bytes(reply[1..9].try_into().expect("8 bytes"));
            offset += got;
            // Less than a whole piece: the file (or the object) ends.
            if got < protocol::READ_INTO_MAX as u64 || offset >= size {
                return Ok(offset);
            }
        }
    }

    /// `length` bytes of the file `name` from `offset`, as the sealed
    /// memory object the file service keeps for them (protocol::MAP,
    /// J79) - `File::map` by name, with no file opened (K212,
    /// k212-shared-images-1: a program's image, one request). Asked
    /// where a READ_INTO of the same name would be, so the service checks
    /// it as it checks that read (its view, its private root). A link on
    /// the way is followed, as for any request by name. `flags`:
    /// protocol::MAP_PROGRAM for a program's image (k212-images-2), or 0.
    /// Returns the object - READ, DUPLICATE and TRANSFER, never WRITE -
    /// and how many of its bytes are the file's. NotPermitted where the
    /// service keeps no such objects - remembered for that channel a
    /// while, and answered here without asking (`maps_refused`) - Busy
    /// when it holds all it may, TooBig past protocol::MAP_MAX: the
    /// caller reads the file itself.
    pub fn map(&self, name: &str, offset: u64, length: u64, flags: u64) -> Result<(Handle, u64), FileError> {
        let mut name = String::from(name);
        let mut data = [0u8; 16];
        data[..8].copy_from_slice(&length.to_le_bytes());
        data[8..].copy_from_slice(&flags.to_le_bytes());
        // The flags only if there are any: a service from before them
        // takes the length alone.
        let data = if flags == 0 { &data[..8] } else { &data[..] };
        for _ in 0..=LINKS_MAX {
            let (way, sent, _) = self.route_for(protocol::MAP, offset, &name);
            let channel = way.channel;
            if self.map_refused(channel) {
                return Err(FileError::Refused(Status::NotPermitted));
            }
            let mut reply = MessageBuffer::zeroed();
            let mut object = [0 as Handle; 1];
            let request = Request { op: protocol::MAP, name: &sent, number: offset, data };
            match exchange_for(way, self.patience, request, &[], &mut reply, &mut object) {
                Err(FileError::Refused(Status::Link)) => name = self.linked(&name, &sent, &reply[1..])?,
                Err(FileError::Refused(Status::NotPermitted)) => {
                    self.refuse_maps(channel, crate::monotonic_ns());
                    return Err(FileError::Refused(Status::NotPermitted));
                }
                Err(error) => return Err(error),
                Ok((n, count)) => {
                    if count != 1 || n < 8 {
                        close_all(&object[..count]);
                        return Err(FileError::Refused(Status::BadRequest));
                    }
                    return Ok((object[0], u64::from_le_bytes(reply[1..9].try_into().expect("8 bytes"))));
                }
            }
        }
        Err(FileError::Refused(Status::Link))
    }

    /// Whether `channel`'s service refused a MAP not long ago (`map`).
    fn map_refused(&self, channel: Handle) -> bool {
        let now = crate::monotonic_ns();
        let mut refused = self.maps_refused.lock();
        refused.retain(|&(_, until)| until > now);
        refused.iter().any(|&(refusing, _)| refusing == channel)
    }

    /// `channel`'s service refused a MAP at `now`: believed until
    /// MAPS_REFUSED_FOR later.
    fn refuse_maps(&self, channel: Handle, now: u64) {
        let mut refused = self.maps_refused.lock();
        refused.retain(|&(refusing, _)| refusing != channel);
        if refused.len() >= MAPS_REFUSED_MAX {
            refused.remove(0);
        }
        refused.push((channel, now.saturating_add(MAPS_REFUSED_FOR)));
    }

    /// One piece of the file, from `offset`: up to protocol::READ_MAX
    /// bytes, given to `piece`. Returns how many; fewer than READ_MAX
    /// means the file ends there. For reading a file a little at a
    /// time, with other work in between.
    pub fn read_from(&self, name: &str, offset: u64, piece: impl FnOnce(&[u8])) -> Result<usize, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(protocol::READ, name, offset, &[], &mut reply)?;
        piece(&reply[1..=n]);
        Ok(n)
    }

    /// `read_from`, more than a message in one exchange (swap-readahead-1):
    /// up to `out.len()` bytes of the file from `offset`, at most
    /// protocol::READ_INTO_MAX, read with one READ_INTO_AT into `window`
    /// and copied to `out`. Returns how many: fewer where the file ends.
    /// A service that does not know READ_INTO_AT refuses it (BadRequest,
    /// NotSupported): the caller reads with `read_from` instead.
    pub fn read_from_with(&self, name: &str, offset: u64, out: &mut [u8], window: &mut ReadWindow) -> Result<usize, FileError> {
        let length = out.len().min(protocol::READ_INTO_MAX);
        window.ensure(length)?;
        let (channel, sent, _) = self.route_for(protocol::READ_INTO_AT, offset, name);
        let got = read_into_at(channel, self.patience, &sent, offset, window.memory, length)?;
        // SAFETY: the window is at least `length` bytes, mapped to read;
        // the service wrote its `got` bytes (at most `length`) and let
        // the object go before it answered.
        out[..got].copy_from_slice(unsafe { core::slice::from_raw_parts(window.base, got) });
        Ok(got)
    }

    /// Replaces the file's contents with `data`, creating it if needed.
    ///
    /// Data that fits one message goes in one request, WRITE_WHOLE
    /// (write-whole-1). More, or a service from before that answers it
    /// BadRequest: a TRUNCATE, then the writes. Either way all of it is
    /// held for one commit (write-batch-1): the file is the old or the
    /// new after a power cut, and on the disk once `sync` returns.
    pub fn write(&self, name: &str, data: &[u8]) -> Result<u64, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let followed = self.follow_if(name, protocol::STAT)?;
        let (channel, sent, _) = self.route_for(protocol::WRITE_WHOLE, 0, &followed);
        if data.len() <= protocol::write_max(&sent) && sent.len() <= protocol::NAME_MAX {
            match exchange(channel, self.patience, Request { op: protocol::WRITE_WHOLE, name: &sent, number: 0, data }, &[], &mut reply) {
                Err(FileError::Refused(Status::BadRequest)) => {}
                answered => return answered.and_then(|n| protocol::number(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))),
            }
        }
        self.call(protocol::TRUNCATE, name, 0, &[], &mut reply)?;
        self.write_from(name, 0, data)
    }

    /// The file at `name` made `length` bytes long (TRUNCATE): cut short,
    /// or grown with zeros, in one change of its size - nothing of it
    /// read or written again (batch1-watch-fix: libc's truncate rewrote
    /// the file, and a full disk left it empty). A file that is not there
    /// is made, as TRUNCATE does: a caller that wants ENOENT looks first.
    pub fn truncate(&self, name: &str, length: u64) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(protocol::TRUNCATE, name, length, &[], &mut reply).map(|_| ())
    }

    /// Adds `data` at the end of the file, creating it if needed.
    pub fn append(&self, name: &str, data: &[u8]) -> Result<u64, FileError> {
        self.write_from(name, protocol::APPEND, data)
    }

    /// Writes `data` into the file from `offset` on, over what is
    /// there and past its end, creating it if needed. Returns the
    /// file's size afterwards.
    pub fn write_from(&self, name: &str, offset: u64, data: &[u8]) -> Result<u64, FileError> {
        let name = self.follow_if(name, protocol::STAT)?;
        let (channel, name, _) = self.route_for(protocol::WRITE, offset, &name);
        write_at(channel, self.patience, &name, offset, data)
    }

    /// `name`, or - if a request about it would meet a symbolic link -
    /// where the links lead (`follow`): asked with `op` first, which
    /// costs nothing for a path with none. For the requests that send a
    /// handle with each piece, or several pieces on one route.
    fn follow_if(&self, name: &str, op: u8) -> Result<String, FileError> {
        let number = if op == protocol::STAT { protocol::STAT_FOLLOW } else { 0 };
        let (channel, sent, _) = self.route_for(op, number, name);
        let mut reply = MessageBuffer::zeroed();
        match exchange(channel, self.patience, Request::new(op, &sent, number), &[], &mut reply) {
            Err(FileError::Refused(Status::Link)) => self.follow(name),
            _ => Ok(String::from(name)),
        }
    }

    /// What `path` names - a file or a directory - and its size; a
    /// symbolic link followed, as `stat` does.
    pub fn stat(&self, path: &str) -> Result<(Kind, u64), FileError> {
        // Cleared only if asked (fs-cache-1, `call_reaching_in`).
        let mut reply = MessageBuffer::uncleared();
        let (n, _) = self.call_reaching_in(protocol::STAT, path, protocol::STAT_FOLLOW, &[], &mut reply, false)?;
        protocol::stat(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// syncfs, and sync's part for one file service (write-batch-1):
    /// everything the service that serves `path` holds for its commit -
    /// plain writes are answered before it, from anyone - put on the disk
    /// before this returns: a STAT with `protocol::STAT_SYNC`, which the
    /// service answers only once all of it is committed. A service from
    /// before answers it as a plain STAT: every write it answered was on
    /// the disk already.
    pub fn sync(&self, path: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(protocol::STAT, path, protocol::STAT_SYNC, &[], &mut reply).map(|_| ())
    }

    /// `sync`, a symbolic link the path ends in followed (fs-bulk-1): the
    /// service that serves what it names is the one asked - rm's sync of
    /// the directory it removed in, reached through a link to another
    /// service's.
    pub fn sync_following(&self, path: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(protocol::STAT, path, protocol::STAT_SYNC | protocol::STAT_FOLLOW, &[], &mut reply).map(|_| ())
    }

    /// As `stat`, but a symbolic link the path ends in is said as itself
    /// (as `lstat`).
    pub fn lstat(&self, path: &str) -> Result<(Kind, u64), FileError> {
        let mut reply = MessageBuffer::uncleared();
        let (n, _) = self.call_reaching_in(protocol::STAT, path, 0, &[], &mut reply, false)?;
        protocol::stat(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// Everything STAT says (J76): kind, size, stamp, time, and the
    /// owner, mode and other times. `follow`: a symbolic link the path
    /// ends in followed (`stat`) or not (`lstat`).
    pub fn metadata(&self, path: &str, follow: bool) -> Result<Metadata, FileError> {
        self.metadata_reached(path, follow).map(|(found, _)| found)
    }

    /// `metadata`, and the path it was found at: `path` with every
    /// symbolic link on its way followed (the last too if `follow`), as
    /// a path from the root - where `path` itself is if it goes through
    /// none. A link and what it leads to are found at the same path, so
    /// libc numbers them alike (st_ino, k264-3); before, it numbered
    /// each by the name it was asked by.
    pub fn metadata_reached(&self, path: &str, follow: bool) -> Result<(Metadata, String), FileError> {
        // Cleared only if asked (fs-cache-1, `call_reaching_in`).
        let mut reply = MessageBuffer::uncleared();
        let number = if follow { protocol::STAT_FOLLOW } else { 0 };
        let (n, reached) = self.call_reaching_in(protocol::STAT, path, number, &[], &mut reply, false)?;
        Ok((Metadata::of(&reply[1..=n])?, reached))
    }

    /// Sets the mode (0o7777 at most): kept, not enforced (J76).
    pub fn set_mode(&self, path: &str, mode: u32) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(protocol::CHMOD, path, u64::from(mode), &[], &mut reply).map(|_| ())
    }

    pub fn set_owner(&self, path: &str, owner: u32, group: u32) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(protocol::CHOWN, path, u64::from(owner) | u64::from(group) << 32, &[], &mut reply).map(|_| ())
    }

    /// Sets the time last read and the time last changed, in
    /// nanoseconds since 1970; None leaves one as it is.
    pub fn set_times(&self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), FileError> {
        let mut data = [0u8; 16];
        data[..8].copy_from_slice(&accessed.unwrap_or(protocol::TIME_LEAVE).to_le_bytes());
        data[8..].copy_from_slice(&modified.unwrap_or(protocol::TIME_LEAVE).to_le_bytes());
        let (channel, sent, _) = self.route_for(protocol::UTIMES, 0, &self.follow_if(path, protocol::STAT)?);
        let mut reply = MessageBuffer::zeroed();
        exchange(channel, self.patience, Request { op: protocol::UTIMES, name: &sent, number: 0, data: &data }, &[], &mut reply).map(|_| ())
    }

    /// Makes a symbolic link at `path` pointing to `target` (J77).
    pub fn symlink(&self, target: &str, path: &str) -> Result<(), FileError> {
        let (channel, sent, mount) = self.route_for(protocol::SYMLINK, 0, path);
        if mount {
            return Err(FileError::Refused(Status::Exists));
        }
        let mut reply = MessageBuffer::zeroed();
        exchange(channel, self.patience, Request { op: protocol::SYMLINK, name: &sent, number: 0, data: target.as_bytes() }, &[], &mut reply).map(|_| ())
    }

    /// The attributes of the file `path` names (J111), by name: each
    /// one's name, type and size. None for a directory, or where the
    /// store keeps none.
    pub fn attributes(&self, path: &str) -> Result<Vec<AttributeInfo>, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(protocol::ATTRS, path, 0, &[], &mut reply)?;
        Ok(attribute_infos(&reply[1..=n]))
    }

    /// One attribute of `path`: its type and value. NoAttribute if the
    /// file has no such one.
    pub fn read_attribute(&self, path: &str, name: &str) -> Result<(u32, Vec<u8>), FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call_with(protocol::ATTR_READ, path, 0, name.as_bytes(), &mut reply)?;
        typed_value(&reply[1..=n])
    }

    /// Gives `path` the attribute `name` of type `kind` (see
    /// taajfs::format::attribute_type), in place of one of the same name.
    /// TooBig if the file's attributes would no longer fit; NotSupported
    /// where the store keeps none.
    pub fn write_attribute(&self, path: &str, name: &str, kind: u32, value: &[u8]) -> Result<(), FileError> {
        let mut data = MessageBuffer::zeroed();
        let length = protocol::attribute_data(&mut data[..], name, value).ok_or(FileError::Refused(Status::TooBig))?;
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::ATTR_WRITE, path, u64::from(kind), &data[..length], &mut reply).map(|_| ())
    }

    /// Takes the attribute `name` from `path`. NoAttribute if it had none.
    pub fn remove_attribute(&self, path: &str, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::ATTR_REMOVE, path, 0, name.as_bytes(), &mut reply).map(|_| ())
    }

    /// Gives `to` every attribute `from` has (J111): what a copy keeps.
    /// Where `to`'s store keeps none, they are left behind, and
    /// NotSupported says so.
    pub fn copy_attributes(&self, from: &str, to: &str) -> Result<(), FileError> {
        for info in self.attributes(from)? {
            let (kind, value) = self.read_attribute(from, &info.name)?;
            self.write_attribute(to, &info.name, kind, &value)?;
        }
        Ok(())
    }

    /// The files under the directory `dir` that match `query` (J112:
    /// `MAIL:from == "alice" && rating > 3`, as taajfs::query says), as
    /// paths from `dir`, in order. Answered from the indexes of the
    /// volume `dir` is on: BadQuery if it is not a query, NotIndexed if
    /// no index can answer it, NotSupported where the store keeps none.
    pub fn query(&self, dir: &str, query: &str) -> Result<Vec<String>, FileError> {
        let mut found = Vec::new();
        let mut reply = MessageBuffer::zeroed();
        loop {
            let n = self.call_with(protocol::QUERY, dir, found.len() as u64, query.as_bytes(), &mut reply)?;
            let before = found.len();
            found.extend(protocol::query_entries(&reply[1..=n]).map(String::from));
            if found.len() == before {
                return Ok(found);
            }
        }
    }

    /// A live query (J113): `query` on the directory `dir`, kept open.
    /// Its events say each file that matches now (Entered, then Current),
    /// and after that each that starts or stops matching. Refused as
    /// `query` is.
    pub fn live_query(&self, dir: &str, query: &str) -> Result<LiveQuery, FileError> {
        self.with_channel_data(protocol::LIVE, dir, 0, query.as_bytes()).map(|(channel, _)| LiveQuery { channel })
    }

    /// The same, and a match renamed in the directory that still
    /// matches is told as one Moved, not a Left and an Entered
    /// (protocol::LIVE_MOVES, live-links-1). A service of before says
    /// Left and Entered all the same.
    pub fn live_query_moves(&self, dir: &str, query: &str) -> Result<LiveQuery, FileError> {
        self.with_channel_data(protocol::LIVE, dir, protocol::LIVE_MOVES, query.as_bytes()).map(|(channel, _)| LiveQuery { channel })
    }

    /// A shared memory object in the file service's /shm (J59, POSIX
    /// shm_open): `name` one name, no '/'; `flags` protocol::SHM_CREATE,
    /// SHM_EXCLUSIVE, SHM_WRITE; `mode` its permission bits if made.
    /// Returns its size (0 until `shm_size`), its mode, its id (which
    /// object of that name: `shm_size` brings it back), and - once sized
    /// - the object, writable only if SHM_WRITE was asked.
    pub fn shm_open(&self, name: &str, flags: u64, mode: u32) -> Result<ShmOpened, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let mut object = [0 as Handle; 1];
        let request = Request { op: protocol::SHM_OPEN, name, number: flags, data: &mode.to_le_bytes() };
        let (n, count) = exchange_for(self.requests, self.patience, request, &[], &mut reply, &mut object)?;
        if n < protocol::STAT_SIZE || count > 1 {
            close_all(&object[..count]);
            return Err(FileError::Refused(Status::BadRequest));
        }
        let size = u64::from_le_bytes(reply[1..9].try_into().expect("8 bytes"));
        let meta = protocol::meta(&reply[1..1 + n]);
        let id = protocol::stamp(&reply[1..1 + n]);
        Ok(ShmOpened { size, mode: meta.mode, id, object: (count == 1).then_some(object[0]) })
    }

    /// A shared memory object's size set, once (J59, ftruncate): the
    /// object, made now, zero-filled, writable. `id` is its `shm_open`'s:
    /// NotFound if the name is now another object's.
    pub fn shm_size(&self, name: &str, id: u64, size: u64) -> Result<Handle, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let mut object = [0 as Handle; 1];
        let request = Request { op: protocol::SHM_SIZE, name, number: size, data: &id.to_le_bytes() };
        let (n, count) = exchange_for(self.requests, self.patience, request, &[], &mut reply, &mut object)?;
        if count != 1 || n < 8 {
            close_all(&object[..count]);
            return Err(FileError::Refused(Status::BadRequest));
        }
        Ok(object[0])
    }

    /// A shared memory object's name removed (J59, shm_unlink): the
    /// object stays for whoever holds it.
    pub fn shm_unlink(&self, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        exchange(self.requests, self.patience, Request::new(protocol::SHM_UNLINK, name, 0), &[], &mut reply).map(|_| ())
    }

    /// A named AF_UNIX socket bound at `path` (unix-named-1, SOCK_BIND):
    /// its node made, where this program's channel may make a file, and
    /// the listener's port given to the service. `kind` is
    /// protocol::SOCK_TYPE_STREAM or SOCK_TYPE_SEQPACKET, `mode` the
    /// node's permission bits, `pid` this program's (said to whoever
    /// connects, as a claim). Returns this end of the port: each
    /// connection comes on it as a SOCK_CONNECTION message bringing the
    /// connector's end. Exists for a name in use; NotSupported where the
    /// store has no socket nodes. A symbolic link as the last name is
    /// not followed (Exists, as Linux's EADDRINUSE). Asked on this
    /// program's own twin of the root (`socket_exchange`): Busy if the
    /// service will not make one. So is `sock_connect`.
    pub fn sock_bind(&self, path: &str, kind: u64, mode: u32, pid: u32) -> Result<Handle, FileError> {
        let mut data = [0u8; 8];
        data[..4].copy_from_slice(&mode.to_le_bytes());
        data[4..].copy_from_slice(&pid.to_le_bytes());
        self.with_made_channel(protocol::SOCK_BIND, path, kind, &data, crate::channel_create).map(|(port, _, _)| port)
    }

    /// A connection to the named socket at `path` (unix-named-1,
    /// SOCK_CONNECT), if this program's channel may write that node:
    /// this end of a new channel - a stream channel if `stream`, plain
    /// otherwise - whose other end the listener's port is given, and the
    /// listener's pid as its library said it. Refused for no listener
    /// there (ECONNREFUSED), WrongType for another type, WouldBlock if
    /// its queue is full. Symbolic links on the way are followed.
    pub fn sock_connect(&self, path: &str, kind: u64, pid: u32, stream: bool) -> Result<(Handle, u32), FileError> {
        let make = if stream { crate::channel_create_stream } else { crate::channel_create };
        let (ours, reply, _) = self.with_made_channel(protocol::SOCK_CONNECT, path, kind, &pid.to_le_bytes(), make)?;
        let listener = reply.get(..4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        Ok((ours, listener))
    }

    /// How big the volume `path` is on is, and how much room is left
    /// (K227). NotSupported where the service cannot say (files in
    /// memory, /proc).
    pub fn space(&self, path: &str) -> Result<Space, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(protocol::SPACE, path, 0, &[], &mut reply)?;
        Space::decode(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// The attributes indexed on the volume `path` is on, and the type
    /// each index holds.
    pub fn indexes(&self, path: &str) -> Result<Vec<(String, u32)>, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(protocol::INDEXES, path, 0, &[], &mut reply)?;
        Ok(protocol::index_entries(&reply[1..=n]).map(|(name, kind)| (String::from(name), kind)).collect())
    }

    /// Indexes the attribute `name` of type `kind` on the volume `path`
    /// is on: every file with one of that type is found by a query from
    /// then on, those that have one already too. Exists if it is.
    pub fn make_index(&self, path: &str, name: &str, kind: u32) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::MKINDEX, path, u64::from(kind), name.as_bytes(), &mut reply).map(|_| ())
    }

    /// Drops the index of the attribute `name` on the volume `path` is
    /// on. NoAttribute if there is none.
    pub fn remove_index(&self, path: &str, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::RMINDEX, path, 0, name.as_bytes(), &mut reply).map(|_| ())
    }

    /// A scrub of the volume `path` is on (J116): each metadata block
    /// read with its copy, and the bad one of a pair written again from
    /// the good one. Waits until it is done, up to `patience` ticks (a
    /// big volume takes longer than a request's usual wait): pairs read,
    /// mended, lost, unknown. NotSupported where there are no copies.
    pub fn scrub(&self, path: &str, patience: u64) -> Result<[u64; 4], FileError> {
        let (channel, sent, _) = self.route(path);
        let mut reply = MessageBuffer::zeroed();
        let n = exchange(channel, patience, Request::new(protocol::SCRUB, &sent, 0), &[], &mut reply)?;
        protocol::scrub_counts(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// Every free block of the volume `path` is on told to its disk
    /// (fstools-1: `fstrim`), but those a tree a crash could come back to
    /// reaches. Waits until it is done, up to `patience` ticks: how many.
    pub fn trim(&self, path: &str, patience: u64) -> Result<u64, FileError> {
        let (channel, sent, _) = self.route(path);
        let mut reply = MessageBuffer::zeroed();
        let n = exchange(channel, patience, Request::new(protocol::TRIM, &sent, 0), &[], &mut reply)?;
        protocol::number(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// The free space of the volume `path` is on wiped (k184-rest-1, TRIM
    /// with TRIM_ZEROES): every free block written with zeroes, after a
    /// commit that leaves no tree a crash could come back to reaching
    /// what was removed. Waits until it is done, up to `patience` ticks:
    /// how many blocks. A file service that answers as a trim did not
    /// wipe: NotSupported, never a count.
    pub fn wipe(&self, path: &str, patience: u64) -> Result<u64, FileError> {
        let (channel, sent, _) = self.route(path);
        let mut reply = MessageBuffer::zeroed();
        let n = exchange(channel, patience, Request::new(protocol::TRIM, &sent, protocol::TRIM_ZEROES), &[], &mut reply)?;
        match (reply.get(1..9).and_then(protocol::number), reply.get(9..17).and_then(protocol::number)) {
            (Some(written), Some(protocol::WIPED)) if n == 16 => Ok(written),
            _ => Err(FileError::Refused(Status::NotSupported)),
        }
    }

    /// The quotas of the volume `path` is on (fstools-1): `owner`'s, or
    /// every owner's - each owner with its limits in blocks and files and
    /// the blocks and files it uses.
    pub fn quotas(&self, path: &str, owner: Option<u32>) -> Result<Vec<(u32, [u64; 4])>, FileError> {
        let number = owner.map_or(protocol::ALL_OWNERS, u64::from);
        let mut reply = MessageBuffer::zeroed();
        let n = self.call_with(protocol::QUOTA_GET, path, number, &[], &mut reply)?;
        Ok(protocol::quota_records(&reply[1..=n]).collect())
    }

    /// A snapshot (J114, snap-3) of the volume `path` is on, taken as
    /// `name`. Only on the channel that may change files (as `grow`).
    pub fn snapshot_take(&self, path: &str, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::SNAPSHOT, path, protocol::SNAP_TAKE, name.as_bytes(), &mut reply).map(|_| ())
    }

    /// The snapshots of the volume `path` is on, by name.
    pub fn snapshots(&self, path: &str) -> Result<Vec<String>, FileError> {
        self.snap_names(protocol::SNAPSHOT, path)
    }

    /// The snapshot `name` of the volume `path` is on deleted.
    pub fn snapshot_delete(&self, path: &str, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::SNAPSHOT, path, protocol::SNAP_DELETE, name.as_bytes(), &mut reply).map(|_| ())
    }

    /// Per-user keys (K184, k184-2), the log-in's: the 16-byte id of the
    /// volume `path` is on - what keyd derives a user's key for.
    /// NotSupported on a volume made without per-user keys.
    pub fn user_key_volume(&self, path: &str) -> Result<[u8; 16], FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call_with(protocol::USER_KEY, path, protocol::USER_KEY_VOLUME, &[], &mut reply)?;
        reply.get(1..=n).and_then(|id| id.try_into().ok()).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// `user`'s key (from keyd's VolumeKey) given to the volume `path` is
    /// on: their files open. The request's copy of the key is wiped.
    pub fn user_key_add(&self, path: &str, user: u16, key: &[u8; 32]) -> Result<(), FileError> {
        let mut data = [0u8; 34];
        data[..2].copy_from_slice(&user.to_le_bytes());
        data[2..].copy_from_slice(key);
        let mut reply = MessageBuffer::zeroed();
        let done = self.call_with(protocol::USER_KEY, path, protocol::USER_KEY_ADD, &data, &mut reply).map(|_| ());
        crypto::ct::wipe(&mut data);
        done
    }

    /// As `user_key_add`, the session held by `held` (k184-rest-1): the
    /// file service keeps it, and when its other end closes - the log-out,
    /// or the session's program gone without one - the session is counted
    /// out. The answer is the session's number, for
    /// `user_key_remove_session`. `held` is given away whatever happens.
    pub fn user_key_add_held(&self, path: &str, user: u16, key: &[u8; 32], held: Handle) -> Result<u32, FileError> {
        let mut data = [0u8; 34];
        data[..2].copy_from_slice(&user.to_le_bytes());
        data[2..].copy_from_slice(key);
        let mut reply = MessageBuffer::zeroed();
        let (channel, sent, _) = self.route(path);
        let done = exchange(channel, self.patience, Request { op: protocol::USER_KEY, name: &sent, number: protocol::USER_KEY_ADD, data: &data }, &[held], &mut reply);
        crypto::ct::wipe(&mut data);
        let n = done?;
        reply.get(1..=n).and_then(|id| <[u8; 4]>::try_from(id).ok()).map(u32::from_le_bytes).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// Session `session` of `user`'s counted out (k184-rest-1): their key
    /// let go if it was the last; its hold closed by the file service.
    pub fn user_key_remove_session(&self, path: &str, user: u16, session: u32) -> Result<(), FileError> {
        let mut data = [0u8; 6];
        data[..2].copy_from_slice(&user.to_le_bytes());
        data[2..].copy_from_slice(&session.to_le_bytes());
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::USER_KEY, path, protocol::USER_KEY_REMOVE, &data, &mut reply).map(|_| ())
    }

    /// `user`'s key let go: their files are locked until it is given again.
    pub fn user_key_remove(&self, path: &str, user: u16) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::USER_KEY, path, protocol::USER_KEY_REMOVE, &user.to_le_bytes(), &mut reply).map(|_| ())
    }

    /// The directory `path` given `user`'s key (0: none, an empty one
    /// only): what is made in it takes it. One with files in it (a home
    /// made before per-user keys, k184-wipe-1) is sealed with the key file
    /// by file by the file service, which needs the key loaded: true if
    /// that was begun (or is under way). A service from before answers
    /// nothing: false.
    pub fn user_key_set(&self, path: &str, user: u16) -> Result<bool, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call_with(protocol::USER_KEY, path, protocol::USER_KEY_SET, &user.to_le_bytes(), &mut reply)?;
        // n counts the payload, after the status byte.
        Ok(n >= 1 && reply[1] == 1)
    }

    /// A writable clone `name` of the snapshot `snapshot` (snap-3).
    pub fn clone_make(&self, path: &str, snapshot: &str, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::CLONE, path, protocol::SNAP_TAKE, &protocol::text8s(&[snapshot, name]), &mut reply).map(|_| ())
    }

    /// The writable clones of the volume `path` is on, by name.
    pub fn clones(&self, path: &str) -> Result<Vec<String>, FileError> {
        self.snap_names(protocol::CLONE, path)
    }

    /// The clone `name` deleted.
    pub fn clone_delete(&self, path: &str, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call_with(protocol::CLONE, path, protocol::SNAP_DELETE, name.as_bytes(), &mut reply).map(|_| ())
    }

    /// The volume `path` is on rolled back to the snapshot `name` (snap-3),
    /// the live tree kept as `keep` - Some("") a name from the time - or
    /// not (None): the name it was kept by.
    pub fn roll_back(&self, path: &str, name: &str, keep: Option<&str>) -> Result<Option<String>, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let number = if keep.is_some() { 0 } else { protocol::ROLLBACK_NO_KEEP };
        let data = protocol::text8s(&[name, keep.unwrap_or("")]);
        let n = self.call_with(protocol::ROLLBACK, path, number, &data, &mut reply)?;
        let kept = core::str::from_utf8(&reply[1..=n]).map_err(|_| FileError::Refused(Status::BadRequest))?;
        Ok((!kept.is_empty()).then(|| String::from(kept)))
    }

    /// The snapshots of the volume `path` is on, each with when it was
    /// taken (j114-rest-1): nanoseconds since 1970, 0 if not known.
    pub fn snapshots_timed(&self, path: &str) -> Result<Vec<(String, u64)>, FileError> {
        self.snap_timed(protocol::SNAPSHOT, path)
    }

    /// The writable clones, each with when it was made.
    pub fn clones_timed(&self, path: &str) -> Result<Vec<(String, u64)>, FileError> {
        self.snap_timed(protocol::CLONE, path)
    }

    /// SNAP_LIST_TIMED; of a service from before it (BadRequest), the
    /// names alone, their times not known (0).
    fn snap_timed(&self, op: u8, path: &str) -> Result<Vec<(String, u64)>, FileError> {
        let mut reply = MessageBuffer::zeroed();
        match self.call_with(op, path, protocol::SNAP_LIST_TIMED, &[], &mut reply) {
            Ok(n) => {
                let list = protocol::timed_list(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))?;
                Ok(list.into_iter().map(|(name, time)| (String::from(name), time)).collect())
            }
            Err(FileError::Refused(Status::BadRequest)) => Ok(self.snap_names(op, path)?.into_iter().map(|name| (name, 0)).collect()),
            Err(error) => Err(error),
        }
    }

    fn snap_names(&self, op: u8, path: &str) -> Result<Vec<String>, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call_with(op, path, protocol::SNAP_LIST, &[], &mut reply)?;
        let names = protocol::text8_list(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))?;
        Ok(names.into_iter().map(String::from).collect())
    }

    /// An owner's limits on the volume `path` is on (fstools-1): in blocks
    /// and in files, 0 for none.
    pub fn set_quota(&self, path: &str, owner: u32, blocks: u64, files: u64) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        let data = [blocks.to_le_bytes(), files.to_le_bytes()].concat();
        self.call_with(protocol::QUOTA_SET, path, u64::from(owner), &data, &mut reply).map(|_| ())
    }

    /// The volume `path` is on made bigger (fstools-1: `growfs`): to
    /// `blocks`, or to what its disk holds. The old count and the new.
    pub fn grow(&self, path: &str, blocks: Option<u32>, patience: u64) -> Result<(u64, u64), FileError> {
        self.resize(path, blocks.map_or(0, u64::from), &[], patience)
    }

    /// The volume `path` is on made smaller, online (shrink-1): to
    /// `blocks`, what is past them moved below. The old count and the new.
    /// Full if what it holds does not fit.
    pub fn shrink(&self, path: &str, blocks: u32, patience: u64) -> Result<(u64, u64), FileError> {
        self.resize(path, u64::from(blocks), protocol::RESIZE_SMALLER, patience)
    }

    fn resize(&self, path: &str, number: u64, data: &[u8], patience: u64) -> Result<(u64, u64), FileError> {
        let (channel, sent, _) = self.route(path);
        let mut reply = MessageBuffer::zeroed();
        let n = exchange(channel, patience, Request { op: protocol::RESIZE, name: &sent, number, data }, &[], &mut reply)?;
        let payload = &reply[1..=n];
        match (protocol::number(payload), payload.get(8..).and_then(protocol::number)) {
            (Some(old), Some(new)) => Ok((old, new)),
            _ => Err(FileError::Refused(Status::BadRequest)),
        }
    }

    /// What the symbolic link at `path` points to.
    pub fn read_link(&self, path: &str) -> Result<String, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(protocol::READLINK, path, 0, &[], &mut reply)?;
        Ok(String::from_utf8_lossy(&reply[1..=n]).into_owned())
    }

    /// As `stat`, and when it last changed: its change stamp, a number
    /// that only grows (fileserver's protocol::STAT). 0 for a directory.
    pub fn stat_stamped(&self, path: &str) -> Result<(Kind, u64, u64), FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(protocol::STAT, path, 0, &[], &mut reply)?;
        let (kind, size) = protocol::stat(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))?;
        Ok((kind, size, protocol::stamp(&reply[1..=n])))
    }

    /// As `stat_stamped`, and the time of that change: nanoseconds since
    /// 1970, or 0 if the service does not know it (a directory, a file
    /// not changed since TaajFS version 6, the memory store).
    pub fn stat_timed(&self, path: &str) -> Result<(Kind, u64, u64, u64), FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(protocol::STAT, path, 0, &[], &mut reply)?;
        let payload = &reply[1..=n];
        let (kind, size) = protocol::stat(payload).ok_or(FileError::Refused(Status::BadRequest))?;
        Ok((kind, size, protocol::stamp(payload), protocol::time(payload)))
    }

    /// Marks the file `name` changed now, as `touch` does: a new, higher
    /// stamp, and nothing in it changed.
    pub fn touch(&self, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(protocol::TOUCH, name, 0, &[], &mut reply).map(|_| ())
    }

    /// The size of the file `name`. A directory has none.
    pub fn size(&self, name: &str) -> Result<u64, FileError> {
        match self.stat(name)? {
            (Kind::File, size) => Ok(size),
            (Kind::Directory, _) => Err(FileError::Refused(Status::IsDirectory)),
            (Kind::Symlink, _) => Err(FileError::Refused(Status::Link)),
            (Kind::Socket, _) => Err(FileError::Refused(Status::NotSupported)),
        }
    }

    /// Makes an empty directory, in a directory that is already there.
    pub fn make_directory(&self, path: &str) -> Result<(), FileError> {
        let (_, _, mount) = self.route(path);
        if mount {
            return Err(FileError::Refused(Status::Exists));
        }
        let mut reply = MessageBuffer::zeroed();
        self.call(protocol::MKDIR, path, 0, &[], &mut reply).map(|_| ())
    }

    /// Whether this channel is for reading only.
    pub fn read_only(&self) -> Result<bool, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = exchange(self.requests, self.patience, Request::new(protocol::ACCESS, "", 0), &[], &mut reply)?;
        Ok(n == 1 && reply[1] == 1)
    }

    /// Whose view this channel is (K108; publishers-1): the home the
    /// file service keeps with it ("home/NAME"), or None - the whole
    /// disk, or a service that does not tell (protocol::ACCESS_VIEW).
    pub fn view_home(&self) -> Result<Option<String>, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = exchange(self.requests, self.patience, Request::new(protocol::ACCESS, "", protocol::ACCESS_VIEW), &[], &mut reply)?;
        // The payload is reply[1..=n] (as `read_only` reads it): the
        // ACCESS byte, the view byte, then the home.
        if n < 2 || reply[2] != 1 {
            return Ok(None);
        }
        Ok(core::str::from_utf8(&reply[3..=n]).ok().map(String::from))
    }

    /// Asks the service to answer nothing for `ticks` - a test of what
    /// its clients do meanwhile. This request itself is answered.
    pub fn stall(&self, ticks: u64) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        exchange(self.requests, self.patience, Request::new(protocol::STALL, "", ticks), &[], &mut reply).map(|_| ())
    }

    /// Asks the service to let go of what it keeps only to save reads -
    /// every clean block of its cache, the copies it kept for MAP - and
    /// give their pages back (DROP_CACHE, fs-cache-2): the bytes given
    /// back. Refused on a channel for reading only.
    pub fn drop_cache(&self) -> Result<u64, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = exchange(self.requests, self.patience, Request::new(protocol::DROP_CACHE, "", 0), &[], &mut reply)?;
        protocol::number(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// Gives what `from` names the path `to` instead: a new name, a
    /// new directory, or both. A directory moves with all that is in
    /// it. What `to` already names is replaced, in the same commit, as
    /// POSIX's rename does (TaajFS version 6, entry 101): a file by a
    /// file, an empty directory by a directory. A file onto a directory
    /// is refused (IsDirectory), a directory onto a file too
    /// (NotDirectory), and onto a directory that is not empty
    /// (NotEmpty). Both must be under the same mount (CrossMount, as
    /// Unix's EXDEV), and neither may be a mount (MountPoint, EBUSY): a
    /// request goes to one directory.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), FileError> {
        let (channel, from, from_mount) = self.route(from);
        let (other, to, to_mount) = self.route(to);
        // A mount point first, as Linux answers: EBUSY wherever it was
        // to go.
        if from_mount || to_mount {
            return Err(FileError::Refused(Status::MountPoint));
        }
        if channel != other {
            return Err(FileError::Refused(Status::CrossMount));
        }
        // Both on one channel, so on one service: sent on the private
        // root where it may go (both names are the root's then too).
        let channel = self.privately(channel, protocol::RENAME, 0, &from);
        let mut reply = MessageBuffer::zeroed();
        let request = Request { op: protocol::RENAME, name: &from, number: 0, data: to.as_bytes() };
        exchange(channel, self.patience, request, &[], &mut reply).map(|_| ())
    }

    /// Gives the file `from` names a second name, `to` (J109): one file
    /// under both from then on. Both on one file service (CrossMount, as
    /// Linux's EXDEV); a mount point is a directory (IsDirectory) and a
    /// name in use (Exists). Not a directory; and where the store has no
    /// hard links (FAT, /tmp's memory): NotPermitted.
    pub fn link(&self, from: &str, to: &str) -> Result<(), FileError> {
        let (channel, from, from_mount) = self.route(from);
        let (other, to, to_mount) = self.route(to);
        if from_mount {
            return Err(FileError::Refused(Status::IsDirectory));
        }
        if to_mount {
            return Err(FileError::Refused(Status::Exists));
        }
        if channel != other {
            return Err(FileError::Refused(Status::CrossMount));
        }
        let channel = self.privately(channel, protocol::LINK, 0, &from);
        let mut reply = MessageBuffer::zeroed();
        let request = Request { op: protocol::LINK, name: &from, number: 0, data: to.as_bytes() };
        exchange(channel, self.patience, request, &[], &mut reply).map(|_| ())
    }

    /// The whole path, from the root, that `name` means here ("" is
    /// the root).
    pub fn resolve(&self, name: &str) -> String {
        self.path(name)
    }

    /// Removes the file, or empty directory, `name`. Not a mount
    /// (MountPoint): unmount it first.
    pub fn remove(&self, name: &str) -> Result<(), FileError> {
        self.remove_with(name, protocol::REMOVE_COMMIT)
    }

    /// `remove`, held as a write is where the file service can make it
    /// again after its own crash (fs-meta-1): answered before its commit,
    /// on the disk within 50 ms or at the next fsync or other change -
    /// POSIX's unlink, which promises no more until the directory's
    /// fsync. libc's unlink and rmdir; `remove` (on the disk before its
    /// answer) for a program that orders other steps after it.
    pub fn remove_held(&self, name: &str) -> Result<(), FileError> {
        self.remove_with(name, 0)
    }

    /// `remove_held`, only if `name` itself is not a directory (a
    /// symbolic link is removed as itself): IsDirectory if it is, and
    /// nothing removed - checked by the service in the same request
    /// (fs-small-1, protocol::REMOVE_KIND with REMOVE_FILE); by a look
    /// first on a service from before it. libc's unlink.
    pub fn remove_file_held(&self, name: &str) -> Result<(), FileError> {
        self.remove_kind(name, protocol::REMOVE_FILE)
    }

    /// `remove_held`, only if `name` is a directory: NotDirectory if not
    /// (protocol::REMOVE_KIND with REMOVE_DIRECTORY). libc's rmdir.
    pub fn remove_directory_held(&self, name: &str) -> Result<(), FileError> {
        self.remove_kind(name, protocol::REMOVE_DIRECTORY)
    }

    /// REMOVE_KIND with `kind`, or - on a service from before it, which
    /// refuses it - an lstat and a plain REMOVE (`fileserver::remove_kinded`).
    /// Which service: the channel the name's way starts on.
    fn remove_kind(&self, name: &str, kind: u64) -> Result<(), FileError> {
        let (way, _, mount) = self.route(name);
        if mount {
            return Err(FileError::Refused(Status::MountPoint));
        }
        let channel = way.channel;
        let now = crate::monotonic_ns();
        let before = self.kind_refused.try_lock().is_some_and(|mut refused| {
            refused.retain(|&(_, until)| until > now);
            refused.iter().any(|&(refusing, _)| refusing == channel)
        });
        let (answered, from_before) = fileserver::remove_kinded(
            kind,
            before,
            || {
                let mut reply = MessageBuffer::zeroed();
                self.call(protocol::REMOVE_KIND, name, kind, &[], &mut reply).map(|_| ())
            },
            || self.lstat(name).map(|(found, _)| found),
            || self.remove_with(name, 0),
            |error| match error {
                FileError::Refused(status) => Some(*status),
                _ => None,
            },
            FileError::Refused,
        );
        if from_before && !before {
            if let Some(mut refused) = self.kind_refused.try_lock() {
                refused.retain(|&(refusing, _)| refusing != channel);
                if refused.len() >= KIND_REFUSED_MAX {
                    refused.remove(0);
                }
                refused.push((channel, now.saturating_add(KIND_REFUSED_FOR)));
            }
        }
        answered
    }

    fn remove_with(&self, name: &str, number: u64) -> Result<(), FileError> {
        let (_, _, mount) = self.route(name);
        if mount {
            return Err(FileError::Refused(Status::MountPoint));
        }
        let mut reply = MessageBuffer::zeroed();
        self.call(protocol::REMOVE, name, number, &[], &mut reply).map(|_| ())
    }

    /// Removes the file `name` and wipes its bytes (k184-wipe-1, `rm
    /// --wipe`, for key material): the file service writes zeroes over
    /// the free space in steps from now on, and a crash leaves that owed
    /// to the next mount. What was done; `Wipe::NotWiped` from a file
    /// service that only removed it (one from before this).
    pub fn remove_wiped(&self, name: &str) -> Result<Wipe, FileError> {
        let (_, _, mount) = self.route(name);
        if mount {
            return Err(FileError::Refused(Status::MountPoint));
        }
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(protocol::REMOVE, name, protocol::REMOVE_WIPED, &[], &mut reply)?;
        // n counts the payload, after the status byte: WIPED, then one.
        if n < 9 || reply[1..9] != protocol::WIPED.to_le_bytes() {
            return Ok(Wipe::NotWiped);
        }
        Ok(match reply[9] {
            protocol::WIPE_OWED => Wipe::Owed,
            protocol::WIPE_STILL_REACHED => Wipe::StillReached,
            protocol::WIPE_SEALED => Wipe::Sealed,
            _ => Wipe::NotWiped,
        })
    }
}

/// What a wiped removal did (`Files::remove_wiped`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wipe {
    /// Removed; the free space being written with zeroes.
    Owed,
    /// Removed and the wipe begun, but another name of the file or a
    /// snapshot still holds its bytes: the wipe does not reach them.
    StillReached,
    /// Removed only, on an encrypted disk: its free blocks hold nothing
    /// readable without the disk's key.
    Sealed,
    /// Removed, not wiped: the file service did not say it wiped.
    NotWiped,
}

/// Closes each of `handles`, for when they are not wanted any more and
/// a failure to close would change nothing.
fn close_all(handles: &[Handle]) {
    for &handle in handles {
        let _ = crate::close(handle);
    }
}

/// Writes `data` at `offset` (or protocol::APPEND) in what `name` names
/// on `channel`: a whole path on a service's channel, "" on a file's.
/// Returns the file's size afterwards.
fn write_at(channel: Way, patience: u64, name: &str, offset: u64, data: &[u8]) -> Result<u64, FileError> {
    if name.len() > protocol::NAME_MAX {
        return Err(FileError::Refused(Status::BadName));
    }
    // Pieces sent several at a time, their answers taken after: each on
    // an answer channel of its own, never in place (one at a time).
    if data.len() > protocol::write_max(name) {
        return write_through_memory(channel.channel, patience, name, offset, data);
    }
    let mut reply = MessageBuffer::zeroed();
    let mut size = None;
    let mut offset = offset;
    // At least one request, so an empty write still creates the file.
    let mut chunks = data.chunks(protocol::write_max(name).max(1));
    let first: &[u8] = chunks.next().unwrap_or(&[]);
    for chunk in core::iter::once(first).chain(chunks) {
        let request = Request { op: protocol::WRITE, name, number: offset, data: chunk };
        let n = exchange(channel, patience, request, &[], &mut reply)?;
        size = protocol::number(&reply[1..=n]);
        if offset != protocol::APPEND {
            offset += chunk.len() as u64;
        }
    }
    size.ok_or(FileError::Refused(Status::BadRequest))
}

/// One READ_INTO_AT: `name`'s bytes from `offset` into `memory`'s first
/// `length` bytes (at most READ_INTO_MAX). Returns how many came, fewer
/// at the end of the file.
fn read_into_at(channel: Way, patience: u64, name: &str, offset: u64, memory: Handle, length: usize) -> Result<usize, FileError> {
    let place = [0u64.to_le_bytes(), (length as u64).to_le_bytes()].concat();
    let request = Request { op: protocol::READ_INTO_AT, name, number: offset, data: &place };
    let mut reply = MessageBuffer::zeroed();
    let n = crate::duplicate(memory, crate::rights::READ | crate::rights::WRITE | crate::rights::TRANSFER)
        .map_err(FileError::Unreachable)
        .and_then(|lent| exchange(channel, patience, request, &[lent], &mut reply))?;
    if n < 8 {
        return Err(FileError::Refused(Status::BadRequest));
    }
    Ok((u64::from_le_bytes(reply[1..9].try_into().expect("8 bytes")) as usize).min(length))
}

/// Whether a READ_INTO_AT's failure says the service does not know it:
/// BadRequest or NotSupported; or the answer's channel closed, as a
/// file service from before READ_INTO_AT does with a request with a
/// memory object it does not know. (If the service is gone instead, the
/// READ the caller falls back on says so.)
fn not_known(error: &FileError) -> bool {
    matches!(error, FileError::Refused(Status::BadRequest | Status::NotSupported) | FileError::Unreachable(_))
}

/// A memory object an open file's big reads come through (READ_INTO_AT,
/// fread-big-1), kept between them: made at the first read of more than
/// a message, made again bigger for a bigger one - the largest asked
/// for, at most READ_INTO_MAX - and let go when this is dropped. An
/// object's frames are made and zeroed whole, so it is made once, not
/// for every read. It also remembers a service that does not know
/// READ_INTO_AT, so that is found out once.
pub struct ReadWindow {
    memory: Handle,
    base: *mut u8,
    size: usize,
    /// None until a READ_INTO_AT is answered or refused: whether the
    /// service knows it.
    known: Option<bool>,
}

// SAFETY: the mapping is this program's, whichever thread holds the
// window; it is only touched through &mut self.
unsafe impl Send for ReadWindow {}

impl ReadWindow {
    pub const fn new() -> ReadWindow {
        ReadWindow { memory: 0, base: core::ptr::null_mut(), size: 0, known: None }
    }

    /// How big the object is now: 0 before the first big read.
    pub fn size(&self) -> usize {
        self.size
    }

    /// At least `length` bytes (at most READ_INTO_MAX), made and mapped
    /// now: a caller that must not make memory later (swapd, at its
    /// start) makes it first.
    pub fn reserve(&mut self, length: usize) -> Result<(), FileError> {
        self.ensure(length.min(protocol::READ_INTO_MAX))
    }

    /// At least `length` bytes (at most READ_INTO_MAX), mapped to read.
    fn ensure(&mut self, length: usize) -> Result<(), FileError> {
        if self.size >= length {
            return Ok(());
        }
        self.release();
        let memory = crate::memory_create(length as u64).map_err(FileError::Unreachable)?;
        match crate::memory_map(memory, false) {
            Ok(base) => {
                (self.memory, self.base, self.size) = (memory, base, length);
                Ok(())
            }
            Err(error) => {
                let _ = crate::close(memory);
                Err(FileError::Unreachable(error))
            }
        }
    }

    fn release(&mut self) {
        if self.memory != 0 {
            let _ = crate::memory_unmap(self.base);
            let _ = crate::close(self.memory);
        }
        (self.memory, self.base, self.size) = (0, core::ptr::null_mut(), 0);
    }
}

impl Default for ReadWindow {
    fn default() -> ReadWindow {
        ReadWindow::new()
    }
}

impl Drop for ReadWindow {
    fn drop(&mut self) {
        self.release();
    }
}

/// What a file's OPEN was answered (fs-pages-2): its size, at a tag of
/// the changes table (j115-rest-1) - the file as it was at that number
/// or later. While `valid(path, tag)` holds, nothing that changes the
/// file has been made since: no write, truncate, rename of it or of a
/// directory above, no link to it, no writable shared mapping of it
/// (the service pins those), nothing marked `all` - every one marks a
/// slot this checks, before it is made. So the file is the one opened,
/// at `path` still, `size` bytes, and its shared object's pages are its
/// bytes. Only for a file with one name, opened on the private root:
/// a change through another name marks that name only.
struct Opened {
    /// Holds the table mapped for as long as this is kept; its answers
    /// take what this file's writes are answered (`write`).
    root: Arc<PrivateRoot>,
    table: fileserver::changes::Table,
    path: String,
    tag: u64,
    size: u64,
    /// The tag of the last answer this file's writes kept (fs-meta-1),
    /// `tag` before the first: the path named this file then.
    written: AtomicU64,
    /// The whole file, as its OPEN's answer carried it (fs-meta-1,
    /// `open::FIRST`): reads answered from it while `still`.
    first: Option<Vec<u8>>,
    /// The OPEN's number, as it was asked (fs-cache-1): what the file
    /// allows, for whether it may be parked and taken back
    /// (`changes::reopens_as`).
    flags: u64,
    /// The OPEN's answer, the file's STAT (fs-cache-1): an open taken
    /// back from the parked files is answered it again.
    payload: Vec<u8>,
}

impl Opened {
    /// From an OPEN's answer (`payload`, a STAT's), kept at `tag` for
    /// `path`: a plain file with one name, or nothing.
    /// `first`: the bytes the answer carried after the STAT (`open::FIRST`),
    /// kept only if they are the whole file.
    /// `flags`: the OPEN's number as it was asked.
    fn of(root: &Arc<PrivateRoot>, table: fileserver::changes::Table, path: &str, tag: u64, flags: u64, payload: &[u8], first: &[u8]) -> Option<Box<Opened>> {
        let (kind, size) = protocol::stat(payload)?;
        // Without its metadata the answer says nothing of its names
        // (`meta` would say one): not kept, as `Answers::keep` keeps none.
        if payload.len() < protocol::STAT_SIZE_META || !fileserver::changes::shares_reads(kind, protocol::meta(payload).links) {
            return None;
        }
        let first = (!first.is_empty() && first.len() as u64 == size).then(|| first.to_vec());
        // The STAT kept only for a file that may be parked.
        let payload = if fileserver::changes::reopens_as(flags) && first.is_some() { payload.to_vec() } else { Vec::new() };
        Some(Box::new(Opened { root: Arc::clone(root), table, path: String::from(path), tag, size, written: AtomicU64::new(tag), first, flags, payload }))
    }

    /// Whether the file may be parked when the program closes it
    /// (fs-cache-1, `changes::parks`).
    fn parks(&self) -> bool {
        let (kind, _) = protocol::stat(&self.payload).unwrap_or((Kind::Directory, 0));
        fileserver::changes::parks(self.flags, kind, protocol::meta(&self.payload).links, self.first.is_some())
    }

    /// Nothing about the file changed since its OPEN was answered.
    fn still(&self) -> bool {
        self.table.valid(&self.path, self.tag)
    }

    /// One WRITE (of at most `write_max("")` bytes) on `way`, its answer -
    /// from a service from fs-meta-1 on, the file's STAT after it - kept
    /// as the answer to a STAT of the path (as `Files::stat` asks, with
    /// either number), tagged with the table's count after it
    /// (`changes::write_tag`). Only if the path named this file until
    /// then - unmarked since this file's last kept answer, read after
    /// `before`, so a rename or a remove of it is seen - and the count
    /// moved by the write's own mark alone: then the answer is what a
    /// STAT asked after it would be.
    fn write(&self, way: Way, patience: u64, offset: u64, data: &[u8]) -> Result<u64, FileError> {
        let before = self.table.seq();
        let named = self.table.valid(&self.path, self.written.load(Ordering::Acquire));
        let mut reply = MessageBuffer::zeroed();
        let done = exchange(way, patience, Request { op: protocol::WRITE, name: "", number: offset, data }, &[], &mut reply);
        let after = self.table.seq();
        let size = done.as_ref().ok().and_then(|&n| protocol::number(&reply[1..=n]));
        if let (true, Some(tag), Some(_)) = (named, fileserver::changes::write_tag(before, after), size) {
            // A STAT with its metadata, from a service from fs-meta-1 on
            // (one from before answers the size alone: nothing kept). The
            // service sends one only when its size is the written size.
            if done.as_ref().is_ok_and(|&n| n >= protocol::STAT_SIZE_META) {
                for stat in [0, protocol::STAT_FOLLOW] {
                    self.root.kept.keep(&self.path, stat, tag, &done, &reply);
                }
                self.written.fetch_max(tag, Ordering::AcqRel);
            }
        }
        done?;
        size.ok_or(FileError::Refused(Status::BadRequest))
    }
}

/// A closed file kept open (fs-cache-1, `fileserver::changes::Parked`):
/// its channel, and what its OPEN was answered - which holds its private
/// root, so the root is the same one for as long as it is parked
/// (`Arc::ptr_eq`, never an address another root could take).
struct ParkedFile {
    /// 0 once `before_wait` has closed it in place: only to let go of.
    channel: Handle,
    opened: Box<Opened>,
}

/// The files this program closed and the client keeps open (fs-cache-1):
/// a small file read whole, opened only to read, on a private root - an
/// open of the same path asked the same way takes it back with no
/// message while the table of changes says nothing about it changed
/// (`fileserver::changes`, "Closed files kept open", for the rules and
/// why they are enough). One list for the program, so that a wait in any
/// thread finds them all (`before_wait`). Its lock is only ever tried:
/// a close or an open in a signal handler that finds it held closes or
/// asks as before.
static PARKED: Mutex<fileserver::changes::Parked<ParkedFile>> = Mutex::new(fileserver::changes::Parked::new());

/// How many parked channels are still open: whether `before_wait` has
/// anything to do (kept by `park`, `take_parked` and `close_parked`).
static PARKED_OPEN: AtomicUsize = AtomicUsize::new(0);

/// How many of `PARKED`'s places are taken, closed in place or not: an
/// open looks at the list only if one is (kept with `PARKED` held).
static PARKED_HELD: AtomicUsize = AtomicUsize::new(0);

/// The file of `channel`, whose OPEN was answered `opened`, closed by the
/// program: parked (fs-cache-1) - or closed now, if it is stale already
/// or the list is held. One it takes the place of, and any `before_wait`
/// closed, let go of after the list is.
fn park(channel: Handle, opened: Box<Opened>) {
    if !opened.still() {
        let _ = crate::close(channel);
        return;
    }
    let Some(mut parked) = PARKED.try_lock() else {
        let _ = crate::close(channel);
        return;
    };
    let mut gone: [Option<ParkedFile>; fileserver::changes::PARKED_MAX + 1] = [const { None }; fileserver::changes::PARKED_MAX + 1];
    let mut n = 0;
    // Those closed in place by a wait: let go of now.
    while let Some(closed) = parked.take_unless(|file| file.channel != 0) {
        gone[n] = Some(closed);
        n += 1;
        PARKED_HELD.fetch_sub(1, Ordering::Relaxed);
    }
    PARKED_HELD.fetch_add(1, Ordering::Relaxed);
    let path = opened.path.clone();
    let tag = opened.tag;
    PARKED_OPEN.fetch_add(1, Ordering::Relaxed);
    if let Some(oldest) = parked.park(path, tag, ParkedFile { channel, opened }) {
        if oldest.channel != 0 {
            let _ = crate::close(oldest.channel);
            PARKED_OPEN.fetch_sub(1, Ordering::Relaxed);
        }
        PARKED_HELD.fetch_sub(1, Ordering::Relaxed);
        gone[n] = Some(oldest);
    }
    drop(parked);
    drop(gone);
}

/// For an open of `path` asked with `flags` on `root`'s private root,
/// whose table is `table`: a parked file of it to answer it with no
/// message (fs-cache-1) - its channel and what its OPEN was answered -
/// if one is fresh (`Parked::take`) and its channel is as it was: open
/// at both ends, nothing on it (a service that ended takes its channels
/// with it, and one started again with no hold makes a table this one
/// never hears of: as `File::read_shared` looks). A stale one found is
/// closed - just before the open's own request, whose wake it shares.
fn take_parked(root: &Arc<PrivateRoot>, table: fileserver::changes::Table, path: &str, flags: u64) -> Option<(Handle, Box<Opened>)> {
    use fileserver::changes::Taken;
    if PARKED_HELD.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let mut parked = PARKED.try_lock()?;
    let taken = parked.take(table, path, flags, |file| file.channel != 0 && Arc::ptr_eq(&file.opened.root, root));
    if !matches!(taken, Taken::Nothing) {
        PARKED_HELD.fetch_sub(1, Ordering::Relaxed);
    }
    // Those a wait closed in place, let go of here too (with what they
    // hold: a private root's twin among it), not only at the next park.
    let mut gone: [Option<ParkedFile>; fileserver::changes::PARKED_MAX] = [const { None }; fileserver::changes::PARKED_MAX];
    for slot in gone.iter_mut() {
        *slot = parked.take_unless(|file| file.channel != 0);
        if slot.is_some() {
            PARKED_HELD.fetch_sub(1, Ordering::Relaxed);
        }
    }
    drop(parked);
    drop(gone);
    let file = match taken {
        Taken::Fresh(file) => file,
        Taken::Stale(file) => {
            let _ = crate::close(file.channel);
            PARKED_OPEN.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        Taken::Nothing => return None,
    };
    PARKED_OPEN.fetch_sub(1, Ordering::Relaxed);
    if !matches!(crate::poll(&[file.channel]), Ok(None)) {
        let _ = crate::close(file.channel);
        return None;
    }
    Some((file.channel, file.opened))
}

/// Before the program waits for anything (fs-cache-1): every parked
/// channel closed - the parked files are let go of with the next park.
/// Called by every wait in this library (lib.rs): a program at rest keeps
/// no file open that it closed, and a close made just before a request
/// shares the wake the request makes. Nothing allocated or freed: a wait
/// may come from inside the allocator. Only tried: a signal handler that
/// waits while its thread holds the list leaves it to the next wait.
#[inline]
pub fn before_wait() {
    if PARKED_OPEN.load(Ordering::Relaxed) != 0 {
        close_parked();
    }
}

#[cold]
fn close_parked() {
    let Some(mut parked) = PARKED.try_lock() else { return };
    parked.each(|file| {
        if file.channel != 0 {
            let _ = crate::close(file.channel);
            file.channel = 0;
            PARKED_OPEN.fetch_sub(1, Ordering::Relaxed);
        }
    });
}

/// How many closed files the program keeps open now (fs-cache-1): for
/// tests and measurements.
pub fn parked_open() -> usize {
    PARKED_OPEN.load(Ordering::Relaxed)
}

/// How long a read from a file's shared object waits for a page its
/// pager is asked for, before the read is asked of the service instead.
pub const SHARE_READ_WAIT_NS: u64 = 1_000_000_000;

/// A descriptor's reads through its file's shared object (fs-pages-2):
/// how many it has asked, the object once it has it, or off for good -
/// the file changed since it was opened, or the service keeps no such
/// objects. The object is let go when this is dropped.
pub struct ReadShare {
    reads: u32,
    object: Handle,
    off: bool,
}

impl ReadShare {
    pub const fn new() -> ReadShare {
        ReadShare { reads: 0, object: 0, off: false }
    }

    /// Off for good, the object let go.
    fn turn_off(&mut self) {
        self.off = true;
        if self.object != 0 {
            let _ = crate::close(core::mem::replace(&mut self.object, 0));
        }
    }

    /// Whether reads come from an object now (for the tests and fstat).
    pub fn on(&self) -> bool {
        self.object != 0
    }
}

impl Default for ReadShare {
    fn default() -> ReadShare {
        ReadShare::new()
    }
}

impl Drop for ReadShare {
    fn drop(&mut self) {
        self.turn_off();
    }
}


/// How a read past one message went on (j115-10): to the end of the
/// file, its size; or to be gone on with READs from an offset - the
/// service does not know READ_INTO_AT, and nothing past that offset
/// was given.
enum Rest {
    Done(u64),
    Reads(u64),
}

/// The window a `Files` first keeps for reads past a message: 64 KiB,
/// a file of up to 80 KiB in one READ and one READ_INTO_AT.
const KEPT_FIRST: usize = 64 << 10;

/// The most it grows to: 256 KiB. A file longer still goes on, past
/// it, through an object of the rest's size made for that read
/// (`read_through_window`): a program that once read a big file keeps
/// no more than this.
const KEPT_MAX: usize = 256 << 10;

/// The rest of a file from `offset`, through `window` (j115-10): no
/// STAT, no object made or mapped once the window is there. READ_INTO_AT
/// a window's worth, each given to `each`, until one comes up short - so
/// a file that grows meanwhile is read to its new end, and one cut
/// short to where it ends now. A read that fills the window grows it,
/// four times, up to KEPT_MAX; one that fills it at KEPT_MAX goes on
/// as `read_through_window` does. One that cannot be made or grown -
/// memory short - goes on by READs from where it is.
fn read_through_kept(window: &mut ReadWindow, channel: Way, patience: u64, name: &str, mut offset: u64, each: &mut impl FnMut(&[u8])) -> Result<Rest, FileError> {
    let mut first = true;
    loop {
        // No memory for it: the rest by READs, from here.
        if window.ensure(window.size().max(KEPT_FIRST)).is_err() {
            return Ok(Rest::Reads(offset));
        }
        let size = window.size();
        let got = match read_into_at(channel, patience, name, offset, window.memory, size) {
            Ok(got) => got,
            Err(error) if first && not_known(&error) => return Ok(Rest::Reads(offset)),
            Err(error) => return Err(error),
        };
        first = false;
        if got > 0 {
            // SAFETY: the object is `size` bytes, mapped here for
            // reading; the service wrote its `got` bytes and let it go
            // before it answered.
            each(unsafe { core::slice::from_raw_parts(window.base, got) });
        }
        offset += got as u64;
        if got < size {
            return Ok(Rest::Done(offset));
        }
        if size >= KEPT_MAX {
            return Ok(read_through_window(channel, patience, name, offset, each)?.map_or(Rest::Reads(offset), Rest::Done));
        }
        if window.ensure((size * 4).min(KEPT_MAX)).is_err() {
            return Ok(Rest::Reads(offset));
        }
    }
}

/// The rest of a file from `offset`, through a memory object it is read
/// into, READ_INTO_AT a window's worth at a time, each given to `each`
/// (cp-big-2). Returns the file's size; None if the service does not
/// know READ_INTO_AT (from before it, or a store of another kind), and
/// nothing was given to `each`: the caller reads on with READs.
///
/// The window is what is left of the file, at least a message and at
/// most READ_INTO_MAX: an object's frames are its own, and zeroed, from
/// the start. If the file grows meanwhile, the window is read again
/// until a read comes up short. One request at a time: no commit to
/// share, and a request of READ_INTO_MAX bytes is long next to a round
/// trip.
fn read_through_window(channel: Way, patience: u64, name: &str, mut offset: u64, each: &mut impl FnMut(&[u8])) -> Result<Option<u64>, FileError> {
    let mut reply = MessageBuffer::zeroed();
    let n = exchange(channel, patience, Request::new(protocol::STAT, name, 0), &[], &mut reply)?;
    let (_, size) = protocol::stat(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))?;
    let window = usize::try_from(size.saturating_sub(offset)).unwrap_or(usize::MAX).clamp(protocol::READ_MAX, protocol::READ_INTO_MAX);
    let memory = crate::memory_create(window as u64).map_err(FileError::Unreachable)?;
    let base = match crate::memory_map(memory, false) {
        Ok(base) => base,
        Err(error) => {
            let _ = crate::close(memory);
            return Err(FileError::Unreachable(error));
        }
    };
    let mut first = true;
    let read = loop {
        let got = match read_into_at(channel, patience, name, offset, memory, window) {
            Ok(got) => got,
            Err(error) if first && not_known(&error) => break Ok(None),
            Err(error) => break Err(error),
        };
        first = false;
        if got > 0 {
            // SAFETY: the object is `window` bytes, mapped here for
            // reading; the service wrote its `got` bytes and let it go
            // before it answered.
            each(unsafe { core::slice::from_raw_parts(base, got) });
        }
        offset += got as u64;
        if got < window {
            break Ok(Some(offset));
        }
    };
    let _ = crate::memory_unmap(base);
    let _ = crate::close(memory);
    read
}

/// More than one message holds: the bytes copied into a memory
/// object, and written from there (protocol::WRITE_FROM) - one request
/// for each WRITE_FROM_MAX of them, where WRITEs would make one a
/// message (about 1 KB); and the requests sent WRITES_IN_FLIGHT at a
/// time, so the service commits each batch once.
fn write_through_memory(channel: Handle, patience: u64, name: &str, offset: u64, data: &[u8]) -> Result<u64, FileError> {
    let memory = crate::memory_create(data.len() as u64).map_err(FileError::Unreachable)?;
    // Up to one MEMORY_WRITE's worth copied in with no mapping (K281,
    // small-power-1: memrw-2's second proposal) - no unmap, so no page
    // flushed; a larger write mapped, filled and unmapped once, as before.
    let filled = if data.len() as u64 <= abi::MEMORY_COPY_MAX {
        crate::memory_write_or_map(memory, 0, data)
    } else {
        crate::memory_map(memory, true).map(|base| {
            // SAFETY: the object is at least data.len() bytes, mapped
            // writable, and ours alone until unmapped.
            unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), base, data.len()) };
            let _ = crate::memory_unmap(base);
        })
    };
    if let Err(error) = filled {
        let _ = crate::close(memory);
        return Err(FileError::Unreachable(error));
    }
    // In batches of WRITES_IN_FLIGHT: all of a batch sent, then its
    // answers taken, in order (a channel's requests are served in the
    // order sent). Not a window that sends one more as each answer
    // comes: the service would then find one waiting at a time, and the
    // groups would be of one again. A batch with a refusal in it: the
    // pieces after it were sent and may be written all the same - as
    // when a write fails part way - and the first refusal is the answer;
    // no batch after it is sent.
    let mut written = Ok(0);
    let mut offset = offset;
    let mut starts = (0..data.len()).step_by(protocol::WRITE_FROM_MAX).peekable();
    while starts.peek().is_some() && written.is_ok() {
        let mut answers: [Handle; WRITES_IN_FLIGHT] = [0; WRITES_IN_FLIGHT];
        let mut sent = 0;
        for start in starts.by_ref().take(WRITES_IN_FLIGHT) {
            let length = (data.len() - start).min(protocol::WRITE_FROM_MAX);
            let place = [(start as u64).to_le_bytes(), (length as u64).to_le_bytes()].concat();
            let request = Request { op: protocol::WRITE_FROM, name, number: offset, data: &place };
            match crate::duplicate(memory, crate::rights::READ | crate::rights::TRANSFER)
                .map_err(FileError::Unreachable)
                .and_then(|lent| send_request(channel, request, &[lent]))
            {
                Ok(answer) => {
                    answers[sent] = answer;
                    sent += 1;
                }
                Err(error) => {
                    written = Err(error);
                    break;
                }
            }
            if offset != protocol::APPEND {
                offset += length as u64;
            }
        }
        let deadline = crate::ticks() + patience;
        for &answer in &answers[..sent] {
            let mut reply = MessageBuffer::zeroed();
            let answered = receive_answer(answer, deadline, &mut reply, &mut [])
                .and_then(|(n, _)| protocol::number(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest)));
            // The first refusal stays the answer; the size, the last one's.
            if written.is_ok() {
                written = answered;
            }
        }
    }
    let _ = crate::close(memory);
    written
}

/// Where a request goes: a channel, and - for an open file's or
/// directory's of this program's, whose service answers in place
/// (j115-13) - its `Line`, which says whether this request may be
/// answered on the channel itself.
#[derive(Clone, Copy)]
struct Way<'a> {
    channel: Handle,
    line: Option<&'a Line>,
}

impl From<Handle> for Way<'_> {
    /// A channel asked the old way only: one many share, or one this
    /// program did not open.
    fn from(channel: Handle) -> Self {
        Way { channel, line: None }
    }
}

/// The same way if the same channel (a rename's two paths on one
/// service's directory).
impl PartialEq for Way<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.channel == other.channel
    }
}

/// One exchange on `channel`: the request, with a fresh channel for the
/// reply and `more` handles (at most one) after it; the reply's payload
/// length (in `reply`, after the status byte). The handles are the
/// service's once sent; if sending fails they are closed here. Giving
/// up after `patience` ticks closes our end of the reply channel: an
/// answer that comes later finds no one, and the service's send fails -
/// harmlessly. On an open file's way, answered in place when it may be
/// (`exchange_here`).
fn exchange<'a>(channel: impl Into<Way<'a>>, patience: u64, request: Request, more: &[Handle], reply: &mut [u8; MESSAGE_MAX]) -> Result<usize, FileError> {
    exchange_for(channel, patience, request, more, reply, &mut []).map(|(n, _)| n)
}

/// `exchange`, for an answer that may bring handles: up to
/// `received.len()` of them, put there. Returns the payload's length
/// and how many came. A refusal brings none: any that came are closed.
fn exchange_for<'a>(way: impl Into<Way<'a>>, patience: u64, request: Request, more: &[Handle], reply: &mut [u8; MESSAGE_MAX], received: &mut [Handle]) -> Result<(usize, usize), FileError> {
    exchange_for_noting(way, patience, request, more, reply, received).map_err(|(error, _)| error)
}

/// `exchange_for`, its failure said with whether the request was sent
/// (unix-named-2's fifth review): false only where it surely was not -
/// the send itself failed (`send_request`, `call_reply`'s `sent`), or it
/// was never encoded - so that asking again cannot do it twice.
fn exchange_for_noting<'a>(way: impl Into<Way<'a>>, patience: u64, request: Request, more: &[Handle], reply: &mut [u8; MESSAGE_MAX], received: &mut [Handle]) -> Result<(usize, usize), (FileError, bool)> {
    let way = way.into();
    if let Some(line) = way.line {
        if line.take() {
            return exchange_here(line, way.channel, patience, request, more, reply, received);
        }
        // Taken by another thread - the old way, not a wait for it - or
        // lost: then emptied of what came late first.
        empty_lost(line, way.channel);
    }
    let answer = send_request(way.channel, request, more).map_err(|error| (error, false))?;
    // (Saturating: a patience of u64::MAX is abi::wait::FOREVER - a
    // lock that waits until it can be had: locks-1.)
    receive_answer(answer, crate::ticks().saturating_add(patience), reply, received).map_err(|error| (error, true))
}

/// An exchange answered in place (j115-13), on `line`, taken: the
/// request marked protocol::HERE, sent on `channel` with only its own
/// handles, and its answer waited for on the same end - one system
/// call. As `exchange_for_noting` returns.
///
/// `call_reply` (with the reply end the same channel) rather than
/// `call`, for what it says when it fails: whether the request went.
/// - Not sent (the service gone, its queue full): nothing will come,
///   the line is free again, and `more` is still ours - closed, as
///   `send_request` closes it.
/// - Sent, and the wait cut short by a signal, or longer than
///   HERE_PROBE_AFTER: the answer is waited for until the same
///   deadline, unless it is found never to come - its request taken by
///   a service process that ended (`wait_here`): PeerClosed, as the old
///   way's answer channel says it.
/// - Sent, and the wait failed - timed out, the answer too big, the
///   service gone: an answer may yet come, or lie there, that nobody
///   asked for. The line is lost (`Line::lose`): this file's requests
///   go the old way from now on, and what came late is let go first.
///   `more` went with the request: not ours to close.
fn exchange_here(line: &Line, channel: Handle, patience: u64, request: Request, more: &[Handle], reply: &mut [u8; MESSAGE_MAX], received: &mut [Handle]) -> Result<(usize, usize), (FileError, bool)> {
    // Uncleared (message_buffer.rs): encode writes every byte it sends.
    let mut message = MessageBuffer::uncleared();
    let Some(length) = request.encode(&mut message) else {
        line.give_back();
        close_all(more);
        return Err((FileError::Refused(Status::BadName), false));
    };
    protocol::mark_here(&mut message[..length]);
    let deadline = crate::ticks().saturating_add(patience);
    // The call waits HERE_PROBE_AFTER at most; a longer wait goes on in
    // `wait_here`, which can tell an answer that is slow from one that
    // will never come (m5-boot-1, bug 7).
    let first = deadline.min(crate::ticks().saturating_add(HERE_PROBE_AFTER));
    let called = match crate::call_reply(channel, &message[..length], more, channel, reply, received, Some(first)) {
        Err(CallReplyError { error: Error::Interrupted | Error::TimedOut, sent: true }) => {
            wait_here(channel, deadline, reply, received).map_err(|error| CallReplyError { error, sent: true })
        }
        called => called,
    };
    match called {
        Ok((n, count)) => {
            line.give_back();
            answered(n, count, reply, received).map_err(|error| (error, true))
        }
        Err(CallReplyError { error, sent: false }) => {
            line.give_back();
            close_all(more);
            Err((FileError::Unreachable(error), false))
        }
        Err(CallReplyError { error, sent: true }) => {
            line.lose();
            Err((FileError::Unreachable(error), true))
        }
    }
}

/// How long an answer in place is waited for before `wait_here` asks
/// whether it is still coming: half a second. Longer than almost every
/// request takes; well under the 2 s init's watchdog gives a service
/// that is itself waiting on a file (auditd, settingsd, packages).
const HERE_PROBE_AFTER: u64 = abi::TICKS_PER_SECOND / 2;

/// The rest of an exchange in place whose answer has not come in
/// HERE_PROBE_AFTER (m5-boot-1, bug 7): its answer, waited for until
/// `deadline`, or PeerClosed once it is known never to come.
///
/// The old way's answer channel had its far end in the service's own
/// handle table: a service that died serving the request closed it, and
/// the client heard PeerClosed at once. An answer in place has no such
/// end. The open file's channel outlives the process - init's hold
/// keeps it for the next one (K146) - and a request the dead one had
/// taken is gone with it: the client waited all of its patience (10 s)
/// for nothing. auditd did, when boot64-test's `with files poisoned`
/// crashed fs, and init's watchdog, which waits 2 s, stopped it.
///
/// So the service is asked, the old way and on the same channel, for
/// the node's STAT. Every service answers that, and answers each
/// channel's requests in order: what it serves is received in turn,
/// and a group's answers go in the order their requests were served -
/// an answer in place before the STAT's. So once the STAT's answer has
/// come, the answer in place is either here already or never coming:
/// its request was taken by a process that ended. The STAT's channel
/// closed without an answer (the process that took it ended) proves
/// nothing yet about a service that may have answered it so: the
/// answer is waited for again, and asked about again after another
/// HERE_PROBE_AFTER. A service that is only slow (a stall, a long
/// commit) answers the STAT after the request, and the wait goes on to
/// `deadline` as before. A STAT that cannot be sent (the queue full,
/// the channel closed) leaves a plain wait.
///
/// Out of line, and its buffer for the STAT's answer on the heap
/// (m5-boot-1, bug 13): this is the slow path, reached only after
/// HERE_PROBE_AFTER. On the stack, inlined into `exchange_here`, its
/// 16 KiB came on top of the request's and the caller's reply on every
/// request - and init's reader of /etc/init/enabled, on a 64 KiB stack,
/// ran past its end at every boot.
#[inline(never)]
fn wait_here(channel: Handle, deadline: u64, reply: &mut [u8; MESSAGE_MAX], received: &mut [Handle]) -> Result<(usize, usize), Error> {
    // Received into and let go, never read: uncleared (message_buffer.rs).
    let mut asked = MessageBuffer::uncleared();
    let mut brought = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        // Here already (the call was interrupted, or it came just now).
        if let Ok(Some(_)) = crate::poll(&[channel]) {
            return crate::receive(channel, reply, received);
        }
        // Its patience used up (a patience under HERE_PROBE_AFTER): not
        // asked about.
        if crate::ticks() >= deadline {
            return Err(Error::TimedOut);
        }
        let Ok(probe) = send_request(channel, Request::new(protocol::STAT, "", 0), &[]) else {
            return crate::receive_until(channel, reply, received, deadline);
        };
        let next = deadline.min(crate::ticks().saturating_add(HERE_PROBE_AFTER));
        let ready = crate::object_wait_until(&[channel, probe], deadline);
        let outcome = match ready {
            Ok(Some(0)) => Some(crate::receive(channel, reply, received)),
            Ok(Some(_)) => match crate::receive(probe, &mut asked[..], &mut brought) {
                // Answered: anything in place came before it.
                Ok((_, count)) => {
                    close_all(&brought[..count]);
                    Some(match crate::poll(&[channel]) {
                        Ok(Some(_)) => crate::receive(channel, reply, received),
                        _ => Err(Error::PeerClosed),
                    })
                }
                // Closed unanswered: asked again, after a while.
                Err(_) => None,
            },
            Ok(None) => Some(Err(Error::TimedOut)),
            Err(error) => Some(Err(error)),
        };
        let _ = crate::close(probe);
        if let Some(outcome) = outcome {
            return outcome;
        }
        match crate::object_wait_until(&[channel], next) {
            Ok(Some(_)) => return crate::receive(channel, reply, received),
            Ok(None) if crate::ticks() >= deadline => return Err(Error::TimedOut),
            Ok(None) => {}
            Err(error) => return Err(error),
        }
    }
}

/// A lost line's channel emptied (j115-13): every answer that came after
/// its request gave up, let go with the handles it brought - so none
/// lies there, a message nobody will take (and a channel that looks
/// ready to whoever waits on it). One thread at a time; an answer later
/// still is let go before the next request.
fn empty_lost(line: &Line, channel: Handle) {
    if !line.take_stale() {
        return;
    }
    // Uncleared: read no further than what came (message_buffer.rs).
    let mut message = MessageBuffer::uncleared();
    let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
    while let Ok(Some(_)) = crate::poll(&[channel]) {
        match crate::receive(channel, &mut message[..], &mut handles) {
            Ok((_, count)) => close_all(&handles[..count]),
            // The service gone (PeerClosed): nothing more will come.
            Err(_) => break,
        }
    }
    line.emptied();
}

/// The first half of an exchange: the request sent, with a fresh
/// channel for its answer and `more` handles (at most one) after it.
/// Returns our end of the answer's channel, for `receive_answer`. The
/// handles are the service's once sent; if sending fails they are
/// closed here.
fn send_request(channel: Handle, request: Request, more: &[Handle]) -> Result<Handle, FileError> {
    // Uncleared (message_buffer.rs): encode writes every byte it sends.
    let mut message = MessageBuffer::uncleared();
    let Some(length) = request.encode(&mut message) else {
        close_all(more);
        return Err(FileError::Refused(Status::BadName));
    };
    let (answer, theirs) = match crate::channel_create() {
        Ok(pair) => pair,
        Err(error) => {
            close_all(more);
            return Err(FileError::Unreachable(error));
        }
    };
    let mut handles = [theirs, 0];
    handles[1..=more.len()].copy_from_slice(more);
    if let Err(error) = crate::send(channel, &message[..length], &handles[..=more.len()]) {
        // not sent: still ours
        close_all(&handles[..=more.len()]);
        let _ = crate::close(answer);
        return Err(FileError::Unreachable(error));
    }
    Ok(answer)
}

/// The second half: the answer on `answer` (closed here), waited for
/// until `deadline`. As `exchange_for` returns.
fn receive_answer(answer: Handle, deadline: u64, reply: &mut [u8; MESSAGE_MAX], received: &mut [Handle]) -> Result<(usize, usize), FileError> {
    let came = crate::receive_until(answer, reply, received, deadline);
    let _ = crate::close(answer);
    let (n, count) = came.map_err(FileError::Unreachable)?;
    answered(n, count, reply, received)
}

/// An answer that came, `n` bytes with `count` handles, read: its
/// payload's length and the handles, or its refusal - any handles it
/// brought closed. The same whichever way it came.
fn answered(n: usize, count: usize, reply: &[u8; MESSAGE_MAX], received: &[Handle]) -> Result<(usize, usize), FileError> {
    match (n, Status::from_u8(reply[0])) {
        (1.., Status::Ok) => Ok((n - 1, count)),
        (0, _) => {
            close_all(&received[..count]);
            Err(FileError::Refused(Status::BadRequest))
        }
        (_, status) => {
            close_all(&received[..count]);
            Err(FileError::Refused(status))
        }
    }
}

/// File::flock on an open file's channel, for a caller that holds the
/// channel but not the `File` (libc's descriptors: a wait must not hold
/// their table). (locks-1)
///
/// One that waits ends early only if a signal comes and `give_up` says
/// so (libc: a handler ran - EINTR): Err(Unreachable(Interrupted)), the
/// wait dropped by the service, never granted (locks-2).
pub fn flock_on(channel: Handle, flags: u64, give_up: &mut dyn FnMut() -> bool) -> Result<(), FileError> {
    let mut reply = MessageBuffer::zeroed();
    let request = Request::new(protocol::FLOCK, "", flags);
    if flags & (protocol::flock::NOWAIT | protocol::flock::UNLOCK) == 0 {
        exchange_waiting(channel, request, give_up, &mut reply).map(|_| ())
    } else {
        exchange(channel, crate::ANSWER_WAIT, request, &[], &mut reply).map(|_| ())
    }
}

/// A request whose answer may be a long time coming - a lock that waits
/// (locks-2) - as `exchange`, but a signal may end the wait. When one
/// comes, an answer already there is taken; else `give_up` says whether
/// to stop: then the answer channel is closed, which the service watches
/// - it drops the wait, never granting it - and Err(Unreachable(
/// Interrupted)) is returned. Otherwise it waits on, for as long as it
/// takes.
fn exchange_waiting(channel: Handle, request: Request, give_up: &mut dyn FnMut() -> bool, reply: &mut [u8; MESSAGE_MAX]) -> Result<usize, FileError> {
    // Uncleared (message_buffer.rs): encode writes every byte it sends.
    let mut message = MessageBuffer::uncleared();
    let length = request.encode(&mut message).ok_or(FileError::Refused(Status::BadName))?;
    let (answer, theirs) = crate::channel_create().map_err(FileError::Unreachable)?;
    if let Err(error) = crate::send(channel, &message[..length], &[theirs]) {
        close_all(&[answer, theirs]);
        return Err(FileError::Unreachable(error));
    }
    loop {
        match crate::object_wait_for_or_signal_ns(&[[answer, abi::wait::READY]], None) {
            Ok(_) => break,
            Err(Error::Interrupted) => {
                if matches!(crate::poll(&[answer]), Ok(Some(_))) {
                    break;
                }
                if give_up() {
                    let _ = crate::close(answer);
                    return Err(FileError::Unreachable(Error::Interrupted));
                }
            }
            Err(error) => {
                let _ = crate::close(answer);
                return Err(FileError::Unreachable(error));
            }
        }
    }
    let received = crate::receive(answer, reply, &mut []);
    let _ = crate::close(answer);
    let (n, _) = received.map_err(FileError::Unreachable)?;
    match (n, Status::from_u8(reply[0])) {
        (1.., Status::Ok) => Ok(n - 1),
        (0, _) => Err(FileError::Refused(Status::BadRequest)),
        (_, status) => Err(FileError::Refused(status)),
    }
}

/// File::lock on an open file's channel, as `flock_on` - with `key`,
/// the process's own (protocol::LOCK): then the process owns the lock,
/// whichever of its channels took it, as POSIX's fcntl locks are owned.
pub fn lock_on(channel: Handle, command: u64, kind: u8, start: u64, length: u64, key: Option<u64>, give_up: &mut dyn FnMut() -> bool) -> Result<Option<(u8, u64, u64)>, FileError> {
    let mut whole = [0u8; protocol::lock::DATA_OWNED];
    whole[0] = kind;
    whole[1..9].copy_from_slice(&start.to_le_bytes());
    whole[9..17].copy_from_slice(&length.to_le_bytes());
    let data = match key {
        Some(key) => {
            whole[protocol::lock::DATA..].copy_from_slice(&key.to_le_bytes());
            &whole[..]
        }
        None => &whole[..protocol::lock::DATA],
    };
    let mut reply = MessageBuffer::zeroed();
    let request = Request { op: protocol::LOCK, name: "", number: command, data };
    let n = if command == protocol::lock::SET_WAIT && kind != protocol::lock::UNLOCK {
        exchange_waiting(channel, request, give_up, &mut reply)?
    } else {
        exchange(channel, crate::ANSWER_WAIT, request, &[], &mut reply)?
    };
    if command != protocol::lock::GET {
        return Ok(None);
    }
    if n < protocol::lock::DATA {
        return Err(FileError::Refused(Status::BadRequest));
    }
    let number = |at: usize| u64::from_le_bytes(reply[at..at + 8].try_into().expect("8 bytes"));
    Ok((reply[1] != protocol::lock::UNLOCK).then(|| (reply[1], number(2), number(10))))
}

/// An open file or directory: a channel of its own to the file service
/// (protocol::OPEN). Its requests carry no name - the service knows
/// which file the channel is for - so it is the same file however it is
/// renamed or moved, and while it is open a removal only takes its name
/// away. Closed when dropped: the service then lets it go.
///
/// What it allows was fixed when it was opened: a file opened without
/// `open::WRITE` refuses every change, whoever holds it.
pub struct File {
    channel: Handle,
    kind: Kind,
    patience: u64,
    /// Whether its requests may be answered on its channel (j115-13):
    /// on for one this program opened, and whose service took
    /// open::HERE, until a copy of the handle goes elsewhere.
    line: Line,
    /// What its OPEN was answered, at a tag (fs-pages-2): reads answered
    /// from its size and its shared object while nothing about it has
    /// changed (`read_shared`).
    opened: Option<Box<Opened>>,
    /// A lock was asked on it (fs-cache-1): never parked when it is
    /// dropped - its close is what lets its locks go.
    locked: AtomicBool,
}

impl File {
    /// A file whose channel was handed to this program (by whoever
    /// started it, say). Its kind is asked for here. Asked the old way
    /// only: whoever handed it on may hold the channel too, and an
    /// answer in place could be taken by either (j115-13).
    pub fn from_handle(channel: Handle) -> Result<File, FileError> {
        let mut file = File { channel, kind: Kind::File, patience: crate::ANSWER_WAIT, line: Line::off(), opened: None, locked: AtomicBool::new(false) };
        file.kind = file.stat()?.0;
        Ok(file)
    }

    /// The channel: to hand a copy of it on (`share`), or to wait on.
    /// From then on its requests go the old way (j115-13): a copy of the
    /// handle may be made from it, and given to someone who also asks.
    pub fn channel(&self) -> Handle {
        self.line.expose();
        self.channel
    }

    /// Where its requests go, inside this module: the channel and its
    /// line - not handed out, so not a copy made.
    fn way(&self) -> Way<'_> {
        Way { channel: self.channel, line: Some(&self.line) }
    }

    /// A second handle to it, that can be sent to another program. The
    /// copy allows what this one does: the service decides that, not
    /// the handle. Its requests go the old way from then on (j115-13):
    /// the copy cannot receive (no RECEIVE), but it can send requests
    /// marked to be answered here, whose answers this end would take.
    pub fn share(&self) -> Result<Handle, FileError> {
        self.line.expose();
        crate::duplicate(self.channel, crate::rights::SEND | crate::rights::DUPLICATE | crate::rights::TRANSFER)
            .map_err(FileError::Unreachable)
    }

    /// Whether its requests are answered on its own channel now
    /// (j115-13): for tests and measurements.
    pub fn answered_in_place(&self) -> bool {
        self.line.in_place()
    }

    /// Whether it is a file or a directory.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    fn call(&self, request: Request, reply: &mut [u8; MESSAGE_MAX]) -> Result<usize, FileError> {
        exchange(self.way(), self.patience, request, &[], reply)
    }

    /// How big the volume the file is on is, and how much room is left
    /// (K227), as `Files::space`.
    pub fn space(&self) -> Result<Space, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(Request::new(protocol::SPACE, "", 0), &mut reply)?;
        Space::decode(&reply[1..=n]).ok_or(FileError::Refused(Status::BadRequest))
    }

    /// The attributes of the file (J111), as `Files::attributes`.
    pub fn attributes(&self) -> Result<Vec<AttributeInfo>, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(Request::new(protocol::ATTRS, "", 0), &mut reply)?;
        Ok(attribute_infos(&reply[1..=n]))
    }

    /// One attribute of the file, as `Files::read_attribute`.
    pub fn read_attribute(&self, name: &str) -> Result<(u32, Vec<u8>), FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(Request { op: protocol::ATTR_READ, name: "", number: 0, data: name.as_bytes() }, &mut reply)?;
        typed_value(&reply[1..=n])
    }

    /// Gives the file an attribute, as `Files::write_attribute`. Needs
    /// the file opened to write.
    pub fn write_attribute(&self, name: &str, kind: u32, value: &[u8]) -> Result<(), FileError> {
        let mut data = MessageBuffer::zeroed();
        let length = protocol::attribute_data(&mut data[..], name, value).ok_or(FileError::Refused(Status::TooBig))?;
        let mut reply = MessageBuffer::zeroed();
        self.call(Request { op: protocol::ATTR_WRITE, name: "", number: u64::from(kind), data: &data[..length] }, &mut reply).map(|_| ())
    }

    /// Takes an attribute from the file, as `Files::remove_attribute`.
    pub fn remove_attribute(&self, name: &str) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(Request { op: protocol::ATTR_REMOVE, name: "", number: 0, data: name.as_bytes() }, &mut reply).map(|_| ())
    }

    /// flock's lock of the whole file (protocol::FLOCK, locks-1), held by
    /// this channel - and every copy of it - until let go or closed:
    /// `flags` protocol::flock's SHARED or EXCLUSIVE, with NOWAIT, or
    /// UNLOCK. Without NOWAIT it waits as long as it takes (the service
    /// answers when the lock can be had). WouldBlock, Deadlock: refused.
    pub fn flock(&self, flags: u64) -> Result<(), FileError> {
        self.locked.store(true, Ordering::Relaxed);
        flock_on(self.channel, flags, &mut || false)
    }

    /// fcntl's record lock (protocol::LOCK): `command` protocol::lock's
    /// GET, SET or SET_WAIT; `kind` READ, WRITE or UNLOCK; the bytes from
    /// `start`, `length` of them (0: to the end). GET returns the first
    /// lock in the way - its kind, start and length - or None. SET_WAIT
    /// waits as long as it takes.
    pub fn lock(&self, command: u64, kind: u8, start: u64, length: u64) -> Result<Option<(u8, u64, u64)>, FileError> {
        self.locked.store(true, Ordering::Relaxed);
        lock_on(self.channel, command, kind, start, length, None, &mut || false)
    }

    /// Up to `out.len()` bytes from `offset` (at most protocol::READ_MAX
    /// in one exchange). Returns how many: 0 at the end of the file.
    pub fn read_at(&self, offset: u64, out: &mut [u8]) -> Result<usize, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(Request::new(protocol::READ, "", offset), &mut reply)?;
        let taken = n.min(out.len());
        out[..taken].copy_from_slice(&reply[1..=taken]);
        Ok(taken)
    }

    /// A read answered with no message (fs-pages-2), or None: ask the
    /// service. While nothing about the file changed since its OPEN was
    /// answered (`Opened::still`), a read at or past the size it was
    /// answered is the end, and from the second read on (`changes::maps_at`)
    /// the bytes are copied from the file's shared object (MAP_SHARE,
    /// read-only, asked once) by MEMORY_READ - a page not there asked of
    /// the service as a touch would, but a page it cannot give, or not
    /// within SHARE_READ_WAIT_NS, is None here, never the end of the
    /// program. The table is looked at again after the copy: a change
    /// marked meanwhile may have torn it, and the read is asked instead,
    /// as from then on (seqlock-style; the service marks before it
    /// changes). Asked too, as from then on, once the file's channel is
    /// found closed or a copy failed.
    pub fn read_shared(&self, offset: u64, out: &mut [u8], share: &mut ReadShare) -> Option<usize> {
        if share.off || out.is_empty() {
            return None;
        }
        let Some(opened) = self.opened.as_deref() else {
            share.off = true;
            return None;
        };
        // The table, and the file's channel: a service that ended takes
        // its table's marks with it, and one started again with no hold
        // makes a new table this one never hears of - its channel closed
        // says so (between requests nothing waits on it: ready means the
        // service that made it ended, or a late answer came - asked
        // either way, as `PrivateRoot::get` does for the root).
        if !opened.still() || !matches!(crate::poll(&[self.channel]), Ok(None)) {
            share.turn_off();
            return None;
        }
        let n = fileserver::changes::share_span(opened.size, offset, out.len());
        if n == 0 {
            return Some(0);
        }
        // The whole file came with its OPEN (fs-meta-1): copied from
        // there, which nothing changed since (`still` above).
        if let Some(first) = &opened.first {
            let start = offset as usize;
            out[..n].copy_from_slice(&first[start..start + n]);
            return Some(n);
        }
        if share.object == 0 {
            share.reads = share.reads.saturating_add(1);
            if !fileserver::changes::maps_at(share.reads) {
                return None;
            }
            let length = opened.size.checked_next_multiple_of(crate::page_size())?;
            match self.map_flags(0, length, protocol::MAP_SHARE | protocol::MAP_SHARE_READS) {
                Ok((object, bytes)) if bytes == opened.size => share.object = object,
                Ok((object, _)) => {
                    let _ = crate::close(object);
                    share.turn_off();
                    return None;
                }
                Err(_) => {
                    share.turn_off();
                    return None;
                }
            }
        }
        let deadline = crate::monotonic_ns().saturating_add(SHARE_READ_WAIT_NS);
        let mut done = 0;
        while done < n {
            let piece = (n - done).min(abi::MEMORY_COPY_MAX as usize);
            // A page the service cannot give, or not in time: this read
            // and every later one asked of it (the review: a busy service
            // or a lost page would make each read wait first).
            if crate::memory_read_until(share.object, offset + done as u64, &mut out[done..done + piece], deadline).is_err() {
                share.turn_off();
                return None;
            }
            done += piece;
        }
        // Both again (the review): a change, or the service's end and a
        // new one's change, while the copy was made.
        if !opened.still() || !matches!(crate::poll(&[self.channel]), Ok(None)) {
            share.turn_off();
            return None;
        }
        Some(n)
    }

    /// `read_at`, a big read through `window` (fread-big-1): up to a
    /// message is a READ, as `read_at`; more is one READ_INTO_AT of up to
    /// READ_INTO_MAX bytes into the window, then copied to `out`. Returns
    /// how many came - fewer at the end of the file, and no more than
    /// READ_INTO_MAX: a caller wanting more asks again. A service that
    /// does not know READ_INTO_AT is read with READs from then on.
    pub fn read_at_with(&self, offset: u64, out: &mut [u8], window: &mut ReadWindow) -> Result<usize, FileError> {
        if out.len() <= protocol::READ_MAX || window.known == Some(false) {
            return self.read_at(offset, out);
        }
        let length = out.len().min(protocol::READ_INTO_MAX);
        window.ensure(length)?;
        match read_into_at(self.way(), self.patience, "", offset, window.memory, length) {
            Ok(got) => {
                window.known = Some(true);
                // SAFETY: the window is at least `length` bytes, mapped
                // to read; the service wrote its `got` bytes and let the
                // object go before it answered.
                out[..got].copy_from_slice(unsafe { core::slice::from_raw_parts(window.base, got) });
                Ok(got)
            }
            Err(error) if window.known.is_none() && not_known(&error) => {
                window.known = Some(false);
                window.release();
                self.read_at(offset, out)
            }
            Err(error) => Err(error),
        }
    }

    /// `length` bytes of the file from `offset` (a multiple of
    /// protocol::MAP_ALIGN; `length` at most protocol::MAP_MAX), as a
    /// sealed memory object the file service made (protocol::MAP, J79):
    /// to map read-only or copy-on-write, its pages shared with everyone
    /// else who mapped the same bytes of the same file since it last
    /// changed. Returns the object and how many of its bytes are the
    /// file's - zeros after them. NotPermitted where the service keeps no
    /// such objects, Busy when it holds all it may: the caller reads the
    /// file itself instead.
    pub fn map(&self, offset: u64, length: u64) -> Result<(Handle, u64), FileError> {
        self.map_flags(offset, length, 0)
    }

    /// `map` with MAP's flags (protocol::MAP_PAGED, J29 part 2: a paged
    /// object welcome, and up to PAGED_MAX bytes). The flags only if
    /// there are any: a service from before them takes the length alone.
    pub fn map_flags(&self, offset: u64, length: u64, flags: u64) -> Result<(Handle, u64), FileError> {
        let mut reply = MessageBuffer::zeroed();
        let mut object = [0 as Handle; 1];
        let mut data = [0u8; 16];
        data[..8].copy_from_slice(&length.to_le_bytes());
        data[8..].copy_from_slice(&flags.to_le_bytes());
        let data = if flags == 0 { &data[..8] } else { &data[..] };
        let request = Request { op: protocol::MAP, name: "", number: offset, data };
        let (n, count) = exchange_for(self.way(), self.patience, request, &[], &mut reply, &mut object)?;
        if count != 1 || n < 8 {
            close_all(&object[..count]);
            return Err(FileError::Refused(Status::BadRequest));
        }
        Ok((object[0], u64::from_le_bytes(reply[1..9].try_into().expect("8 bytes"))))
    }

    /// The file, into the memory object `memory`, each byte at its own
    /// offset - as `Files::read_into`, on this file's own channel:
    /// protocol::READ_INTO_MAX bytes an exchange, where `read_at` takes
    /// one per READ_MAX. Returns how many bytes were read: the file's
    /// size, or the object's if it is smaller. For a big file mapped
    /// from its start (mmap.c: rustc's 68 MB of core's metadata took 0.9
    /// s a READ_MAX at a time, rustc-startup-1).
    pub fn read_into(&self, memory: Handle) -> Result<u64, FileError> {
        let size = crate::memory_size(memory).map_err(FileError::Unreachable)?;
        let mut offset = 0u64;
        while offset < size {
            let lent = crate::duplicate(memory, crate::rights::READ | crate::rights::WRITE | crate::rights::TRANSFER)
                .map_err(FileError::Unreachable)?;
            let mut reply = MessageBuffer::zeroed();
            let n = exchange(self.way(), self.patience, Request::new(protocol::READ_INTO, "", offset), &[lent], &mut reply)?;
            if n < 8 {
                return Err(FileError::Refused(Status::BadRequest));
            }
            let got = u64::from_le_bytes(reply[1..9].try_into().expect("8 bytes"));
            offset += got;
            // Less than a whole piece: the file (or the object) ends.
            if got < protocol::READ_INTO_MAX as u64 {
                break;
            }
        }
        Ok(offset.min(size))
    }

    /// Writes `data` from `offset` on, over what is there and past its
    /// end. Returns the file's size afterwards.
    pub fn write_at(&self, offset: u64, data: &[u8]) -> Result<u64, FileError> {
        match self.opened.as_deref() {
            Some(opened) if data.len() <= protocol::write_max("") => opened.write(self.way(), self.patience, offset, data),
            _ => write_at(self.way(), self.patience, "", offset, data),
        }
    }

    /// Adds `data` at the end - where the end is when the service
    /// writes, so two writers appending cannot write over each other.
    /// Returns the file's size afterwards.
    pub fn append(&self, data: &[u8]) -> Result<u64, FileError> {
        match self.opened.as_deref() {
            Some(opened) if data.len() <= protocol::write_max("") => opened.write(self.way(), self.patience, protocol::APPEND, data),
            _ => write_at(self.way(), self.patience, "", protocol::APPEND, data),
        }
    }

    /// Sets the size; growing fills with zeros.
    pub fn truncate(&self, length: u64) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(Request::new(protocol::TRUNCATE, "", length), &mut reply).map(|_| ())
    }

    /// Its kind and size.
    pub fn stat(&self) -> Result<(Kind, u64), FileError> {
        let (kind, size, _, _) = self.stat_timed()?;
        Ok((kind, size))
    }

    /// Its kind, size, change stamp and time of last change (as
    /// `Files::stat_timed`).
    pub fn stat_timed(&self) -> Result<(Kind, u64, u64, u64), FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(Request::new(protocol::STAT, "", 0), &mut reply)?;
        let payload = &reply[1..=n];
        let (kind, size) = protocol::stat(payload).ok_or(FileError::Refused(Status::BadRequest))?;
        Ok((kind, size, protocol::stamp(payload), protocol::time(payload)))
    }

    /// fsync (j79-shared-1): a STAT with `protocol::STAT_SYNC` - the
    /// service writes a shared mapping's dirty pages to the file first,
    /// and refuses it (DiskError) if some could not be written since the
    /// last one was asked. A service from before answers it as a STAT.
    /// Since write-batch-1 the service answers writes before their
    /// commit, and this is what puts them on the disk: everything it
    /// holds, this file's writes among them, is committed before the
    /// answer - DiskError if that commit fails, or if one of a service
    /// before it failed with this file's writes held.
    pub fn sync(&self) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(Request::new(protocol::STAT, "", protocol::STAT_SYNC), &mut reply).map(|_| ())
    }

    /// `sync` through a copy of a file's channel (`share`'s): libc's hold
    /// of a shared mapping, which is no descriptor. Asked the old way.
    pub fn sync_channel(channel: Handle) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        exchange(Way::from(channel), crate::ANSWER_WAIT, Request::new(protocol::STAT, "", protocol::STAT_SYNC), &[], &mut reply).map(|_| ())
    }

    /// Everything STAT says of it (J76).
    pub fn metadata(&self) -> Result<Metadata, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let n = self.call(Request::new(protocol::STAT, "", 0), &mut reply)?;
        Metadata::of(&reply[1..=n])
    }

    /// Sets its mode (J76).
    pub fn set_mode(&self, mode: u32) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(Request::new(protocol::CHMOD, "", u64::from(mode)), &mut reply).map(|_| ())
    }

    /// Sets its owner and group (J76).
    pub fn set_owner(&self, owner: u32, group: u32) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(Request::new(protocol::CHOWN, "", u64::from(owner) | u64::from(group) << 32), &mut reply).map(|_| ())
    }

    /// Sets its times (J76); None leaves one as it is.
    pub fn set_times(&self, accessed: Option<u64>, modified: Option<u64>) -> Result<(), FileError> {
        let mut data = [0u8; 16];
        data[..8].copy_from_slice(&accessed.unwrap_or(protocol::TIME_LEAVE).to_le_bytes());
        data[8..].copy_from_slice(&modified.unwrap_or(protocol::TIME_LEAVE).to_le_bytes());
        let mut reply = MessageBuffer::zeroed();
        self.call(Request { op: protocol::UTIMES, name: "", number: 0, data: &data }, &mut reply).map(|_| ())
    }

    /// Its size now.
    pub fn size(&self) -> Result<u64, FileError> {
        Ok(self.stat()?.1)
    }

    /// Marks it changed now, changing nothing in it.
    pub fn touch(&self) -> Result<(), FileError> {
        let mut reply = MessageBuffer::zeroed();
        self.call(Request::new(protocol::TOUCH, "", 0), &mut reply).map(|_| ())
    }

    /// The file as a stream to read, from `offset` on (as
    /// `Files::stream_in_from`): a program's standard input.
    pub fn stream_in_from(&self, offset: u64) -> Result<Handle, FileError> {
        self.stream(Request::new(protocol::STREAM_IN, "", offset))
    }

    /// The file as a stream to write to its end (as `Files::stream_out`
    /// with `keep`): a program's standard output.
    pub fn stream_out(&self) -> Result<Handle, FileError> {
        self.stream(Request::new(protocol::STREAM_OUT, "", 1))
    }

    fn stream(&self, request: Request) -> Result<Handle, FileError> {
        let (ours, theirs) = crate::channel_create().map_err(FileError::Unreachable)?;
        let mut reply = MessageBuffer::zeroed();
        match exchange(self.way(), self.patience, request, &[theirs], &mut reply) {
            Ok(_) => Ok(ours),
            Err(error) => {
                let _ = crate::close(ours);
                Err(error)
            }
        }
    }

    /// A directory's names, kinds and sizes, in name order (as
    /// `Files::list`). Returns how many there were.
    pub fn list(&self, mut each: impl FnMut(&str, Kind, u64)) -> Result<usize, FileError> {
        let mut reply = MessageBuffer::zeroed();
        let mut count = 0;
        loop {
            let n = self.call(Request::new(protocol::LIST, "", count as u64), &mut reply)?;
            let before = count;
            for (name, kind, size) in protocol::entries(&reply[1..=n]) {
                each(name, kind, size);
                count += 1;
            }
            if count == before {
                return Ok(count);
            }
        }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        // A small file read whole, opened only to read, on the private
        // root (fs-cache-1): kept open, for an open of it again to take
        // back, until the program next waits (`park`). Only with nothing
        // under way on its line, no copy given away and no lock asked.
        // (libc's flock and fcntl locks go through a copy of the channel,
        // `channel()`, which exposes the line; `locked` covers this
        // module's own `flock` and `lock`.)
        if let Some(opened) = self.opened.take() {
            if self.kind == Kind::File && opened.parks() && self.line.idle() && !self.locked.load(Ordering::Relaxed) {
                park(self.channel, opened);
                return;
            }
        }
        let _ = crate::close(self.channel);
    }
}

/// A watch on a file or a directory (J69, `Files::watch`): the file
/// service says on it what changed.
pub struct Watch {
    channel: Handle,
}

/// A live query (J113): its events come on its channel; dropping it
/// ends it.
pub struct LiveQuery {
    channel: Handle,
}

/// What a live query says. Paths are from its directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveEvent {
    /// A file matches that did not - or, before Current, matches now.
    Entered(String),
    /// A file that matched does not, or is gone.
    Left(String),
    /// A file that matched at the first path matches at the second,
    /// renamed there in the directory - only for `live_query_moves`.
    /// The first is in the answer, the second not.
    Moved(String, String),
    /// Every file that matched when it was asked has been told.
    Current,
    /// Events were lost, the channel being full: ask `query` again for
    /// the whole answer.
    Overflowed,
    /// It cannot be answered any more (its directory gone, its index
    /// dropped), and has ended.
    Ended,
}

impl LiveQuery {
    /// The channel: to wait on it with others.
    pub fn channel(&self) -> Handle {
        self.channel
    }

    /// The next event, waiting up to `ticks` for one (100 a second):
    /// None if none came. A service gone says Ended.
    pub fn next(&self, ticks: u64) -> Option<LiveEvent> {
        crate::object_wait_until(&[self.channel], crate::ticks().saturating_add(ticks)).ok()??;
        // Uncleared: read no further than what came (message_buffer.rs).
        let mut message = MessageBuffer::uncleared();
        let n = match crate::receive(self.channel, &mut message[..], &mut []) {
            Ok((n, _)) => n,
            Err(crate::Error::PeerClosed) => return Some(LiveEvent::Ended),
            Err(_) => return None,
        };
        let (&code, rest) = message[..n].split_first()?;
        let path = String::from_utf8_lossy(rest).into_owned();
        Some(match code {
            protocol::event::ENTERED => LiveEvent::Entered(path),
            protocol::event::LEFT => LiveEvent::Left(path),
            protocol::event::MOVED => match path.split_once('\0') {
                Some((from, to)) => LiveEvent::Moved(String::from(from), String::from(to)),
                None => LiveEvent::Ended,
            },
            protocol::event::CURRENT => LiveEvent::Current,
            protocol::event::OVERFLOWED => LiveEvent::Overflowed,
            _ => LiveEvent::Ended,
        })
    }
}

impl Drop for LiveQuery {
    fn drop(&mut self) {
        let _ = crate::close(self.channel);
    }
}

/// What a watch hears. A name is of what changed in a watched directory;
/// empty for the watched file or directory itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Made, or moved here.
    Made(String),
    /// A file's bytes or time changed.
    Changed(String),
    /// Removed, or moved away.
    Removed(String),
    /// Renamed from the first to the second. For the watched thing
    /// itself: "" and its new path from the root.
    Renamed(String, String),
    /// Events were lost, the channel being full: anything may have
    /// changed since the last one read.
    Overflowed,
}

impl Watch {
    /// The channel: to wait on it with others.
    pub fn channel(&self) -> Handle {
        self.channel
    }

    /// The next event, waiting up to `ticks` for one (100 a second):
    /// None if none came - or the service is gone.
    pub fn next(&self, ticks: u64) -> Option<Event> {
        crate::object_wait_until(&[self.channel], crate::ticks().saturating_add(ticks)).ok()??;
        // Uncleared: read no further than what came (message_buffer.rs).
        let mut message = MessageBuffer::uncleared();
        let (n, _) = crate::receive(self.channel, &mut message[..], &mut []).ok()?;
        let (&code, rest) = message[..n].split_first()?;
        let text = String::from_utf8_lossy(rest).into_owned();
        Some(match code {
            protocol::event::MADE => Event::Made(text),
            protocol::event::CHANGED => Event::Changed(text),
            protocol::event::REMOVED => Event::Removed(text),
            protocol::event::RENAMED => match text.split_once('\0') {
                Some((from, to)) => Event::Renamed(String::from(from), String::from(to)),
                None => Event::Renamed(text, String::new()),
            },
            _ => Event::Overflowed,
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = crate::close(self.channel);
    }
}

/// A ring for path requests (K251 step 3, k251-rings-1;
/// `fileserver::rings`): many requests to the file service through
/// memory shared with it, each answered there - one wake-up each way for
/// a batch, instead of a system call to send each request and one to
/// receive each answer. Names are from the directory the `Files`'
/// `requests` channel is (not its `directory`, nor its mounts). Only the
/// requests `fileserver::rings::takes` names come through it.
///
/// Its own private root (a twin, open::HERE) carries it: the ring is the
/// service's memory, granted on that channel alone, its requests served
/// as on it. Dropped: the twin and the doorbell closed, and the service
/// lets the ring go.
pub struct FileRing {
    /// Kept open, for the ring goes when it closes (and asked again only
    /// by `second_ring`).
    twin: File,
    doorbell: Handle,
    base: *mut u8,
    client: fileserver::rings::Client,
    patience: u64,
    /// Waits for an answer that ran their whole RING_LOOK_NS and found
    /// one there after (`late_wakes`).
    late: u64,
    /// System calls this side made for the other (`counts`): doorbells
    /// rung, and waits for an answer.
    rung: u64,
    slept: u64,
    /// The doorbell owed to a sleeping service (`fileserver::rings::Bell`):
    /// rung when this side is about to wait for an answer, or once a
    /// turn's requests wait for it (or `flush`) - so a batch costs one
    /// doorbell, not one each while the service, woken by the first,
    /// takes them as they come (1 CPU: 7999-8126 doorbells for 10000
    /// requests, rung at once or at each `answer`). A ring that fails
    /// stays owed.
    bell: fileserver::rings::Bell,
}

// SAFETY: the mapping is this value's alone (only unmapped by its drop),
// and the ring's ends are Send.
unsafe impl Send for FileRing {}

/// How long one wait for an answer sleeps before it looks whether the
/// service is still there (its doorbell closed): a second - far longer
/// than a request takes, so that a wait that runs out and then finds its
/// answer says a wake-up was lost (`late_wakes`).
const RING_LOOK_NS: u64 = 1_000_000_000;

impl Files {
    /// A ring for this `Files`' path requests; Refused(BadRequest) where
    /// the service has none (one from before K251's step 3, or a channel
    /// that cannot answer in place), Busy where it keeps as many as it
    /// may - the caller keeps to messages then.
    pub fn ring(&self) -> Result<FileRing, FileError> {
        let twin = open_twin(self.requests, self.patience, 0).map_err(|_| FileError::Refused(Status::BadRequest))?;
        let (doorbell, theirs) = crate::channel_create().map_err(FileError::Unreachable)?;
        let failed = |error| {
            let _ = crate::close(doorbell);
            Err(error)
        };
        let memory = match ask_ring(&twin, self.patience, theirs) {
            Ok(memory) => memory,
            Err(error) => return failed(error),
        };
        let size = crate::memory_size(memory).unwrap_or(0);
        let base = (size >= fileserver::rings::MEMORY as u64).then(|| crate::memory_map(memory, true).ok()).flatten();
        // The mapping keeps the object.
        let _ = crate::close(memory);
        let Some(base) = base else {
            return failed(FileError::Refused(Status::BadRequest));
        };
        // SAFETY: the mapping is MEMORY bytes or more (its size, above),
        // page-aligned, made zeroed by the service, and kept until this
        // is dropped; the service's `Served` is the one other user.
        let Some(client) = (unsafe { fileserver::rings::Client::new(base) }) else {
            let _ = crate::memory_unmap(base);
            return failed(FileError::Refused(Status::BadRequest));
        };
        Ok(FileRing { twin, doorbell, base, client, patience: self.patience, late: 0, rung: 0, slept: 0, bell: fileserver::rings::Bell::default() })
    }

    /// RING asked on a private root of this `Files` with `doorbell` - any
    /// handle - as its doorbell: what the service answers, the memory
    /// it gives closed. For fsbench's checks of what the service refuses
    /// (a doorbell that is not a channel); not for programs.
    #[doc(hidden)]
    pub fn ring_asked_with(&self, doorbell: Handle) -> Result<(), FileError> {
        let twin = open_twin(self.requests, self.patience, 0).map_err(|_| FileError::Refused(Status::BadRequest))?;
        ask_ring(&twin, self.patience, doorbell).map(|memory| {
            let _ = crate::close(memory);
        })
    }
}

/// RING asked in place on `twin` with `doorbell` (sent: the service's
/// from then on): the memory object it answers with.
fn ask_ring(twin: &File, patience: u64, doorbell: Handle) -> Result<Handle, FileError> {
    let mut reply = MessageBuffer::zeroed();
    let mut memory = [0 as Handle; 1];
    let way = Way { channel: twin.channel, line: Some(&twin.line) };
    match exchange_for(way, patience, Request::new(protocol::RING, "", 0), &[doorbell], &mut reply, &mut memory)? {
        (_, 1) => Ok(memory[0]),
        (_, count) => {
            close_all(&memory[..count]);
            Err(FileError::Refused(Status::BadRequest))
        }
    }
}

impl FileRing {
    /// The request put in the ring: its tag, which its answer comes
    /// with. Not yet sent if the service sleeps: rung once BELL_AFTER
    /// wait, or when `answer` is about to wait, or by `flush`. Refused(Busy): the ring holds as many as it may - take an
    /// answer first. Refused(BadRequest): not a request a ring takes.
    /// Unreachable(PeerClosed): the ring is broken, or the service gone.
    pub fn submit(&mut self, op: u8, name: &str, number: u64, data: &[u8]) -> Result<u32, FileError> {
        let mut message = MessageBuffer::uncleared();
        let length = Request { op, name, number, data }.encode(&mut message).ok_or(FileError::Refused(Status::BadName))?;
        match self.client.submit(&message[..length]) {
            Ok((tag, ring)) => {
                // Rung when this side waits (`answer`, `flush`), or once
                // a turn's requests wait. (A ring that fails here stays
                // owed: `answer` rings again, and says why it cannot.)
                if self.bell.submitted(ring) {
                    let _ = self.flush();
                }
                Ok(tag)
            }
            Err(fileserver::rings::Refused::Full) => Err(FileError::Refused(Status::Busy)),
            Err(fileserver::rings::Refused::NotTaken) => Err(FileError::Refused(Status::BadRequest)),
            Err(fileserver::rings::Refused::Broken) => Err(FileError::Unreachable(Error::PeerClosed)),
        }
    }

    /// The next answer, waited for: its tag and length in `reply` (the
    /// status byte first, as an answer by message). Unreachable(TimedOut)
    /// after the `Files`' patience with nothing; Refused(BadRequest) if
    /// no request is waiting for one.
    pub fn answer(&mut self, reply: &mut [u8; MESSAGE_MAX]) -> Result<(u32, usize), FileError> {
        let deadline = crate::ticks().saturating_add(self.patience);
        loop {
            match self.client.answer(reply) {
                Ok(Some((tag, length, ring))) => {
                    if ring {
                        // The service waits for room: rung now (failing,
                        // still owed, and rung by the next wait).
                        self.bell.owe();
                        let _ = self.flush();
                    }
                    return Ok((tag, length));
                }
                Ok(None) => {}
                Err(_) => return Err(FileError::Unreachable(Error::PeerClosed)),
            }
            if self.client.in_flight() == 0 {
                return Err(FileError::Refused(Status::BadRequest));
            }
            // About to wait: what was submitted goes now.
            self.flush()?;
            if !self.client.sleep() {
                continue;
            }
            // Woken by the service's FUTEX_WAKE_SHARED once it writes an
            // answer: it clears the word first, so a wake between the
            // look above and this wait is never lost.
            self.slept += 1;
            let waited = crate::futex_wait_shared_once(self.client.sleep_word(), 1, crate::monotonic_ns().saturating_add(RING_LOOK_NS));
            self.client.awake();
            if waited == Err(Error::TimedOut) {
                // (Says it sleeps again only to look: an answer there
                // takes the flag back.)
                if !self.client.sleep() {
                    // An answer came, and its wake-up did not.
                    self.late += 1;
                    continue;
                }
                self.client.awake();
                // Nothing is ever sent on the doorbell to this side:
                // ready means the service closed it.
                if !matches!(crate::poll(&[self.doorbell]), Ok(None)) {
                    return Err(FileError::Unreachable(Error::PeerClosed));
                }
                if crate::ticks() >= deadline {
                    return Err(FileError::Unreachable(Error::TimedOut));
                }
            }
        }
    }

    /// Requests in the ring whose answers are not yet read.
    pub fn in_flight(&self) -> usize {
        self.client.in_flight()
    }

    /// Waits for an answer that ran out (a second) with the answer there
    /// by then: wake-ups lost, or a service that took a second over a
    /// request. Measured by fsbench, which says how many.
    pub fn late_wakes(&self) -> u64 {
        self.late
    }

    /// The system calls this side has made for the service since it was
    /// had: doorbells rung, and waits for an answer (each a futex wait).
    /// While both sides are busy, neither: what K251's step 4 saves.
    pub fn counts(&self) -> (u64, u64) {
        (self.rung, self.slept)
    }

    /// The requests submitted sent on their way: the service rung, if it
    /// sleeps and has not been. `answer` does this before it waits; a
    /// program that submits and does other work before it asks for
    /// answers calls it.
    /// Unreachable: the doorbell could not be rung (the service gone,
    /// most likely) - still owed, rung again at the next chance.
    pub fn flush(&mut self) -> Result<(), FileError> {
        if !self.bell.due() {
            return Ok(());
        }
        self.rung += 1;
        // A doorbell full of bytes rings already.
        let sent = crate::send(self.doorbell, &[1], &[]);
        self.bell.rung(matches!(sent, Ok(()) | Err(Error::QueueFull)));
        match sent {
            Ok(()) | Err(Error::QueueFull) => Ok(()),
            Err(error) => Err(FileError::Unreachable(error)),
        }
    }

    /// A second RING asked on this ring's channel: what the service
    /// answers - Busy, one ring a channel. For fsbench's check; not for
    /// programs.
    #[doc(hidden)]
    pub fn second_ring(&self) -> Result<(), FileError> {
        let (ours, theirs) = crate::channel_create().map_err(FileError::Unreachable)?;
        let asked = ask_ring(&self.twin, self.patience, theirs).map(|memory| {
            let _ = crate::close(memory);
        });
        let _ = crate::close(ours);
        asked
    }
}

impl Drop for FileRing {
    fn drop(&mut self) {
        let _ = crate::close(self.doorbell);
        let _ = crate::memory_unmap(self.base);
        // (`twin` closes its channel as it drops, after this.)
    }
}
