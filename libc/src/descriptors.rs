//! File descriptors: open, read, write, lseek, close, unlink - and
//! rename and isatty, which take a path or a descriptor too. A
//! descriptor can also be a socket (sockets.rs); read, write and close
//! work on those here as well.
//!
//! A descriptor is a small number a C program holds in place of "the
//! thing I am reading or writing". 0, 1 and 2 are there from the
//! start: standard input, output and error. `open` hands out the rest.
//!
//! On Unix the kernel keeps the table those numbers index, and for an
//! open file it remembers where the program has got to. Here the kernel
//! knows nothing of files, so the table is here, in the program's own
//! memory, and an open file is
//!
//!     a channel   to the file service, for that one file (J60): the
//!                 service knows which file it is, so the requests on
//!                 it name nothing
//!     an offset   where the next read or write starts
//!     the flags   it was opened with
//!     the path    it was opened by, for the few calls that want a name
//!                 (fchdir, fdopendir)
//!
//! `read` asks for bytes from that offset on the file's channel, and
//! moves the offset on. `lseek` only changes a number. `close` closes
//! the channel when no `dup` of the descriptor is left, and the service
//! lets the file go.
//!
//! Because the channel is the file and not its name, a descriptor
//! behaves as Unix's does: rename the file while it is open, and the
//! descriptor still reads and writes it; remove it, and the descriptor
//! keeps it - the name is gone, the file is not, until it is closed.
//! And the channel can be handed to another program (spawn.rs), which
//! then has that file, whatever happens to its name.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use core::ptr;
use core::sync::atomic::Ordering;

use taaj::sync::{Lock, Mutex};

use taaj::files::{FileError, Files, Kind};
use taaj::Error;

use crate::errno::*;

// The flags of open, with the values Linux gives them (fcntl.h).
// Reading, writing or both is a number in the lowest two bits, not a
// bit each: 0 to read, 1 to write, 2 (O_RDWR) for both. 3 is nothing.
const O_RDONLY: c_int = 0;
const O_WRONLY: c_int = 1;
const O_ACCMODE: c_int = 3;
const O_CREAT: c_int = 0o100;
const O_EXCL: c_int = 0o200;
const O_TRUNC: c_int = 0o1000;
const O_APPEND: c_int = 0o2000;
/// fcntl.h's O_DSYNC and O_SYNC (Linux's numbers; O_SYNC includes
/// O_DSYNC's bit): each write returns once it is on the disk
/// (write-batch-1, `synced_write`).
const O_DSYNC: c_int = 0o10000;
const O_SYNC: c_int = 0o4010000;
pub(crate) const O_DIRECTORY: c_int = 0o200000;
/// fcntl.h's: open no name that is itself a symbolic link (ELOOP).
pub(crate) const O_NOFOLLOW: c_int = 0o400000;

const SEEK_SET: c_int = 0;
const SEEK_CUR: c_int = 1;
const SEEK_END: c_int = 2;

/// Most descriptors a program may have open at once, the three it
/// starts with among them. 256: a descriptor handed to a program it
/// starts is numbered in a byte (abi::descriptors), and the kernel lets
/// a process hold 1024 handles (abi::HANDLES_MAX). It was 32, and cargo
/// on TheTaaJ, building four crates at once, could not start the fifth
/// rustc: its pipes and files took them all ("too many open descriptors",
/// kernel-build-1; CPython's test_tempfile met it too, k264-1).
pub(crate) const OPEN_MAX: usize = 256;

/// Close-on-exec, a bit per descriptor.
const CLOEXEC_WORDS: usize = OPEN_MAX / 64;
const _: () = assert!(OPEN_MAX % 64 == 0 && OPEN_MAX - 1 <= u8::MAX as usize && OPEN_MAX <= abi::HANDLES_MAX);

/// What a descriptor stands for. Cloning it is what `dup` does: the
/// copy shares the file, socket or pipe end - and so, between threads,
/// one thread may read a pipe while another writes to it (see `read`).
#[derive(Clone)]
pub(crate) enum Open {
    Input,
    Output,
    Error,
    /// /dev/tty opened to read and write (j65-tty-1): the keyboard read,
    /// as standard input is when it is the keyboard, and the screen
    /// written, as standard error is.
    Terminal,
    /// Shared with the descriptors `dup` made of it: one offset, moved
    /// by a read through any of them - POSIX's "open file description".
    File(SharedFile),
    /// Shared with the descriptors `dup` made of it, unread bytes and
    /// all.
    Socket(Shared<crate::sockets::Socket>),
    /// One end of a stream channel: a pipe's (pipes.rs). Shared with
    /// the descriptors `dup` made of it.
    PipeRead(crate::pipes::ReadEnd),
    PipeWrite(crate::pipes::WriteEnd),
    /// A shared memory object shm_open gave (J59, shm.rs): mapped, sized
    /// and looked at, not read or written. Shared with the descriptors
    /// `dup` made of it.
    Shm(Shared<crate::shm::ShmObject>),
    /// A window's channel, watched and never read (qt-1,
    /// taaj_window_fd): poll and select say POLLIN when the display has
    /// sent the window something; read and write are EBADF. The handle
    /// is the window's, not this descriptor's: closing the descriptor
    /// leaves the window open, and taaj_window_close closes the
    /// descriptor it gave.
    Watch(taaj::Handle),
}

/// Something the descriptors that `dup` made share, with a lock of its
/// own: a thread uses it with only that lock held, not the table's.
pub(crate) type Shared<T> = Arc<Mutex<T>>;

pub(crate) fn shared<T>(value: T) -> Shared<T> {
    Arc::new(Mutex::new(value))
}

/// A file open, as its descriptors share it.
pub(crate) type SharedFile = Shared<File>;

/// The start of a picked file's `File::path` (k275-chooser-1): with no
/// '/' in front, as no path here has, so nothing takes it for one.
pub(crate) const CHOSEN_PATH: &str = "chooser:";

/// A descriptor for a file newly open.
fn file(file: File) -> Open {
    Open::File(shared(file))
}

pub(crate) struct File {
    /// The file's own channel to the file service: closed when the last
    /// descriptor sharing this File is closed.
    pub(crate) file: taaj::files::File,
    /// From the root, with the '/' in front: the name it was opened by,
    /// whatever directory that was said in. Only for the calls that need
    /// a name - it is not kept up to date if the file is renamed. Or, for
    /// a file the user picked in the file chooser (window.rs's
    /// taaj_window_chosen_fd), CHOSEN_PATH and its name: not a path in
    /// this program's namespace at all - the file is the chooser's - so
    /// never one that names something here (fstat looks for no mount on
    /// it, fchdir and fdopendir refuse it, ENOTDIR).
    pub(crate) path: String,
    pub(crate) offset: u64,
    pub(crate) flags: c_int,
    /// What a `read` of more than a message comes through (fread-big-1):
    /// one memory object, kept while the file is open, grown to the
    /// largest read (at most 4 MiB), let go when the File is.
    pub(crate) window: taaj::files::ReadWindow,
    /// Reads answered with no message while the file is as it was opened
    /// (fs-pages-2, `taaj::files::File::read_shared`): its end, and from
    /// the second read on its bytes, from the service's shared object of
    /// it. Let go when the File is.
    pub(crate) share: taaj::files::ReadShare,
}

impl File {
    /// A file newly open, at its start or `offset`.
    pub(crate) fn new(file: taaj::files::File, path: String, offset: u64, flags: c_int) -> File {
        File { file, path, offset, flags, window: taaj::files::ReadWindow::new(), share: taaj::files::ReadShare::new() }
    }

    fn reads(&self) -> bool {
        self.flags & O_ACCMODE != O_WRONLY
    }

    pub(crate) fn writes(&self) -> bool {
        self.flags & O_ACCMODE != O_RDONLY
    }
}

pub(crate) struct State {
    /// The descriptors: the number is the index.
    pub(crate) table: Vec<Option<Open>>,
    /// Close-on-exec, one bit per descriptor: those a program this one
    /// starts does not get (spawn.rs). Every new descriptor starts
    /// without it.
    pub(crate) cloexec: [u64; CLOEXEC_WORDS],
    /// The file service: not asked for until a file is first opened,
    /// and then once (the outer Option) - a program may have been
    /// given none (the inner). Shared, so that a thread can read a file
    /// with the table let go.
    pub(crate) files: Option<Option<Arc<Files>>>,
    /// The network service, the same way: asked for at the first
    /// socket.
    pub(crate) net: Option<Option<Arc<taaj::net::Net>>>,
}

/// Standard input, behind its own lock: a thread waiting for a key
/// holds only this one.
static INPUT: Mutex<Option<taaj::Input>> = Mutex::new(None);

/// Standard input (or /dev/tty) read: up to `out.len()` bytes, waiting
/// until there are some; 0 at the end. -1 with EINTR if a handler
/// installed without SA_RESTART ran on this thread while it waited
/// (eintr-1, interrupt.rs): the wait is made here, on the channel, and
/// the read only once a read would not wait. (A keyboard is asked for
/// its line by `ready`, once, as by `read`.)
fn read_input(out: &mut [u8]) -> isize {
    let unless = crate::interrupt::Unless::restartable();
    let mut input = INPUT.lock();
    let input = input.get_or_insert_with(taaj::input);
    // The keyboard in a raw mode this program set with VMIN and VTIME
    // (K45, k45-tty-1): POSIX's timed read, which waits in `read_for`
    // itself - not cut short by a handler (EINTR) as the plain wait
    // below is (stack-night-2: eintr-1's wait and k45-tty-1's timing
    // together). A file or a pipe as standard input is never timed, as
    // on Linux.
    if let Some((min, time)) = crate::terminal::read_timing().filter(|_| taaj::input_is_keyboard()) {
        return input.read_for(out, min, time) as isize;
    }
    loop {
        let (bytes, ended) = input.ready();
        let channel = input.handle();
        if bytes || ended || channel.is_none() {
            return input.read(out) as isize;
        }
        if let Some(channel) = channel {
            if unless.wait_ready(channel) == Err(Error::Interrupted) {
                return fail(crate::errno::EINTR);
            }
        }
    }
}

/// The keyboard asked ahead for its next keys (k45-tty-1's review): a raw
/// mode timed by VMIN and VTIME was just set. Not while a read is waiting
/// (it asked already).
pub(crate) fn input_want_ahead() {
    if let Some(mut input) = INPUT.try_lock() {
        if taaj::input_is_keyboard() {
            input.get_or_insert_with(taaj::input).want_ahead();
        }
    }
}

/// An asking sent ahead taken back (k45-tty-1's review): a mode whose
/// reads are not timed was set, or an exec is next. Not while a read is
/// waiting: that one is asking for itself.
pub(crate) fn input_unwant() {
    if let Some(mut input) = INPUT.try_lock() {
        if let Some(input) = input.as_mut() {
            input.unwant();
        }
    }
}

/// Before an exec (k45-tty-1's second review): an asking sent ahead
/// taken back and its answer waited for (up to a second), then the keys
/// this program was sent and did not read given back to the shell, for
/// the next program to read first (taaj's `Input::give_back`). Not while
/// another thread is reading (it holds the input).
pub(crate) fn input_give_back() {
    if let Some(mut input) = INPUT.try_lock() {
        if let Some(input) = input.as_mut() {
            input.unwant();
            input.give_back(taaj::ticks() + 100);
            return;
        }
    }
    // Standard input never read here, or another thread reading it (it
    // holds the input, and what it holds is lost): the give-back's end
    // alone, straight on the channel (k45-tty-1's fifth review) - it
    // clears the shell's record of what was sent this input, so that
    // the next image cannot confirm a guess at what this one read. Only
    // while descriptor 0 is the keyboard's channel still: a closed one's
    // handle number may be another's by now.
    if taaj::input_is_keyboard() && with(|state| matches!(state.table.first(), Some(Some(Open::Input)))) {
        if let Some(channel) = taaj::stdin() {
            let _ = taaj::send_patiently(channel, &[abi::stream::GIVE_BACK]);
        }
    }
}

/// For tests only (ctty's inject check, k45-tty-1's third review): a
/// give-back of `length` bytes at `bytes` sent on standard input's
/// channel as a program could, in one message (abi::stream::GIVE_BACK,
/// then the bytes, then GIVE_BACK alone) - bytes the shell never sent it,
/// which the shell must refuse. 0 if sent, -1 if not.
///
/// # Safety
/// `bytes` points to `length` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn __taaj_test_give_back(bytes: *const u8, length: usize) -> core::ffi::c_int {
    // SAFETY: the caller's promise.
    let bytes = unsafe { core::slice::from_raw_parts(bytes, length) };
    let Some(channel) = INPUT.try_lock().and_then(|mut input| input.get_or_insert_with(taaj::input).handle()) else { return -1 };
    let mut message = alloc::vec::Vec::with_capacity(1 + length);
    message.push(abi::stream::GIVE_BACK);
    message.extend_from_slice(bytes);
    if taaj::send_patiently(channel, &message).is_err() || taaj::send_patiently(channel, &[abi::stream::GIVE_BACK]).is_err() {
        return -1;
    }
    0
}

/// The exec after `input_give_back` failed (k45-tty-1's third review):
/// the next read of standard input asks again.
pub(crate) fn input_exec_failed() {
    if let Some(mut input) = INPUT.try_lock() {
        if let Some(input) = input.as_mut() {
            input.exec_failed();
        }
    }
}

/// Whether reading standard input would not wait - `(bytes, ended)` -
/// and the channel to wait on until it would. None while another thread
/// is reading it (and holds it): then only its channel is known.
pub(crate) fn input_ready() -> Option<((bool, bool), Option<taaj::Handle>)> {
    let mut input = INPUT.try_lock()?;
    let input = input.get_or_insert_with(taaj::input);
    Some((input.ready(), input.handle()))
}

/// Standard input's bytes taken from its channel and not yet read, taken
/// out, with the channel: for spawn.rs, which hands them to a new program
/// ahead of the channel's (`forwarded`). None if nothing is held - or
/// while another thread is reading it (it holds them, and waits for the
/// next message itself), as `Reader::take_held`.
pub(crate) fn take_input_held() -> Option<(alloc::vec::Vec<u8>, taaj::Handle)> {
    let mut input = INPUT.try_lock()?;
    let input = input.as_mut()?;
    let channel = input.handle()?;
    let held = input.take_held();
    (!held.is_empty()).then_some((held, channel))
}

/// What descriptor `fd` stands for now, if anything.
pub(crate) fn open_at(fd: c_int) -> Option<Open> {
    with(|state| usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::clone))
}

impl State {
    /// The file service, asked for the first time it is needed; None if
    /// this program was not given one.
    pub(crate) fn files(&mut self) -> Option<&Arc<Files>> {
        self.files.get_or_insert_with(|| taaj::file_service().map(Arc::new)).as_ref()
    }

    /// What descriptor `fd` stands for: a copy to use once the table is
    /// let go.
    fn entry(&mut self, fd: c_int) -> Option<Open> {
        usize::try_from(fd).ok().and_then(|fd| self.table.get(fd)).and_then(Option::as_ref).cloned()
    }

    fn new() -> State {
        let mut table = Vec::with_capacity(OPEN_MAX);
        table.extend([Some(Open::Input), Some(Open::Output), Some(Open::Error)]);
        let mut state = State { table, cloexec: [0; CLOEXEC_WORDS], files: None, net: None };
        state.inherit();
        state
    }

    /// The descriptors from 2 on whoever started this program handed
    /// down (abi::startup::DESCRIPTORS, abi::descriptors) - 2 when it is
    /// a pipe or a file, not the screen (spawn.rs `standard_for`): a
    /// file as its channel, with its name, place and flags; a pipe's
    /// end, or another stream, as the channel itself. The parent filled the channel and
    /// closed its end before this program started, so reading stops at
    /// the last message instead of waiting.
    fn inherit(&mut self) {
        use abi::descriptors::Entry;
        let Some(channel) = taaj::descriptors() else { return };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; 1];
        let mut mounts = Vec::new();
        while let Ok((length, count)) = taaj::receive(channel, &mut message, &mut handles) {
            let handle = (count == 1).then_some(handles[0]);
            let entry = Entry::decode(&message[..length]).filter(|entry| entry.has_handle() == handle.is_some());
            // The parent's umask (J122): this program's from the start.
            if let Some(Entry::Mask { mask }) = entry {
                crate::mask::set(u32::from(mask));
                continue;
            }
            // One of the parent's mounts: kept for the namespace, below.
            if let (Some(Entry::Mount { path }), Some(handle)) = (&entry, handle) {
                if let Ok(directory) = taaj::files::File::from_handle(handle) {
                    mounts.push((String::from(*path), directory));
                }
                continue;
            }
            let slot = entry.as_ref().map(|entry| usize::from(entry.descriptor())).filter(|&slot| (2..OPEN_MAX).contains(&slot));
            let (Some(entry), Some(slot)) = (entry, slot) else {
                // Not one this library can use: dropped, its handle closed.
                if let Some(handle) = handle {
                    let _ = taaj::close(handle);
                }
                continue;
            };
            let open = match (entry, handle) {
                // The file itself: a program given no file service can
                // still use one it was handed.
                (Entry::File { flags, offset, path, .. }, Some(handle)) => match taaj::files::File::from_handle(handle) {
                    Ok(handle) => file(File::new(handle, String::from(path), offset, flags)),
                    Err(_) => continue, // from_handle's File closed it
                },
                (Entry::Read { .. }, Some(handle)) => Open::PipeRead(Arc::new(crate::pipes::Reader::new(handle))),
                (_, Some(handle)) => Open::PipeWrite(Arc::new(crate::pipes::Writer::new(handle))),
                (_, None) => continue, // ruled out above
            };
            while self.table.len() <= slot {
                self.table.push(None);
            }
            self.table[slot] = Some(open);
        }
        let _ = taaj::close(channel);
        if !mounts.is_empty() {
            self.namespace(mounts);
        }
    }

    /// The parent's namespace (J62), its mounts in the order they were
    /// made: the files this program reaches by name. Made now, not when
    /// first used, so that the directories are this program's from the
    /// start. A program given mounts and no file service still has
    /// what is mounted (handle 0 for the root: every request there
    /// fails).
    fn namespace(&mut self, mounts: Vec<(String, taaj::files::File)>) {
        let mut files = taaj::file_service().unwrap_or_else(|| Files::new(0));
        for (path, directory) in mounts {
            if let Ok(mounted) = files.mounted(&path, directory) {
                files = mounted;
            }
        }
        self.files = Some(Some(Arc::new(files)));
    }

    /// The lowest number not in use: what C promises `open` returns.
    /// Without close-on-exec, as every new descriptor starts.
    pub(crate) fn free_slot(&mut self) -> Option<usize> {
        let slot = match self.table.iter().position(Option::is_none) {
            Some(slot) => slot,
            None if self.table.len() < OPEN_MAX => {
                self.table.push(None);
                self.table.len() - 1
            }
            None => return None,
        };
        self.set_cloexec(slot, false);
        Some(slot)
    }

    /// Marks descriptor `slot` close-on-exec, or not.
    pub(crate) fn set_cloexec(&mut self, slot: usize, on: bool) {
        if slot < OPEN_MAX {
            let (word, bit) = (slot / 64, 1u64 << (slot % 64));
            if on {
                self.cloexec[word] |= bit;
            } else {
                self.cloexec[word] &= !bit;
            }
        }
    }

    pub(crate) fn is_cloexec(&self, slot: usize) -> bool {
        slot < OPEN_MAX && self.cloexec[slot / 64] & (1u64 << (slot % 64)) != 0
    }
}

/// The one State - the table of descriptors - behind a futex lock
/// (taaj::sync): one thread at a time changes it. Nothing that may wait
/// - for input, a pipe, a socket, the file service - is done with it
/// held: `read` and `write` take what the descriptor stands for out of
/// the table, let the table go, and wait holding only that thing's own
/// lock. Otherwise a thread waiting to read a pipe would keep the
/// thread that writes to it out of the table, and both would wait for
/// ever.
struct StateLock {
    locked: Lock,
    state: UnsafeCell<Option<State>>,
}

// SAFETY: `state` is reached only while `locked` is held.
unsafe impl Sync for StateLock {}

static STATE: StateLock = StateLock { locked: Lock::new(), state: UnsafeCell::new(None) };

/// Whether the table has been made (`with`'s first call): the signal
/// set-up makes it then, but never again (`made`).
static MADE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub(crate) fn made() -> bool {
    MADE.load(Ordering::Acquire)
}

/// Runs `f` on the table, its lock held. No signal handler runs on this
/// thread meanwhile (threads::signals_wait, wake-lost-1): one that
/// called write() - async-signal-safe, and what libuv's handler does -
/// would wait for this lock, which its own thread holds, for ever. A
/// signal that comes meanwhile is delivered as the lock is let go.
/// Waiting starts before the lock is taken and ends after it is let go:
/// a signal in either gap would find the lock held by its own thread.
pub(crate) fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    crate::threads::signals_wait();
    STATE.locked.lock();
    // SAFETY: the lock is held, so this is the only reference.
    let state = unsafe { &mut *STATE.state.get() };
    if state.is_none() {
        make(state);
    }
    let Some(table) = state.as_mut() else { unreachable!("the table was just made") };
    let result = f(table);
    MADE.store(true, Ordering::Release);
    STATE.locked.unlock();
    if crate::threads::signals_go() {
        // Delivers what came while this ran.
        crate::threads::run_waiting();
    }
    result
}

/// The table made, once (`with`'s first call). Apart, never inlined
/// (signal-safe-1): State::new reads the inherited descriptors into a
/// message's room on the stack, 16 KiB, and `get_or_insert_with(State::new)`
/// in `with` gave every call - every read, write and close, a handler's
/// on a 4 KiB signal stack too - that frame, touched page by page as it
/// was entered, whether the table was made or not: a handler's write()
/// on a MINSIGSTKSZ signal stack ran 13 KiB past its end.
#[cold]
#[inline(never)]
fn make(state: &mut Option<State>) {
    *state = Some(State::new());
}

/// Leaves the reason in errno and gives the -1 that says "look there".
pub(crate) fn fail<T: From<i8>>(code: c_int) -> T {
    errno.store(code, Ordering::Relaxed);
    T::from(-1)
}

/// The file service's reasons, as errno numbers.
pub(crate) fn reason(error: FileError) -> c_int {
    use taaj::files::Status as No;
    match error {
        FileError::Refused(No::NotFound) => ENOENT,
        FileError::Refused(No::BadName | No::IntoItself) => EINVAL,
        FileError::Refused(No::TooBig) => EFBIG,
        FileError::Refused(No::Full) => ENOSPC,
        FileError::Refused(No::ReadOnly) => EROFS,
        FileError::Refused(No::NotDirectory) => ENOTDIR,
        FileError::Refused(No::IsDirectory) => EISDIR,
        FileError::Refused(No::NotEmpty) => ENOTEMPTY,
        FileError::Refused(No::Exists) => EEXIST,
        FileError::Refused(No::Busy) => ENFILE,
        FileError::Refused(No::CrossMount) => crate::errno::EXDEV,
        FileError::Refused(No::MountPoint) => crate::errno::EBUSY,
        // No hard links on this file system (J109): as Linux says of FAT.
        FileError::Refused(No::NotPermitted) => crate::errno::EPERM,
        // Attributes (J111): none of that name; none kept here.
        FileError::Refused(No::NoAttribute) => crate::errno::ENODATA,
        FileError::Refused(No::NotSupported) => crate::errno::ENOTSUP,
        // A query (J112) that is not one, or that no index answers.
        FileError::Refused(No::BadQuery) => EINVAL,
        FileError::Refused(No::NotIndexed) => crate::errno::ENOTSUP,
        FileError::Refused(No::Quota) => crate::errno::EDQUOT,
        // A name past 255 bytes (J118).
        FileError::Refused(No::NameTooLong) => crate::errno::ENAMETOOLONG,
        // A USB stick taken out from under /mnt/usb.
        FileError::Refused(No::NoMedium) => crate::errno::ENOMEDIUM,
        // The system disk encrypted and not unlocked yet (K109): Linux's
        // fscrypt says ENOKEY of a locked directory, which this libc has
        // not; EACCES, as for a file one may not read.
        FileError::Refused(No::Locked) => EACCES,
        // Still a link after LINKS_MAX of them were followed (J77); a
        // link where O_NOFOLLOW said not to follow one (k264-3).
        FileError::Refused(No::Link | No::IsLink) => crate::errno::ELOOP,
        // Locks (locks-1): another's in the way, and not to wait; or a
        // wait that would never end.
        FileError::Refused(No::WouldBlock) => crate::errno::EAGAIN,
        FileError::Refused(No::Deadlock) => crate::errno::EDEADLK,
        // A named socket (unix-named-1): nobody listens there; another
        // type does.
        FileError::Refused(No::Refused) => crate::errno::ECONNREFUSED,
        FileError::Refused(No::WrongType) => crate::errno::EPROTOTYPE,
        FileError::Refused(No::BadRequest | No::DiskError | No::Ok | No::Poisoned | No::OldProtocol) => EIO,
        FileError::Unreachable(Error::TimedOut) => ETIMEDOUT,
        FileError::Unreachable(_) => EIO,
    }
}

/// A path from C: text ending in a zero. EINVAL if it is not UTF-8,
/// which no name on this system is; ENAMETOOLONG, as POSIX says, if a
/// name in it is longer than NAME_MAX (limits.h) or the whole is
/// PATH_MAX or longer.
///
/// # Safety
/// `path` must be null or point to a string that ends in a zero byte.
pub(crate) unsafe fn text<'a>(path: *const c_char) -> Result<&'a str, c_int> {
    if path.is_null() {
        return Err(EFAULT);
    }
    // SAFETY: not null, and the caller's promise.
    let path = unsafe { CStr::from_ptr(path) }.to_str().map_err(|_| EINVAL)?;
    if path.len() >= PATH_MAX || path.split('/').any(|name| name.len() > NAME_MAX) {
        return Err(ENAMETOOLONG);
    }
    Ok(path)
}

/// limits.h's NAME_MAX: the longest name in a path. The file protocol's
/// limit (255 since its version 2, J118), which TaajFS (since version
/// 17) and its memory store share.
pub const NAME_MAX: usize = taaj::files::COMPONENT_MAX;

/// `open(path, flags)`, a file it makes 0666 less the umask: for this
/// library's own opens, and C's from before fcntl.c passed the mode.
///
/// # Safety
/// `path` must be null or point to a string that ends in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn __taaj_open(path: *const c_char, flags: c_int) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { __taaj_openat_mode(crate::at::AT_FDCWD, path, flags, 0o666) }
}

/// `openat(dirfd, path, flags)`: as `__taaj_open`, from `dirfd`.
///
/// # Safety
/// `path` must be null or point to a string that ends in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn __taaj_openat(dirfd: c_int, path: *const c_char, flags: c_int) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { __taaj_openat_mode(dirfd, path, flags, 0o666) }
}

/// `openat(dirfd, path, flags, mode)`: open, with `path` taken from the
/// directory `dirfd` is open on (at.rs) - what the C functions `open`
/// and `openat` call (libc/c/fcntl.c), `mode` their third argument
/// (read only with O_CREAT). A file made here gets `mode` less the
/// umask (J122, `mask::plan`): the service makes every file 0644, so a
/// mode that comes to anything else is set once the file is made - and
/// only if it was made here, never on one that was there.
///
/// # Safety
/// `path` must be null or point to a string that ends in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn __taaj_openat_mode(dirfd: c_int, path: *const c_char, flags: c_int, mode: c_uint) -> c_int {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    if flags & O_ACCMODE == O_ACCMODE {
        return fail(EINVAL);
    }
    // A directory is opened to read it, never to write (POSIX's EISDIR).
    if flags & O_DIRECTORY != 0 && flags & O_ACCMODE != O_RDONLY {
        return fail(EISDIR);
    }
    with(|state| {
        let Some(slot) = state.free_slot() else { return fail(EMFILE) };
        let place = match crate::at::place(state, dirfd, name) {
            Ok(place) => place,
            Err(code) => return fail(code),
        };
        if let Some(standard) = standard_device(state, &place.shown, flags) {
            return match standard {
                Ok(open) => {
                    state.table[slot] = Some(open);
                    state.set_cloexec(slot, flags & O_CLOEXEC != 0);
                    slot as c_int
                }
                Err(code) => fail(code),
            };
        }
        // One request does all of it - the checks, making, emptying - in
        // the service, so nothing can change in between. O_NOFOLLOW too
        // (open::NOFOLLOW, k264-3): a name that is itself a symbolic
        // link is refused there, ELOOP, as POSIX and Linux say; links on
        // the way to it are followed, as there. Rust's std
        // (remove_dir_all) and CPython's os.open(..., O_NOFOLLOW) ask it
        // so as never to go through a link - which k264-2's lstat, then
        // open, could not promise: a link put there in between was
        // followed.
        // A directory is opened to read it, but what it gives is the
        // right to name things in it (the *at calls): to change them too,
        // if this program may - POSIX asks only what the program may do,
        // never how the directory was opened.
        let open_as = |flags: c_int| {
            let wanted = open_flags(flags);
            match flags & O_DIRECTORY {
                0 => open_reaching(&place.files, &place.name, wanted),
                _ => match open_reaching(&place.files, &place.name, wanted | taaj::files::open::WRITE) {
                    Err(FileError::Refused(taaj::files::Status::ReadOnly)) => open_reaching(&place.files, &place.name, wanted),
                    opened => opened,
                },
            }
        };
        let mut opened = open_making(flags, mode, &open_as);
        // A directory opened only to read, without O_DIRECTORY, is opened
        // as with it (open-dir-1), as Linux does: POSIX's EISDIR is for
        // opening one to write. CPython's shutil.rmtree, os.fwalk and
        // TemporaryDirectory's cleanup open each directory so, then walk
        // it by the descriptor (fstat, fdopendir, the *at calls). The
        // service says IsDirectory to an open without its DIRECTORY flag,
        // so the second try is only ever made for a directory. O_CREAT
        // (EISDIR, or EEXIST with O_EXCL) and O_TRUNC (EISDIR) on a
        // directory stay refused, as on Linux. Had the directory become
        // a file in between, the retry's NotDirectory is answered by a
        // plain open again: what an open without O_DIRECTORY would say.
        let only_reads = flags & (O_ACCMODE | O_CREAT | O_TRUNC | O_DIRECTORY) == O_RDONLY;
        if only_reads && matches!(opened, Err(FileError::Refused(taaj::files::Status::IsDirectory))) {
            opened = match open_as(flags | O_DIRECTORY) {
                Err(FileError::Refused(taaj::files::Status::NotDirectory)) => open_as(flags),
                opened => opened,
            };
        }
        let (handle, reached) = match opened {
            Ok(opened) => opened,
            Err(error) => return fail(reason(error)),
        };
        // Where it was opened, every link on the way followed - the last
        // one too (k264-3; open-dir-1 followed a directory's last one by
        // a STAT more, `directory_path`): fstat numbers it as stat of the
        // same name does, and a directory's *at names start there.
        // CPython's shutil.rmtree opens what it is given, then refuses
        // unless lstat and fstat agree, so as never to delete through a
        // link (its GH-46010); os.fwalk checks the same way.
        let path = place.whole(&reached);
        state.table[slot] = Some(self::file(File::new(handle, path, 0, flags & !O_CLOEXEC)));
        state.set_cloexec(slot, flags & O_CLOEXEC != 0);
        slot as c_int
    })
}

/// `open_as(flags)`, a file made by it given `mode` less the umask (J122,
/// `mask::plan`) - open's, and posix_spawn's file actions' beyond 2. The
/// service makes every file 0644: a mode that comes to that asks once,
/// as before. Another is set once the file is made, and only if it was
/// made here: with O_EXCL first where O_EXCL was not asked, so that a
/// file made here is told from one that was there; there already, it is
/// opened as asked (a second request, only then). Set on the open file,
/// not by its name (renamed meanwhile, it is still the file); a store
/// that keeps no modes refusing it does not undo the open - the file is
/// made, as POSIX's open must leave it. Not for use inside `with` if
/// the umask may not be taken yet: callers are in it already.
pub(crate) fn open_making(
    flags: c_int,
    mode: c_uint,
    open_as: impl Fn(c_int) -> Result<(taaj::files::File, String), FileError>,
) -> Result<(taaj::files::File, String), FileError> {
    use crate::mask::Plan;
    let (opened, made_mode) = match crate::mask::plan(flags & O_CREAT != 0, flags & O_EXCL != 0, mode, crate::mask::get()) {
        Plan::AsAsked => (open_as(flags), None),
        Plan::Exclusive(mode) => (open_as(flags), Some(mode)),
        Plan::ExclusiveFirst(mode) => match open_as(flags | O_EXCL) {
            Err(FileError::Refused(taaj::files::Status::Exists)) => (open_as(flags), None),
            made => (made, Some(mode)),
        },
    };
    if let (Ok((file, _)), Some(mode)) = (&opened, made_mode) {
        let _ = file.set_mode(mode);
    }
    opened
}

/// `files.open_reached(name, wanted)`: the file, and where it was opened
/// (k264-3). With open::NOFOLLOW the service refuses a symbolic link as
/// the last name itself (IsLink: ELOOP). A service of the protocol's
/// version 2 refuses the flag (BadRequest): then the name is looked at
/// first, as k264-2 did for every one - a link put there between the
/// look and the open is followed, the window O_NOFOLLOW is to close,
/// left only where the service cannot close it.
pub(crate) fn open_reaching(files: &Files, name: &str, wanted: u64) -> Result<(taaj::files::File, String), FileError> {
    use taaj::files::{open, Status};
    match files.open_reached(name, wanted) {
        Err(FileError::Refused(Status::BadRequest)) if wanted & open::NOFOLLOW != 0 => {
            if matches!(files.lstat(name), Ok((Kind::Symlink, _))) {
                return Err(FileError::Refused(Status::IsLink));
            }
            files.open_reached(name, wanted & !open::NOFOLLOW)
        }
        opened => opened,
    }
}

/// /dev/stdin, /dev/stdout, /dev/stderr and /dev/tty (J65), and
/// /proc/self/fd/N (J66; `shown` already says /proc/PID/fd/N, at.rs):
/// not a service's, but this program's own. Each is what the program
/// already holds, so only libc can open it - as on Linux, where the first
/// three are links into /proc/self/fd, and opening one is close to a dup.
///   - stdin, stdout, stderr, /proc/self/fd/N: a second descriptor for
///     0, 1, 2 or N (EBADF if that one is closed);
///   - tty, the terminal: the keyboard to read (ENXIO if this program
///     has none: its input is a file or another program), the screen to
///     write - standard error's, which is always the screen - or both
///     (j65-tty-1: ENXIO with no keyboard, as Linux's with no terminal;
///     it was the screen alone, and a read of it EBADF).
/// None for any other name.
fn standard_device(state: &State, shown: &str, flags: c_int) -> Option<Result<Open, c_int>> {
    let own_fd = format!("/proc/{}/fd/", taaj::process_id());
    let fd = match shown {
        "/dev/stdin" => 0,
        "/dev/stdout" => 1,
        "/dev/stderr" => 2,
        _ if shown.starts_with(&own_fd) => shown[own_fd.len()..].parse::<c_int>().ok()?,
        "/dev/tty" if flags & O_ACCMODE == O_WRONLY => return Some(Ok(Open::Error)),
        "/dev/tty" if !taaj::input_is_keyboard() => return Some(Err(ENXIO)),
        "/dev/tty" if flags & O_ACCMODE == O_RDONLY => return Some(Ok(Open::Input)),
        "/dev/tty" => return Some(Ok(Open::Terminal)),
        _ => return None,
    };
    Some(copy_of(state, fd))
}

/// C's open flags, as the file service's (fileserver's protocol::open).
pub(crate) fn open_flags(flags: c_int) -> u64 {
    use taaj::files::open;
    let mut wanted = match flags & O_ACCMODE {
        O_RDONLY => open::READ,
        O_WRONLY => open::WRITE,
        _ => open::READ | open::WRITE,
    };
    for (c, service) in [(O_CREAT, open::CREATE), (O_EXCL, open::EXCLUSIVE), (O_TRUNC, open::TRUNCATE), (O_DIRECTORY, open::DIRECTORY), (O_NOFOLLOW, open::NOFOLLOW)] {
        if flags & c != 0 {
            wanted |= service;
        }
    }
    wanted
}

/// `close(fd)`: the number is free to be given out again. (A socket's
/// connection is closed with it: what was written is still sent. A
/// pipe's end is closed with its last descriptor.)
#[no_mangle]
pub extern "C" fn close(fd: c_int) -> c_int {
    with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get_mut(fd)).and_then(Option::take) {
        Some(_) => {
            state.set_cloexec(fd as usize, false);
            0
        }
        None => fail(EBADF),
    })
}

/// `read(fd, buffer, count)`: up to `count` bytes, from where the
/// descriptor has got to. Returns how many - which may be fewer than
/// asked for, and is 0 only at the end - or -1.
///
/// # Safety
/// `buffer` must point to `count` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn read(fd: c_int, buffer: *mut c_void, count: usize) -> isize {
    if buffer.is_null() && count != 0 {
        return fail(EFAULT);
    }
    let Some(open) = with(|state| state.entry(fd)) else { return fail(EBADF) };
    if count == 0 {
        return 0;
    }
    // SAFETY: the caller's promise, and `buffer` is not null.
    let out = unsafe { core::slice::from_raw_parts_mut(buffer.cast::<u8>(), count) };
    // The table is let go: what is read now may wait (see STATE).
    match open {
        Open::Input | Open::Terminal => read_input(out),
        Open::Socket(socket) => crate::sockets::read(&socket, out),
        Open::PipeRead(end) => end.read_as_asked(out),
        Open::File(file) => {
            let mut file = file.lock();
            // A directory reads nothing: EISDIR, as on Linux, said here
            // without asking - what the service says differs by where
            // the directory is (a read of "/" opened to read came back
            // EINVAL, cfile and cstdio in boot64-test: open-dir-1).
            if file.file.kind() == Kind::Directory {
                return fail(EISDIR);
            }
            if !file.reads() {
                return fail(EBADF);
            }
            // (`file` is a guard: its fields borrowed apart through one
            // &mut.)
            let file = &mut *file;
            // The file as it was opened: no message (fs-pages-2).
            if let Some(taken) = file.file.read_shared(file.offset, out, &mut file.share) {
                file.offset += taken as u64;
                return taken as isize;
            }
            // More than a message: through the file's window, one
            // request (fread-big-1).
            match file.file.read_at_with(file.offset, out, &mut file.window) {
                Ok(taken) => {
                    file.offset += taken as u64;
                    taken as isize
                }
                Err(error) => fail(reason(error)),
            }
        }
        _ => fail(EBADF),
    }
}

/// `write(fd, buffer, count)`: writes `count` bytes where the
/// descriptor has got to - or at the end, if it was opened with
/// O_APPEND. Returns how many were written, or -1.
///
/// # Safety
/// `buffer` must point to `count` readable bytes, as C's `write` asks.
#[no_mangle]
pub unsafe extern "C" fn write(fd: c_int, buffer: *const c_void, count: usize) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { write_part(fd, buffer, count, false) }
}

/// write, or one buffer of a writev after others went (`after_some`):
/// then a reader gone is only EPIPE - no SIGPIPE, no end - so writev
/// says how many bytes went, as Linux's does; the next write meets the
/// closed reader whole (k264-1's review).
///
/// # Safety
/// As write.
unsafe fn write_part(fd: c_int, buffer: *const c_void, count: usize, after_some: bool) -> isize {
    if buffer.is_null() && count != 0 {
        return fail(EFAULT);
    }
    let Some(open) = with(|state| state.entry(fd)) else { return fail(EBADF) };
    if count == 0 {
        return 0;
    }
    // SAFETY: the caller's promise: `count` readable bytes at `buffer`,
    // which is not null.
    let bytes = unsafe { core::slice::from_raw_parts(buffer.cast::<u8>(), count) };
    // The table is let go: a write may wait for room (see STATE).
    match open {
        Open::Output => output(bytes, after_some),
        // The terminal asked first where it is the screen (K45's SIGTTOU),
        // its answer judged by libc (`terminal::goes_on`, k45-2).
        Open::Error | Open::Terminal => written(taaj::write_error_judged(bytes, crate::terminal::goes_on), count),
        // The socket's lock let go before a broken pipe is said: a
        // SIGPIPE handler may use the socket (k264-2).
        Open::Socket(socket) => {
            let sent = crate::sockets::write(&socket, bytes);
            match sent {
                Ok(count) => count as isize,
                Err(EPIPE) => broken_pipe(!after_some),
                Err(code) => fail(code),
            }
        }
        Open::PipeWrite(end) => crate::pipes::write(&end, bytes, after_some),
        Open::File(file) => {
            let mut file = file.lock();
            if !file.writes() {
                return fail(EBADF);
            }
            let written = if file.flags & O_APPEND != 0 {
                // The service finds the end itself, at the moment it
                // writes: two programs appending to one file cannot
                // write over each other.
                file.file.append(bytes).map(|size| file.offset = size)
            } else {
                let at = file.offset;
                file.file.write_at(at, bytes).map(|_| file.offset += count as u64)
            };
            match written {
                Ok(()) => synced_write(&file, count),
                Err(error) => fail(reason(error)),
            }
        }
        _ => fail(EBADF),
    }
}

/// sys/uio.h's `struct iovec`: one buffer of several.
#[repr(C)]
pub struct Iovec {
    base: *mut c_void,
    length: usize,
}

/// readv's and writev's most buffers (sys/uio.h's IOV_MAX).
pub(crate) const IOV_MAX: c_int = 1024;

/// The buffers of a readv or writev, checked as POSIX says: 1 to IOV_MAX
/// of them, their lengths' sum fitting the result (EINVAL otherwise).
///
/// # Safety
/// `buffers` must be valid for `count` entries.
unsafe fn buffers<'a>(buffers: *const Iovec, count: c_int) -> Result<&'a [Iovec], c_int> {
    if !(1..=IOV_MAX).contains(&count) || buffers.is_null() {
        return Err(EINVAL);
    }
    // SAFETY: the caller's promise.
    let list = unsafe { core::slice::from_raw_parts(buffers, count as usize) };
    let mut total: usize = 0;
    for buffer in list {
        total = total.checked_add(buffer.length).filter(|&t| t <= isize::MAX as usize).ok_or(EINVAL)?;
    }
    Ok(list)
}

/// `readv(fd, buffers, count)`: as one read as long as all the buffers,
/// filling each in turn: a read that comes back short - the end, or
/// what there was - ends it. The bytes read; -1 and errno if the first
/// read failed (a later failure is a short count, as a read's is).
///
/// # Safety
/// `buffers` must be valid for `count` entries, each for its length.
#[no_mangle]
pub unsafe extern "C" fn readv(fd: c_int, buffers: *const Iovec, count: c_int) -> isize {
    // SAFETY: the caller's promise.
    let list = match unsafe { self::buffers(buffers, count) } {
        Ok(list) => list,
        Err(code) => return fail(code),
    };
    let mut total: isize = 0;
    for buffer in list.iter().filter(|b| b.length > 0) {
        // SAFETY: the caller's promise for this buffer.
        let got = unsafe { read(fd, buffer.base, buffer.length) };
        if got < 0 {
            return if total == 0 { got } else { total };
        }
        total += got;
        if (got as usize) < buffer.length {
            break;
        }
    }
    total
}

/// `writev(fd, buffers, count)`: as one write of all the buffers, each
/// in turn; a short write ends it. The bytes written; -1 and errno if
/// the first write failed.
///
/// # Safety
/// `buffers` must be valid for `count` entries, each for its length.
#[no_mangle]
pub unsafe extern "C" fn writev(fd: c_int, buffers: *const Iovec, count: c_int) -> isize {
    // SAFETY: the caller's promise.
    let list = match unsafe { self::buffers(buffers, count) } {
        Ok(list) => list,
        Err(code) => return fail(code),
    };
    let mut total: isize = 0;
    for buffer in list.iter().filter(|b| b.length > 0) {
        // SAFETY: the caller's promise for this buffer.
        let put = unsafe { write_part(fd, buffer.base, buffer.length, total > 0) };
        if put < 0 {
            return if total == 0 { put } else { total };
        }
        total += put;
        if (put as usize) < buffer.length {
            break;
        }
    }
    total
}

/// `pread(fd, buffer, count, offset)`: as read, from `offset` in the
/// file, without moving where the next read or write starts. ESPIPE
/// for a descriptor that is not a file, EINVAL for a negative offset.
///
/// # Safety
/// `buffer` must be null with `count` 0, or valid for `count` bytes.
#[no_mangle]
pub unsafe extern "C" fn pread(fd: c_int, buffer: *mut c_void, count: usize, offset: i64) -> isize {
    if buffer.is_null() && count != 0 {
        return fail(EFAULT);
    }
    let Some(open) = with(|state| state.entry(fd)) else { return fail(EBADF) };
    let Open::File(file) = open else { return fail(ESPIPE) };
    let Ok(offset) = u64::try_from(offset) else { return fail(EINVAL) };
    if count == 0 {
        return 0;
    }
    // SAFETY: the caller's promise, and `buffer` is not null.
    let out = unsafe { core::slice::from_raw_parts_mut(buffer.cast::<u8>(), count) };
    let mut file = file.lock();
    if file.file.kind() == Kind::Directory {
        return fail(EISDIR); // as read's
    }
    if !file.reads() {
        return fail(EBADF);
    }
    let file = &mut *file;
    // The file as it was opened: no message (fs-pages-2).
    if let Some(taken) = file.file.read_shared(offset, out, &mut file.share) {
        return taken as isize;
    }
    match file.file.read_at_with(offset, out, &mut file.window) {
        Ok(taken) => taken as isize,
        Err(error) => fail(reason(error)),
    }
}

/// `__taaj_file_map(fd, offset, length, object, file_bytes)` (for
/// mmap.c, J79): `length` bytes of the file `fd` reads, from `offset`,
/// as the file service's sealed copy (`taaj::files::File::map`) - the
/// one everyone mapping the same bytes of the same, unchanged file is
/// given. 0 with the object's handle in `*object` and how many of its
/// bytes are the file's in `*file_bytes`; -1 if there is none to have
/// - not a file read through this descriptor, not where the service
/// keeps copies, more than it gives at once, the service holding all it
/// may - and errno untouched: the caller reads the file itself.
///
/// # Safety
/// `object` and `file_bytes` must be valid for a write each.
#[no_mangle]
pub unsafe extern "C" fn __taaj_file_map(fd: c_int, offset: i64, length: u64, object: *mut u64, file_bytes: *mut u64) -> c_int {
    if object.is_null() || file_bytes.is_null() {
        return -1;
    }
    let Some(Open::File(file)) = with(|state| state.entry(fd)) else { return -1 };
    let Ok(offset) = u64::try_from(offset) else { return -1 };
    // Past one MAP: a paged object (J29 part 2, MAP_PAGED) - its pages
    // read by the service as they are touched, the file's bytes as they
    // were when it was made.
    let paged = length > taaj::files::MAP_MAX;
    if offset % taaj::files::MAP_ALIGN != 0 || length == 0 || length > taaj::files::PAGED_MAX {
        return -1;
    }
    let file = file.lock();
    if !file.reads() {
        return -1;
    }
    let flags = if paged { taaj::files::MAP_PAGED } else { 0 };
    match file.file.map_flags(offset, length, flags) {
        Ok((handle, bytes)) => {
            // SAFETY: the caller's promise; neither is null.
            unsafe {
                object.write(handle);
                file_bytes.write(bytes);
            }
            0
        }
        Err(_) => -1,
    }
}

/// `__taaj_file_share(fd, offset, length, writable, object, file_bytes,
/// hold)` (for mmap.c, j79-shared-1): the file `fd` names mapped shared -
/// the file service's one object of the file for every program mapping
/// it so (protocol::MAP_SHARE), from the file's start: the mapping is at
/// `offset` inside it, `length` bytes. Writable if `writable`, which `fd`
/// must be open for. The service holds the object while the open file is
/// open: `*hold` is a handle of its channel, no descriptor - not in the
/// table, so never given to a child, nor closed by close, dup2 or
/// closefrom; the caller keeps it for as long as the mapping lives, syncs
/// through it (`__taaj_hold_sync`), and closes it after unmapping. 0 with
/// the handle in `*object` and how many of the mapping's bytes are the
/// file's in `*file_bytes`; -1 if there is none to have (not a file, a
/// store that keeps no such objects, the room full, no handle left for
/// the hold): the caller copies, as before; or an errno, more than 0:
/// EACCES for a descriptor not open for reading, or for writing when
/// `writable`.
///
/// # Safety
/// `object`, `file_bytes` and `hold` must be valid for a write each.
#[no_mangle]
pub unsafe extern "C" fn __taaj_file_share(fd: c_int, offset: i64, length: u64, writable: c_int, object: *mut u64, file_bytes: *mut u64, hold: *mut u64) -> c_int {
    if object.is_null() || file_bytes.is_null() || hold.is_null() {
        return -1;
    }
    let Some(Open::File(file)) = with(|state| state.entry(fd)) else { return -1 };
    let Ok(offset) = u64::try_from(offset) else { return -1 };
    if offset % taaj::files::MAP_ALIGN != 0 || length == 0 || length > taaj::files::PAGED_MAX {
        return -1;
    }
    let file = file.lock();
    if !file.reads() || (writable != 0 && !file.writes()) {
        return EACCES;
    }
    let flags = taaj::files::MAP_SHARE | if writable != 0 { taaj::files::MAP_SHARE_WRITE } else { 0 };
    // The hold first: without it the service would let go of the object
    // when the program closes `fd`, and later writes through the mapping
    // would reach no file.
    let Ok(kept) = file.file.share() else { return -1 };
    match file.file.map_flags(offset, length, flags) {
        Ok((handle, bytes)) => {
            // SAFETY: the caller's promise; none is null.
            unsafe {
                object.write(handle);
                file_bytes.write(bytes);
                hold.write(kept);
            }
            0
        }
        Err(error) => {
            let _ = taaj::close(kept);
            match error {
                FileError::Refused(taaj::files::Status::ReadOnly) => EACCES,
                _ => -1,
            }
        }
    }
}

/// `__taaj_hold_sync(hold)` (for mmap.c's msync, j79-shared-1): the file
/// a shared mapping's hold (`__taaj_file_share`) is of, synced - its
/// dirty pages written to it, and committed. 0, or an errno: EIO if some
/// of its pages could not be written since the last sync asked (told
/// once), or the service could not be reached.
#[no_mangle]
pub extern "C" fn __taaj_hold_sync(hold: u64) -> c_int {
    match taaj::files::File::sync_channel(hold) {
        Ok(()) => 0,
        Err(_) => EIO,
    }
}

/// `__taaj_file_read_into(fd, object, got)` (for mmap.c,
/// rustc-startup-1): the file `fd` reads, from its start, into the
/// memory object `object` at the same offsets - in pieces of
/// protocol::READ_INTO_MAX, where pread takes one exchange per message.
/// 0 with how many bytes are the file's in `*got`; -1 if it cannot -
/// not a file read through this descriptor, or the service refused -
/// and errno untouched: the caller reads the file itself.
///
/// # Safety
/// `got` must be valid for a write.
#[no_mangle]
pub unsafe extern "C" fn __taaj_file_read_into(fd: c_int, object: u64, got: *mut u64) -> c_int {
    if got.is_null() {
        return -1;
    }
    let Some(Open::File(file)) = with(|state| state.entry(fd)) else { return -1 };
    let file = file.lock();
    if !file.reads() {
        return -1;
    }
    match file.file.read_into(object) {
        Ok(bytes) => {
            // SAFETY: the caller's promise; not null.
            unsafe { got.write(bytes) };
            0
        }
        Err(_) => -1,
    }
}

/// `pwrite(fd, buffer, count, offset)`: as write, at `offset` in the
/// file, without moving where the next read or write starts - even
/// with O_APPEND, as POSIX says (Linux appends there instead). ESPIPE
/// for a descriptor that is not a file, EINVAL for a negative offset.
///
/// # Safety
/// `buffer` must be null with `count` 0, or valid for `count` bytes.
#[no_mangle]
pub unsafe extern "C" fn pwrite(fd: c_int, buffer: *const c_void, count: usize, offset: i64) -> isize {
    if buffer.is_null() && count != 0 {
        return fail(EFAULT);
    }
    let Some(open) = with(|state| state.entry(fd)) else { return fail(EBADF) };
    let Open::File(file) = open else { return fail(ESPIPE) };
    let Ok(offset) = u64::try_from(offset) else { return fail(EINVAL) };
    if count == 0 {
        return 0;
    }
    // SAFETY: the caller's promise: `count` readable bytes at `buffer`.
    let bytes = unsafe { core::slice::from_raw_parts(buffer.cast::<u8>(), count) };
    let file = file.lock();
    if !file.writes() {
        return fail(EBADF);
    }
    match file.file.write_at(offset, bytes) {
        Ok(_) => synced_write(&file, count),
        Err(error) => fail(reason(error)),
    }
}

/// A write of `count` bytes to `file` done: with O_SYNC or O_DSYNC, it
/// returns only once the bytes are on the disk (write-batch-1: the file
/// service answers a plain write before its commit) - the file's fsync
/// asked, and EIO if it fails, as Linux says of a synchronous write the
/// disk did not take. The count otherwise.
fn synced_write(file: &File, count: usize) -> isize {
    if file.flags & (O_SYNC | O_DSYNC) != 0 && file.file.sync().is_err() {
        return fail(EIO);
    }
    count as isize
}

/// `lseek(fd, offset, whence)`: moves where the next read or write
/// starts - to `offset` from the start (SEEK_SET), from where it is
/// (SEEK_CUR) or from the end (SEEK_END). Returns the new place, from
/// the start, or -1. Past the end is allowed: a write there leaves
/// zeros in between.
#[no_mangle]
pub extern "C" fn lseek(fd: c_int, offset: i64, whence: c_int) -> i64 {
    let file = match with(|state| state.entry(fd)) {
        Some(Open::File(file)) => file,
        Some(_) => return fail(ESPIPE),
        None => return fail(EBADF),
    };
    {
        let mut file = file.lock();
        let from = match whence {
            SEEK_SET => 0,
            SEEK_CUR => file.offset,
            SEEK_END => {
                match file.file.size() {
                    Ok(size) => size,
                    Err(error) => return fail(reason(error)),
                }
            }
            _ => return fail(EINVAL),
        };
        // Before the start is nowhere; and the place must fit the
        // signed number it is returned as.
        match from.checked_add_signed(offset).filter(|&place| i64::try_from(place).is_ok()) {
            Some(place) => {
                file.offset = place;
                place as i64
            }
            None => fail(EINVAL),
        }
    }
}

/// Copies `text` and a zero byte into `buffer` (`size` bytes), or - if
/// `buffer` is null - into memory from malloc, which the caller frees.
/// Null, with errno ERANGE, if it does not fit.
///
/// # Safety
/// `buffer` must be null or valid for writing `size` bytes.
unsafe fn give(text: &str, buffer: *mut c_char, size: usize) -> *mut c_char {
    let (buffer, size) = if buffer.is_null() {
        let memory = crate::memory::malloc(text.len() + 1).cast::<c_char>();
        if memory.is_null() {
            return ptr::null_mut(); // malloc said why
        }
        (memory, text.len() + 1)
    } else {
        (buffer, size)
    };
    if text.len() + 1 > size {
        errno.store(ERANGE, Ordering::Relaxed);
        return ptr::null_mut();
    }
    // SAFETY: `size` bytes are writable, and text and its zero fit.
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr().cast::<c_char>(), buffer, text.len());
        buffer.add(text.len()).write(0);
    }
    buffer
}

/// `getcwd(buffer, size)`: the directory this program was started in,
/// as a path from the root ("/", "/docs") - names that do not start
/// with '/' are taken from there. TheTaaJ has no `chdir` for a program
/// yet, so it never changes. With a null `buffer`, the memory comes
/// from malloc (as glibc does it).
///
/// # Safety
/// `buffer` must be null or valid for writing `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn getcwd(buffer: *mut c_char, size: usize) -> *mut c_char {
    let directory = with(|state| match state.files() {
        Some(files) => format!("/{}", files.directory()),
        // Not given the files: names mean nothing, and "/" is as true
        // as anything.
        None => String::from("/"),
    });
    // SAFETY: the caller's promise.
    unsafe { give(&directory, buffer, size) }
}

/// `realpath(path, resolved)`: the whole path from the root that `path`
/// names - ".", ".." and the starting directory worked out - if
/// something is there. TheTaaJ's files have no symbolic links, so that
/// is all there is to it. With a null `resolved`, the memory comes from
/// malloc; otherwise `resolved` must have room for PATH_MAX bytes.
///
/// # Safety
/// `path` must be null or point to a string that ends in a zero byte;
/// `resolved` null or valid for writing PATH_MAX bytes.
#[no_mangle]
pub unsafe extern "C" fn realpath(path: *const c_char, resolved: *mut c_char) -> *mut c_char {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail_null(code),
    };
    let whole = with(|state| {
        let files = state.files().ok_or(EACCES)?;
        files.stat(name).map_err(reason)?;
        Ok(format!("/{}", files.resolve(name)))
    });
    match whole {
        // SAFETY: the caller's promise.
        Ok(whole) => unsafe { give(&whole, resolved, PATH_MAX) },
        Err(code) => fail_null(code),
    }
}

/// Sets errno and returns null: failing, for functions that return a
/// pointer.
fn fail_null(code: c_int) -> *mut c_char {
    errno.store(code, Ordering::Relaxed);
    ptr::null_mut()
}

/// The room a path needs, its zero byte included: limits.h's PATH_MAX
/// (libc/include/limits.h), which must say the same - the file
/// protocol's room for a path (J118).
pub const PATH_MAX: usize = taaj::files::PATH_ROOM;

/// `unlink(path)`: removes a file. (A directory is `rmdir`'s to remove.)
///
/// # Safety
/// `path` must be null or point to a string that ends in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn unlink(path: *const c_char) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { unlinkat(crate::at::AT_FDCWD, path, 0) }
}

/// `unlinkat(dirfd, path, flags)`: unlink, or with AT_REMOVEDIR rmdir,
/// with `path` taken from the directory `dirfd` is open on (at.rs).
///
/// # Safety
/// `path` must be null or point to a string that ends in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn unlinkat(dirfd: c_int, path: *const c_char, flags: c_int) -> c_int {
    use crate::at::AT_REMOVEDIR;
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    if flags & !AT_REMOVEDIR != 0 {
        return fail(EINVAL);
    }
    let place = match with(|state| crate::at::place(state, dirfd, name)) {
        Ok(place) => place,
        Err(code) => return fail(code),
    };
    // Asked with the table let go: the service may take its time.
    let directory = flags & AT_REMOVEDIR != 0;
    // The name itself, not where it leads: a symbolic link is removed,
    // as POSIX says, even one to nothing (git's probe at `git init`
    // was left behind when this followed it: ENOENT). What it is is
    // checked by the service in the removal's own request (fs-small-1):
    // one round trip, not a look and then the removal - and a directory
    // put there in between is never taken by unlink (EISDIR), nor a file
    // by rmdir (ENOTDIR). POSIX's unlink: on the disk at the next commit,
    // or the directory's fsync (fs-meta-1) - not before its answer.
    let removed = if directory { place.files.remove_directory_held(&place.name) } else { place.files.remove_file_held(&place.name) };
    match removed {
        Ok(()) => 0,
        // A mount (EBUSY for rmdir) is a directory: unlink says EISDIR,
        // as it did when it looked first.
        Err(FileError::Refused(taaj::files::Status::MountPoint)) if !directory => fail(EISDIR),
        Err(error) => fail(reason(error)),
    }
}

/// `rename(from, to)`: gives a file or a directory a new name, a new
/// directory, or both. As on Unix, what is already called `to` is
/// replaced, in the same step (TaajFS version 6): a file by a file, an
/// empty directory by a directory. A directory with things in it is
/// ENOTEMPTY; a directory onto a file ENOTDIR, a file onto a directory
/// EISDIR.
///
/// # Safety
/// Both must be null or point to strings that end in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn rename(from: *const c_char, to: *const c_char) -> c_int {
    // SAFETY: the caller's promise, for each.
    let (from, to) = match unsafe { (text(from), text(to)) } {
        (Ok(from), Ok(to)) => (from, to),
        (Err(code), _) | (_, Err(code)) => return fail(code),
    };
    // SAFETY: the strings are ones; passed on as they came.
    unsafe { rename_places(crate::at::AT_FDCWD, from, crate::at::AT_FDCWD, to) }
}

/// `renameat(fromfd, from, tofd, to)`: rename, each name taken from its
/// own directory descriptor (at.rs). Both on one directory's channel -
/// the same descriptor, or AT_FDCWD for both - is one request there;
/// anything else goes by name, in the namespace, where `Files::rename`
/// says EXDEV for two mounts.
///
/// # Safety
/// Both names must be null or point to strings that end in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn renameat(fromfd: c_int, from: *const c_char, tofd: c_int, to: *const c_char) -> c_int {
    // SAFETY: the caller's promise, for each.
    let (from, to) = match unsafe { (text(from), text(to)) } {
        (Ok(from), Ok(to)) => (from, to),
        (Err(code), _) | (_, Err(code)) => return fail(code),
    };
    // SAFETY: as above.
    unsafe { rename_places(fromfd, from, tofd, to) }
}

/// The two names placed, and the rename asked where both are.
///
/// # Safety
/// Nothing but the names, which are Rust's.
unsafe fn rename_places(fromfd: c_int, from: &str, tofd: c_int, to: &str) -> c_int {
    let places = with(|state| Ok((crate::at::place(state, fromfd, from)?, crate::at::place(state, tofd, to)?)));
    let (from, to) = match places {
        Ok(places) => places,
        Err(code) => return fail(code),
    };
    // One place - the namespace for both, or one directory's channel
    // for both: one request there.
    let done = if from.on == to.on {
        from.files.rename(&from.name, &to.name)
    } else {
        // Two places: by their names, in the namespace.
        match with(|state| state.files().cloned()) {
            Some(files) => files.rename(&from.shown, &to.shown),
            None => return fail(EACCES),
        }
    };
    match done {
        Ok(()) => 0,
        Err(error) => fail(reason(error)),
    }
}

/// The two names placed, and a second name given where both are
/// (J109): one request on one place; else by their names in the
/// namespace, where `Files::link` says EXDEV for two mounts.
/// 0, or -1 and errno: EPERM for a directory, as Linux says of a hard
/// link to one.
pub(crate) fn link_places(fromfd: c_int, from: &str, tofd: c_int, to: &str) -> c_int {
    let places = with(|state| Ok((crate::at::place(state, fromfd, from)?, crate::at::place(state, tofd, to)?)));
    let (from, to) = match places {
        Ok(places) => places,
        Err(code) => return fail(code),
    };
    let done = if from.on == to.on {
        from.files.link(&from.name, &to.name)
    } else {
        match with(|state| state.files().cloned()) {
            Some(files) => files.link(&from.shown, &to.shown),
            None => return fail(EACCES),
        }
    };
    match done {
        Ok(()) => 0,
        Err(FileError::Refused(taaj::files::Status::IsDirectory)) => fail(crate::errno::EPERM),
        Err(error) => fail(reason(error)),
    }
}

/// `isatty(fd)`: 1 if the descriptor is the screen - somebody is
/// reading it as it comes - and 0, with ENOTTY, if it is a file or
/// another program. (The name is Unix's: a "tty" was a teletype.)
///
/// The library asks this once, about standard output, to decide how
/// long text may wait in a buffer (libc/c/stdio.c). Standard error is
/// always the screen here. Standard input is the keyboard when the
/// program was started with neither a file nor another program to
/// read from.
#[no_mangle]
pub extern "C" fn isatty(fd: c_int) -> c_int {
    // 0 for "it is", or why it is not.
    let no = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::Output) if taaj::output_is_screen() => 0,
        Some(Open::Input) if taaj::input_is_keyboard() => 0,
        // Standard error sent to a file at the keyboard (`2> FILE`,
        // j82-shell-1) is not a terminal.
        Some(Open::Error) if taaj::error_is_screen() => 0,
        Some(Open::Terminal) => 0,
        Some(_) => ENOTTY,
        None => EBADF,
    });
    if no == 0 {
        return 1;
    }
    // "No" is 0 here, not -1: the question has an answer either way,
    // and errno says which kind of no it was.
    errno.store(no, Ordering::Relaxed);
    0
}

/// A second entry for what `fd` is open on, sharing it: a file's place
/// in it, a socket's unread bytes, a pipe's end.
fn copy_of(state: &State, fd: c_int) -> Result<Open, c_int> {
    usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref).cloned().ok_or(EBADF)
}

/// `dup(fd)`: a second descriptor for the same thing, the lowest number
/// free.
#[no_mangle]
pub extern "C" fn dup(fd: c_int) -> c_int {
    with(|state| {
        let copy = match copy_of(state, fd) {
            Ok(copy) => copy,
            Err(code) => return fail(code),
        };
        let Some(slot) = state.free_slot() else { return fail(EMFILE) };
        state.table[slot] = Some(copy);
        slot as c_int
    })
}

/// `dup2(fd, to)`: makes `to` a second descriptor for what `fd` is open
/// on, closing whatever `to` was first. dup2(fd, fd) changes nothing.
#[no_mangle]
pub extern "C" fn dup2(fd: c_int, to: c_int) -> c_int {
    with(|state| {
        let copy = match copy_of(state, fd) {
            Ok(copy) => copy,
            Err(code) => return fail(code),
        };
        let Some(slot) = usize::try_from(to).ok().filter(|&slot| slot < OPEN_MAX) else { return fail(EBADF) };
        if fd == to {
            return to;
        }
        while state.table.len() <= slot {
            state.table.push(None);
        }
        state.table[slot] = Some(copy);
        // A copy made by dup2 is handed on, whatever the first is.
        state.set_cloexec(slot, false);
        to
    })
}

/// `fsync(fd)`: the file service answers a plain write - and an open
/// that makes or empties a file - before its commit, and holds it for up
/// to 50 ms (write-batch-1, `fileserver::writeback`); fsync is what
/// puts it on the disk. Its request (a STAT with STAT_SYNC, on the
/// file's own channel) is answered only once everything the service
/// holds is committed - and a commit flushes the disk's cache (TaajFS's
/// Volume::commit) - so when it returns the file's bytes, its size and
/// the directory entry that names it are on the medium. 0 then; EIO if
/// the commit failed, or a commit of this file's writes failed since it
/// was last asked (the service tells that once, as Linux's errseq);
/// EBADF for no such descriptor. A pipe, a socket or the console has
/// nothing to put on a disk: 0.
#[no_mangle]
pub extern "C" fn fsync(fd: c_int) -> c_int {
    let found = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::File(file)) => Ok(Some(file.clone())),
        Some(_) => Ok(None),
        None => Err(EBADF),
    });
    match found {
        // A sync (j79-shared-1): a shared mapping's pages written first,
        // and a write-back error since the last told.
        Ok(Some(file)) => match file.lock().file.sync() {
            Ok(()) => 0,
            Err(_) => fail(EIO),
        },
        Ok(None) => 0,
        Err(code) => fail(code),
    }
}

/// `sync()`: what was written put on the disk (mesa-1: Mesa's ddebug
/// driver calls it after writing a dump). The file services hold plain
/// writes - anyone's - for their commit (write-batch-1, fsync above):
/// the root's service is asked to commit everything it holds
/// (`Files::sync`), and every file open here is asked its status, as
/// before - not fsync's question: that would take the one error a later
/// fsync of the file is owed (a lost write, a shared mapping's), which
/// Linux's sync leaves to it. (The services that hold no writes - FAT,
/// /tmp - have nothing to commit.) Linux's sync, too, writes out every
/// program's. POSIX gives it no failure to report: a service that
/// cannot say is passed over.
#[no_mangle]
pub extern "C" fn sync() {
    let files: Vec<_> = with(|state| {
        state.table.iter().filter_map(|open| if let Some(Open::File(file)) = open { Some(file.clone()) } else { None }).collect()
    });
    for file in files {
        let _ = file.lock().file.stat();
    }
    if let Some(root) = taaj::file_service() {
        // The first epoch seen, for syncfs's report (swap-restart-2) -
        // only the first: a change is syncfs's to tell, as Linux's sync
        // leaves a file system's error to it.
        if let Ok(Some(epoch)) = root.sync_epoch("") {
            let _ = SEEN_EPOCH.compare_exchange(0, epoch, core::sync::atomic::Ordering::Relaxed, core::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// The root file service's lost-writes epoch this program last saw in a
/// sync's answer (swap-restart-2; 0: none yet, or a service that says
/// none).
static SEEN_EPOCH: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Whether the epoch a sync said differs from the one this program saw
/// last - a file service between lost writes it had answered, anyone's -
/// and it noted as seen. The first one seen is no change: there is
/// nothing before it to compare (Linux samples at open; here, at the
/// first sync or syncfs).
fn epoch_changed(epoch: Option<u64>) -> bool {
    let Some(epoch) = epoch else { return false };
    let before = SEEN_EPOCH.swap(epoch, core::sync::atomic::Ordering::Relaxed);
    before != 0 && before != epoch
}

/// `fdatasync(fd)`: as fsync - a commit puts the file's bytes and what
/// it says of them on the disk together (write-batch-1).
#[no_mangle]
pub extern "C" fn fdatasync(fd: c_int) -> c_int {
    fsync(fd)
}

/// `syncfs(fd)`: everything the file service holds for its commit put
/// on the disk (write-batch-1): the root's service asked, as `sync`
/// asks it - not fsync of `fd`, which would take the error owed to the
/// file's own next fsync (Linux's syncfs leaves it too). The only file
/// service that holds writes is the root's (TaajFS); the others commit
/// each change as they answer it. EBADF for a descriptor not open; EIO
/// if the commit failed - or, as Linux's syncfs reports a file system's
/// write-back error, if a file service started since this program's last
/// sync or syncfs lost writes it had answered (swap-restart-2: its
/// lost-writes epoch moved): told once, at the next syncfs.
#[no_mangle]
pub extern "C" fn syncfs(fd: c_int) -> c_int {
    let open = with(|state| usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).is_some_and(Option::is_some));
    if !open {
        return fail(EBADF);
    }
    match taaj::file_service().map(|root| root.sync_epoch("")) {
        Some(Err(_)) => fail(EIO),
        Some(Ok(epoch)) if epoch_changed(epoch) => fail(EIO),
        _ => 0,
    }
}

// fcntl's commands and flags (fcntl.h).
const F_DUPFD: c_int = 0;
const F_GETFD: c_int = 1;
const F_SETFD: c_int = 2;
const F_GETFL: c_int = 3;
const F_SETFL: c_int = 4;
const F_GETLK: c_int = 5;
const F_SETLK: c_int = 6;
const F_SETLKW: c_int = 7;
const F_DUPFD_CLOEXEC: c_int = 1030;
const FD_CLOEXEC: c_long = 1;
const O_NONBLOCK: c_int = 0o4000;
const O_CLOEXEC: c_int = 0o2000000;

/// fcntl.h's struct flock.
#[repr(C)]
pub struct Flock {
    l_type: core::ffi::c_short,
    l_whence: core::ffi::c_short,
    l_start: c_long,
    l_len: c_long,
    l_pid: c_int,
}

/// A lock's request on descriptor `fd`'s file (locks-1): `ask` is given a
/// copy of the file's channel - the table is not held while it waits,
/// and a close meanwhile cannot take the channel from under it - and the
/// file's offset and size (the size only if `size` is wanted: SEEK_END).
/// EBADF for no descriptor, EINVAL for one that is not a file.
fn lock_request<T>(fd: c_int, size: bool, ask: impl FnOnce(taaj::Handle, u64, u64) -> Result<T, FileError>) -> Result<T, c_int> {
    let (channel, offset, length) = with(|state| match state.entry(fd) {
        Some(Open::File(shared)) => {
            let file = shared.lock();
            let length = if size { file.file.stat().map_err(reason)?.1 } else { 0 };
            let channel = taaj::duplicate(file.file.channel(), taaj::rights::SEND).map_err(|_| crate::errno::EMFILE)?;
            Ok((channel, file.offset, length))
        }
        Some(_) => Err(EINVAL),
        None => Err(EBADF),
    })?;
    let result = ask(channel, offset, length);
    let _ = taaj::close(channel);
    result.map_err(|error| match error {
        // The descriptor closed while it waited.
        FileError::Unreachable(Error::PeerClosed) => EBADF,
        // A signal's handler ran while it waited (locks-2): the wait was
        // given up, and the service dropped it.
        FileError::Unreachable(Error::Interrupted) => crate::errno::EINTR,
        FileError::Refused(taaj::files::Status::BadRequest) => EINVAL,
        // A write lock on a file open only to read (POSIX's EBADF).
        FileError::Refused(taaj::files::Status::ReadOnly) => EBADF,
        error => reason(error),
    })
}

/// What the C function `flock` (libc/c/fcntl.c) calls: sys/file.h's
/// LOCK_SH, LOCK_EX (with LOCK_NB) or LOCK_UN - the protocol's own
/// numbers (protocol::flock) - on the whole file, held by the open file
/// (every descriptor sharing it) until let go, or its last descriptor
/// closed. 0, or -1 with EWOULDBLOCK, EDEADLK, EINVAL, EBADF.
#[no_mangle]
pub extern "C" fn __taaj_flock(fd: c_int, operation: c_int) -> c_int {
    match lock_request(fd, false, |channel, _, _| taaj::files::flock_on(channel, operation as u64, &mut handler_ran())) {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

extern "C" {
    /// signal.c: 0 a signal's default, 1 ignored, 2 caught or blocked.
    fn __taaj_signal_disposition(signal: c_int) -> c_int;
    fn raise(signal: c_int) -> c_int;
}

/// SIGPIPE's number (Linux's, signal.h).
const SIGPIPE: c_int = 13;

/// A write whose reader is gone - on standard output, a pipe's write
/// end (any descriptor dup'ed from it), or a socket whose connection is
/// ended - as POSIX's write and Linux's send: with `signal`, what SIGPIPE
/// does decides. At its default the program ends there, with NO_READER
/// (which waitpid says as SIGPIPE), as taaj::write ends it; ignored,
/// the call fails with EPIPE; caught (or blocked, to wait), SIGPIPE is
/// raised and the call fails with EPIPE. Without `signal` - a later
/// buffer of a writev after bytes went (write_part), a send with
/// MSG_NOSIGNAL, a non-blocking write that wrote some - EPIPE alone.
/// So Python - which ignores SIGPIPE - says BrokenPipeError, as on
/// Linux (CPython's test_json, k264-1, for standard output; k264-2
/// for the rest, which said EPIPE and never raised SIGPIPE: `yes` into a
/// pipe() whose reader ended went on). What SIGPIPE does is read only
/// here, once the reader is found gone: a write may wait long for room,
/// and a sigaction on another thread meanwhile counts (k264-1's review).
/// The caller holds no lock: a handler may write again.
pub(crate) fn broken_pipe(signal: bool) -> isize {
    if signal {
        // SAFETY: signal.c's; reads its table.
        match unsafe { __taaj_signal_disposition(SIGPIPE) } {
            0 => taaj::exit(abi::NO_READER),
            1 => {}
            // SAFETY: signal.c's raise: runs the handler, or keeps the
            // signal pending while it is blocked.
            _ => unsafe {
                raise(SIGPIPE);
            },
        }
    }
    fail(EPIPE)
}

/// A write to standard output: when it is a stream whose reader has
/// gone, `broken_pipe`. `after_some`: a later buffer of a writev, after
/// bytes went - EPIPE alone (write_part).
fn output(bytes: &[u8], after_some: bool) -> isize {
    let count = bytes.len() as isize;
    match taaj::stdout() {
        // The reader gone part way through: the count (k264-3).
        // A handler without SA_RESTART ends a wait for room (eintr-1).
        Some(stream) if !taaj::output_is_screen() => match crate::interrupt::write_stream(stream, bytes, &crate::interrupt::Unless::restartable()) {
            Ok(()) => count,
            Err((went, error)) => crate::pipes::went_or(went, error, after_some),
        },
        _ => written(taaj::write_judged(bytes, crate::terminal::goes_on), count as usize),
    }
}

/// What a write to the screen (or the log) returns: `count`, or -1 and
/// errno - the terminal's refusal as libc says it (`terminal::refused`:
/// EIO for an orphaned job, k45-2), EIO for a write that failed.
fn written(result: Result<u64, taaj::Unwritten>, count: usize) -> isize {
    match result {
        Ok(_) => count as isize,
        Err(taaj::Unwritten::Terminal(wait)) => fail(crate::terminal::refused(wait)),
        Err(taaj::Unwritten::Failed(_)) => fail(EIO),
    }
}

/// For a lock's wait (locks-2): whether a signal's handler installed
/// without SA_RESTART has run on this thread since the wait began -
/// POSIX's EINTR (eintr-1: any handler, before). A signal that only
/// came, blocked, and was kept pending (signal.c), or whose handler has
/// SA_RESTART, interrupts the wait too, but it waits on.
fn handler_ran() -> impl FnMut() -> bool {
    let unless = crate::interrupt::Unless::restartable();
    move || unless.ran()
}

/// This program's key for fcntl's locks (fileserver's `locks`): 64 random
/// bits, made the first time it is asked for. With it the file service
/// holds a lock as this process's, whichever descriptor took it, as
/// POSIX says - it cannot tell processes apart itself. A program this
/// one starts makes its own, so it does not share this one's locks.
fn process_key() -> u64 {
    use core::sync::atomic::AtomicU64;
    static KEY: AtomicU64 = AtomicU64::new(0);
    let known = KEY.load(Ordering::Relaxed);
    if known != 0 {
        return known;
    }
    let mut bytes = [0u8; 8];
    let mut key = 0;
    while key == 0 {
        let _ = taaj::random(&mut bytes);
        key = u64::from_le_bytes(bytes);
    }
    match KEY.compare_exchange(0, key, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => key,
        Err(first) => first,
    }
}

/// fcntl's F_GETLK, F_SETLK and F_SETLKW: record locks on a range of the
/// file, kept by the file service (locks-1). Owned by this process - its
/// key goes with each - as POSIX says: one descriptor's lock is not in
/// another's way, and closing any descriptor of the file lets go of
/// every lock the process holds on it. F_GETLK says l_pid -1: the
/// service knows the holder's key, not its process number (which is only
/// its parent's number for it here).
fn record_lock(fd: c_int, command: c_int, lock: *mut Flock) -> c_int {
    use taaj::files::lock as wire;
    if lock.is_null() {
        return fail(crate::errno::EFAULT);
    }
    // SAFETY: the caller's struct flock.
    let asked = unsafe { &mut *lock };
    let kind = match asked.l_type {
        0 => wire::READ,
        1 => wire::WRITE,
        2 if command != F_GETLK => wire::UNLOCK,
        _ => return fail(EINVAL),
    };
    let whence = asked.l_whence;
    if !(0..=2).contains(&whence) {
        return fail(EINVAL);
    }
    let (from, length) = (asked.l_start, asked.l_len);
    let answer = lock_request(fd, whence == 2, |channel, offset, size| {
        // From the start of the file; a negative length is the bytes
        // before `start`, as POSIX lets it be.
        let base = match whence {
            0 => 0,
            1 => offset as i128,
            _ => size as i128,
        };
        let mut start = base + from as i128;
        let mut count = length as i128;
        if count < 0 {
            start += count;
            count = -count;
        }
        if start < 0 || start > i64::MAX as i128 {
            return Err(FileError::Refused(taaj::files::Status::BadRequest));
        }
        let wire_command = match command {
            F_GETLK => wire::GET,
            F_SETLK => wire::SET,
            _ => wire::SET_WAIT,
        };
        taaj::files::lock_on(channel, wire_command, kind, start as u64, count as u64, Some(process_key()), &mut handler_ran())
    });
    match answer {
        Ok(None) if command == F_GETLK => {
            asked.l_type = 2; // F_UNLCK: nothing in the way
            0
        }
        Ok(Some((kind, start, length))) => {
            asked.l_type = core::ffi::c_short::from(kind);
            asked.l_whence = 0;
            asked.l_start = start as c_long;
            asked.l_len = length as c_long;
            asked.l_pid = -1;
            0
        }
        Ok(None) => 0,
        Err(code) => fail(code),
    }
}

/// What the C function `fcntl` (libc/c/fcntl.c) calls, its argument
/// already taken out: fcntl.h says what each command does here.
#[no_mangle]
pub extern "C" fn __taaj_fcntl(fd: c_int, command: c_int, argument: c_long) -> c_int {
    if matches!(command, F_GETLK | F_SETLK | F_SETLKW) {
        return record_lock(fd, command, argument as *mut Flock);
    }
    if command == F_DUPFD || command == F_DUPFD_CLOEXEC {
        return with(|state| {
            let copy = match copy_of(state, fd) {
                Ok(copy) => copy,
                Err(code) => return fail(code),
            };
            let from = match usize::try_from(argument) {
                Ok(from) if from < OPEN_MAX => from,
                _ => return fail(EINVAL),
            };
            // A number past the end of the table is free too.
            let free = |slot: usize| state.table.get(slot).is_none_or(Option::is_none);
            let Some(slot) = (from..OPEN_MAX).find(|&slot| free(slot)) else { return fail(EMFILE) };
            while state.table.len() <= slot {
                state.table.push(None);
            }
            state.table[slot] = Some(copy);
            state.set_cloexec(slot, command == F_DUPFD_CLOEXEC);
            slot as c_int
        });
    }
    // A shared memory object's (J59): asked with the table let go - its
    // lock is taken before the table's where the service is asked
    // (shm.rs), so never the other way round here.
    if command == F_GETFL {
        let shm = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
            Some(Open::Shm(shm)) => Some(shm.clone()),
            _ => None,
        });
        if let Some(shm) = shm {
            return crate::shm::flags(&shm);
        }
    }
    with(|state| {
        let slot = fd as usize;
        let cloexec = state.is_cloexec(slot);
        let open = match usize::try_from(fd).ok().and_then(|fd| state.table.get_mut(fd)).and_then(Option::as_mut) {
            Some(open) => open,
            None => return fail(EBADF),
        };
        match (command, open) {
            // Close-on-exec: whether a program this one starts gets the
            // descriptor (spawn.rs).
            (F_GETFD, _) => c_int::from(cloexec),
            (F_SETFD, _) => {
                state.set_cloexec(slot, argument & FD_CLOEXEC != 0);
                0
            }
            (F_GETFL, Open::File(file)) => file.lock().flags,
            (F_GETFL, Open::Input) => O_RDONLY,
            (F_GETFL, Open::Output | Open::Error) => O_WRONLY,
            (F_GETFL, Open::Terminal) => 2, // O_RDWR
            (F_GETFL, Open::Watch(_)) => O_RDONLY,
            (F_GETFL, Open::Socket(socket)) => 2 | if socket.lock().nonblocking { O_NONBLOCK } else { 0 }, // O_RDWR
            // A pipe's ends: one way each, and O_NONBLOCK kept on the
            // end, for every descriptor of it (pipes.rs).
            (F_GETFL, Open::PipeRead(end)) => O_RDONLY | if end.nonblocking.load(Ordering::Relaxed) { O_NONBLOCK } else { 0 },
            (F_GETFL, Open::PipeWrite(end)) => O_WRONLY | if end.nonblocking.load(Ordering::Relaxed) { O_NONBLOCK } else { 0 },
            (F_SETFL, Open::File(file)) => {
                let mut file = file.lock();
                let changeable = O_APPEND | O_NONBLOCK;
                file.flags = (file.flags & !changeable) | (argument as c_int & changeable);
                0
            }
            // A socket's reads, writes and accepts fail with EAGAIN
            // rather than wait (K33).
            (F_SETFL, Open::Socket(socket)) => {
                socket.lock().nonblocking = argument as c_int & O_NONBLOCK != 0;
                0
            }
            (F_SETFL, Open::PipeRead(end)) => {
                end.nonblocking.store(argument as c_int & O_NONBLOCK != 0, Ordering::Relaxed);
                0
            }
            (F_SETFL, Open::PipeWrite(end)) => {
                end.nonblocking.store(argument as c_int & O_NONBLOCK != 0, Ordering::Relaxed);
                0
            }
            (F_SETFL, _) => 0,
            _ => fail(EINVAL),
        }
    })
}
