//! What files are, and directories: stat, fstat, lstat; mkdir, rmdir,
//! access; opendir, readdir, closedir, rewinddir; utimensat, futimens,
//! utime, utimes, which mark a file changed. And the calls about
//! permissions (chmod, fchmod, umask), which TheTaaJ's files keep
//! (J76) and nothing enforces yet: sys/stat.h says what each field of
//! `struct stat` can and cannot say here.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_uint};
use core::ptr;

use taaj::files::{Kind, Metadata};

use crate::at::AT_FDCWD;
use crate::system::TimeT;
use crate::descriptors::{fail, reason, text, with, Open};
use crate::errno::*;

// The kinds and permissions of st_mode (sys/stat.h).
const S_IFREG: c_uint = 0o100000;
const S_IFDIR: c_uint = 0o040000;
const S_IFCHR: c_uint = 0o020000;
const S_IFIFO: c_uint = 0o010000;
const S_IFLNK: c_uint = 0o120000;
const S_IFSOCK: c_uint = 0o140000;

/// sys/stat.h's `struct timespec` fields: seconds (a time_t, 64 bits
/// on every machine) and nanoseconds (a long).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Time {
    seconds: TimeT,
    nanoseconds: c_long,
}

/// sys/stat.h's `struct stat`, field for field.
#[repr(C)]
#[derive(Default)]
pub struct Stat {
    st_dev: u64,
    st_ino: u64,
    st_nlink: u64,
    st_mode: c_uint,
    st_uid: c_uint,
    st_gid: c_uint,
    st_rdev: u64,
    st_size: i64,
    st_blksize: i64,
    st_blocks: i64,
    st_atim: Time,
    st_mtim: Time,
    st_ctim: Time,
}

// The layout sys/stat.h gives (clang's for each target, k175-6b): dev,
// ino, nlink (8 each), mode, uid, gid (4 each), rdev, size, blksize,
// blocks (8 each), three timespecs. On the 64-bit machines a hole of 4
// after gid puts rdev at 40 and a timespec is 16; on i686 (ILP32) a
// 64-bit field is 4-aligned in a structure, so there is no hole, and a
// timespec is 12 (a 64-bit time_t and a 32-bit long). ARMv7's EABI
// (k175-armv7-2) and RV32 (k175-rv32-2), ILP32 too, align a 64-bit
// field to 8 as the 64-bit machines do: their offsets, and a timespec
// of 16 (clang's for armv7a and riscv32, read from offsetof).
#[cfg(not(target_arch = "x86"))]
const _: () = assert!(
    core::mem::offset_of!(Stat, st_mode) == 24
        && core::mem::offset_of!(Stat, st_rdev) == 40
        && core::mem::offset_of!(Stat, st_size) == 48
        && core::mem::offset_of!(Stat, st_atim) == 72
        && core::mem::offset_of!(Stat, st_mtim) == 88
        && core::mem::size_of::<Stat>() == 120
);
#[cfg(target_arch = "x86")]
const _: () = assert!(
    core::mem::offset_of!(Stat, st_mode) == 24
        && core::mem::offset_of!(Stat, st_rdev) == 36
        && core::mem::offset_of!(Stat, st_size) == 44
        && core::mem::offset_of!(Stat, st_atim) == 68
        && core::mem::offset_of!(Stat, st_mtim) == 80
        && core::mem::size_of::<Stat>() == 104
);

/// A number for the file at `path` (from the root, every symbolic link
/// on the way followed): FNV-1a of the path, 63 bits of it. For a file
/// with one name the path is the file, so the same path always gives
/// the same number, and different files different numbers unless two
/// hashes collide. Never 0, which some programs take to mean "no file";
/// never with the top bit, which `numbered` keeps for the service's own
/// numbers.
pub fn inode(path: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash & !SERVICE_NUMBERED).max(1)
}

/// st_ino's top bit: the number is the file service's (`numbered`).
const SERVICE_NUMBERED: u64 = 1 << 63;

/// st_ino of what was found at `path` (from the root, every link on the
/// way followed - `Files::metadata_reached`), which the service says is
/// `file` (STAT's, k264-3; 0 for none): a file with more than one name
/// (TaajFS's hard links, J109) by the service's number for it, the same
/// whichever name reached it; anything else by `path`. So a symbolic
/// link and what it leads to have one number, as on Linux - they had
/// two, the names each was asked by, and os.path.samefile(link, target)
/// said False. The two kinds never meet: the service's have the top bit
/// set, the paths' never.
pub fn numbered(path: &str, file: u64) -> u64 {
    if file == 0 {
        inode(path)
    } else {
        file | SERVICE_NUMBERED
    }
}

/// st_dev of what was found under the mount at `mount` in the program's
/// namespace (`Files::mount_of`; None, the root's files): 1 for the
/// root's, as every file was before k264-3; another number for each
/// mount - /tmp's files are another volume, of another service, and
/// st_ino is only one volume's. Never 1, nor 2 (a shared memory object's,
/// fstat). os.path.ismount then sees /tmp as a mount point, as on Linux.
pub fn device(mount: Option<&str>) -> u64 {
    match mount {
        None => 1,
        Some(at) => inode(&format!("dev:/{at}")).max(3),
    }
}

/// The time a file's change stamp is told as: the stamp in seconds,
/// and never less than 1 - `make` takes 0 to mean there is no file. A
/// file not changed since stamping began (stamp 0) is 1, older than any
/// stamped one: a commit's stamp is at least 2 (sys/stat.h).
///
/// A file with a time of its own (TaajFS version 6: nanoseconds since
/// 1970, from the clock of whoever wrote it) is told that instead: a
/// real date, for `ls -l` and for people. The two kinds order rightly
/// against each other: every file with a time was written after every
/// file with only a stamp (seconds since 1970 that small are before
/// any clock TheTaaJ has read), and the volume never gives a newer
/// change an older time.
fn time_of(stamp: u64, time: u64) -> Time {
    if time != 0 {
        let seconds = TimeT::try_from(time / 1_000_000_000).unwrap_or(TimeT::MAX);
        return Time { seconds, nanoseconds: (time % 1_000_000_000) as c_long };
    }
    Time { seconds: TimeT::try_from(stamp.max(1)).unwrap_or(TimeT::MAX), nanoseconds: 0 }
}

/// What STAT said of the file found at `path` (J76: its owner, mode and
/// times too, where the store keeps them - TaajFS version 8; else the
/// defaults, as before), on the device `device`.
fn describe(path: &str, device: u64, found: &Metadata) -> Stat {
    let size = i64::try_from(found.size).unwrap_or(i64::MAX);
    let meta = found.meta;
    let modified = time_of(found.stamp, found.modified);
    // A time not kept (0) is the time it last changed.
    let or_modified = |time: u64| if time == 0 { modified } else { time_of(found.stamp, time) };
    Stat {
        st_atim: or_modified(meta.accessed),
        st_mtim: modified,
        st_ctim: or_modified(meta.changed),
        st_dev: device,
        st_ino: numbered(path, found.file),
        st_nlink: u64::from(meta.links.max(1)),
        st_mode: meta.mode & 0o7777
            | match found.kind {
                Kind::File => S_IFREG,
                Kind::Directory => S_IFDIR,
                Kind::Symlink => S_IFLNK,
                Kind::Socket => S_IFSOCK,
            },
        st_uid: meta.owner,
        st_gid: meta.group,
        st_size: size,
        st_blksize: 4096,
        st_blocks: (size + 511) / 512,
        ..Stat::default()
    }
}

/// `stat(path, out)`: what is at `path`. 0, or -1 with errno.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte; `out` valid
/// for writing.
#[no_mangle]
pub unsafe extern "C" fn stat(path: *const c_char, out: *mut Stat) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { fstatat(AT_FDCWD, path, out, 0) }
}

/// `fstatat(dirfd, path, out, flags)`: stat, with `path` taken from the
/// directory `dirfd` is open on (at.rs); with AT_EMPTY_PATH and an
/// empty `path`, fstat of `dirfd` itself. AT_SYMLINK_NOFOLLOW: a
/// symbolic link the path ends in is said as itself (lstat, J77).
///
/// # Safety
/// As for `stat`.
#[no_mangle]
pub unsafe extern "C" fn fstatat(dirfd: c_int, path: *const c_char, out: *mut Stat, flags: c_int) -> c_int {
    use crate::at::{AT_EMPTY_PATH, AT_SYMLINK_NOFOLLOW};
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    if flags & !(AT_EMPTY_PATH | AT_SYMLINK_NOFOLLOW) != 0 {
        return fail(EINVAL);
    }
    if name.is_empty() && flags & AT_EMPTY_PATH != 0 {
        // SAFETY: the caller's promise.
        return unsafe { fstat(dirfd, out) };
    }
    // Numbered by where it was found, links followed (k264-3): a link
    // and what it leads to say one st_ino.
    let found = with(|state| crate::at::place(state, dirfd, name)).and_then(|place| {
        let (found, reached) = place.files.metadata_reached(&place.name, flags & AT_SYMLINK_NOFOLLOW == 0).map_err(reason)?;
        Ok(describe(&place.whole(&reached), device(place.files.mount_of(&reached)), &found))
    });
    match found {
        Ok(status) => {
            // SAFETY: the caller's promise.
            unsafe { out.write(status) };
            0
        }
        Err(code) => fail(code),
    }
}

/// `lstat(path, out)`: stat, but a symbolic link the path ends in is
/// said as itself (J77).
///
/// # Safety
/// As for `stat`.
#[no_mangle]
pub unsafe extern "C" fn lstat(path: *const c_char, out: *mut Stat) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { fstatat(AT_FDCWD, path, out, crate::at::AT_SYMLINK_NOFOLLOW) }
}

/// `fstat(fd, out)`: what an open descriptor is. A file is asked about
/// on its own channel - so it is the file, wherever its name went; the
/// three standard ones are character devices, and a pipe's end is a
/// FIFO.
///
/// # Safety
/// `out` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn fstat(fd: c_int, out: *mut Stat) -> c_int {
    // A shared memory object (J59): a regular file of its size - asked
    // with the table let go, as the service may be asked (shm.rs).
    let shm = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::Shm(shm)) => Some(shm.clone()),
        _ => None,
    });
    if let Some(shm) = shm {
        let (size, mode, id) = crate::shm::stat(&shm);
        let status = Stat {
            st_dev: 2,
            // The object's id: every descriptor of it, in any program,
            // says the same, and another object another.
            st_ino: id,
            st_nlink: 1,
            st_mode: S_IFREG | mode,
            st_size: size as i64,
            st_blksize: 4096,
            ..Stat::default()
        };
        // SAFETY: the caller's promise.
        unsafe { out.write(status) };
        return 0;
    }
    // Either the answer at once, or the file to ask, once the table is
    // let go: the service may take its time.
    let found = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        // With the namespace, for st_dev: the file is locked only once
        // the table is let go (a read may hold it long).
        Some(Open::File(file)) => Ok(Err((file.clone(), state.files().cloned()))),
        Some(Open::PipeRead(_) | Open::PipeWrite(_)) => {
            Ok(Ok(Stat { st_dev: 1, st_ino: 1 + fd as u64, st_nlink: 1, st_mode: S_IFIFO | 0o600, st_blksize: 4096, ..Stat::default() }))
        }
        // A socket is one (k264-4: it said a character device, and
        // S_ISSOCK was false for every socket, a socketpair's too).
        Some(Open::Socket(_)) => {
            Ok(Ok(Stat { st_dev: 1, st_ino: 1 + fd as u64, st_nlink: 1, st_mode: S_IFSOCK | 0o777, st_blksize: 4096, ..Stat::default() }))
        }
        Some(Open::Input | Open::Output | Open::Error | Open::Terminal | Open::Shm(_) | Open::Watch(_)) => Ok(Ok(Stat {
            st_dev: 1,
            st_ino: 1 + fd as u64,
            st_nlink: 1,
            st_mode: S_IFCHR | 0o620,
            st_blksize: 4096,
            ..Stat::default()
        })),
        None => Err(EBADF),
    })
    .and_then(|found| match found {
        Ok(status) => Ok(status),
        Err((file, namespace)) => {
            let file = file.lock();
            let found = file.file.metadata().map_err(reason)?;
            // The path it was opened at, links followed (open_reached):
            // the st_dev and st_ino stat of the same name says (k264-3).
            // A file the chooser gave (`File::path`'s CHOSEN_PATH) is
            // under no mount of this program's: none looked for.
            let mount = namespace.as_deref().filter(|_| file.path.starts_with('/')).and_then(|files| files.mount_of(file.path.trim_start_matches('/')));
            Ok(describe(&file.path, device(mount), &found))
        }
    });
    match found {
        Ok(status) => {
            // SAFETY: the caller's promise.
            unsafe { out.write(status) };
            0
        }
        Err(code) => fail(code),
    }
}

/// `mkdir(path, mode)`: a new, empty directory, with `mode` less the
/// umask (`mkdirat`).
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn mkdir(path: *const c_char, mode: c_uint) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { mkdirat(AT_FDCWD, path, mode) }
}

/// `mkdirat(dirfd, path, mode)`: mkdir, with `path` taken from the
/// directory `dirfd` is open on (at.rs).
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn mkdirat(dirfd: c_int, path: *const c_char, mode: c_uint) -> c_int {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    // With its mode, less the umask (J122; a constant 022 before), where
    // modes are kept (J76) - and not a second commit for the service's
    // own 0755. The mask is read in `with`: a parent's is taken there,
    // at the first use of the descriptors' state (descriptors.rs).
    let made = with(|state| crate::at::place(state, dirfd, name)).and_then(|place| {
        // The root itself ("/", "/.", "a/.."): there already, EEXIST as
        // POSIX says - the service is asked to make a directory with no
        // name and refuses it EINVAL, and a program making a path's
        // directories from the root on (WordGrinder's Mkdirs) stopped at
        // the first (office-wg-1).
        if place.shown.trim_matches('/').is_empty() {
            return Err(EEXIST);
        }
        place.files.make_directory(&place.name).map_err(reason)?;
        if let Some(mode) = crate::mask::directory(mode, crate::mask::get()) {
            place.files.set_mode(&place.name, mode).map_err(reason)?;
        }
        Ok(())
    });
    match made {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `rmdir(path)`: removes an empty directory.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn rmdir(path: *const c_char) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { crate::descriptors::unlinkat(AT_FDCWD, path, crate::at::AT_REMOVEDIR) }
}

// access's questions (unistd.h).
const W_OK: c_int = 2;

/// `access(path, mode)`: may this program use what is at `path` so?
/// F_OK: is it there. R_OK and X_OK: yes, if it is there - the service
/// lets a program that was given the files read them all. W_OK: only if
/// this program's channel to the files is one that may change them.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn access(path: *const c_char, mode: c_int) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { faccessat(AT_FDCWD, path, mode, 0) }
}

/// `faccessat(dirfd, path, mode, flags)`: access, with `path` taken
/// from the directory `dirfd` is open on (at.rs). W_OK asks that
/// directory's channel - one opened to read refuses changes - or, for
/// the namespace, the files this program was given. The flags
/// (AT_EACCESS, AT_SYMLINK_NOFOLLOW) change nothing: everyone is the
/// same, and there are no links.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn faccessat(dirfd: c_int, path: *const c_char, mode: c_int, flags: c_int) -> c_int {
    use crate::at::{AT_EACCESS, AT_SYMLINK_NOFOLLOW};
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    if flags & !(AT_EACCESS | AT_SYMLINK_NOFOLLOW) != 0 {
        return fail(EINVAL);
    }
    let allowed = with(|state| crate::at::place(state, dirfd, name)).and_then(|place| {
        place.files.stat(&place.name).map_err(reason)?;
        // Asked of the directory's own channel for a name from a
        // directory descriptor (place.on): `place.files` is then the
        // namespace with that channel beside it (k264-2), whose
        // `read_only` would answer for the namespace's root.
        let read_only = match place.on {
            Some(channel) => taaj::files::Files::new(channel).read_only(),
            None => place.files.read_only(),
        };
        if mode & W_OK != 0 && read_only.map_err(reason)? {
            return Err(EROFS);
        }
        Ok(())
    });
    match allowed {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// Runs `change` on the file `path` names, from `dirfd` (at.rs): 0, or
/// -1 with errno.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
unsafe fn change_at(dirfd: c_int, path: *const c_char, change: impl FnOnce(&taaj::files::Files, &str) -> Result<(), taaj::files::FileError>) -> c_int {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    match with(|state| crate::at::place(state, dirfd, name)).and_then(|place| change(&place.files, &place.name).map_err(reason)) {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// Runs `change` on the file open as `fd`, on its own channel: 0, or -1
/// with errno.
fn change_fd(fd: c_int, change: impl FnOnce(&taaj::files::File) -> Result<(), taaj::files::FileError>) -> c_int {
    let file = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::File(file)) => Ok(file.clone()),
        Some(_) => Err(EINVAL),
        None => Err(EBADF),
    });
    match file.and_then(|file| change(&file.lock().file).map_err(reason)) {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `chmod(path, mode)`: the file's permission bits (J76: kept by TaajFS
/// version 8, not yet enforced - that waits for users; a store with no
/// modes, as /tmp, says yes and forgets).
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn chmod(path: *const c_char, mode: c_uint) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { fchmodat(AT_FDCWD, path, mode, 0) }
}

/// `fchmodat(dirfd, path, mode, flags)`: as chmod, from `dirfd`.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn fchmodat(dirfd: c_int, path: *const c_char, mode: c_uint, _flags: c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { change_at(dirfd, path, |files, name| files.set_mode(name, mode & 0o7777)) }
}

/// `fchmod(fd, mode)`: as chmod, for an open descriptor.
#[no_mangle]
pub extern "C" fn fchmod(fd: c_int, mode: c_uint) -> c_int {
    change_fd(fd, |file| file.set_mode(mode & 0o7777))
}

/// `umask(mask)`: the permissions new files and directories do not get
/// (J122): open's and mkdir's modes lose these bits, and the programs
/// this one starts begin with the same mask (spawn.rs hands it down).
/// Its permission bits are kept; the mask before is returned. (Until
/// J122's rest it was always 022, and a mask set was forgotten.)
#[no_mangle]
pub extern "C" fn umask(mask: c_uint) -> c_uint {
    mask_now();
    crate::mask::set(mask)
}

/// The umask now: the descriptors' state made first, where a parent's
/// mask is taken (descriptors.rs) - it must not come after, and undo, a
/// mask set here. Not for use inside `with`.
pub(crate) fn mask_now() -> u32 {
    with(|_| ());
    crate::mask::get()
}

// ---- directories ----

// readdir's kinds (dirent.h).
pub(crate) const DT_DIR: u8 = 4;
pub(crate) const DT_REG: u8 = 8;
const DT_LNK: u8 = 10;
const DT_SOCK: u8 = 12;

/// dirent.h's `struct dirent`.
#[repr(C)]
pub struct Dirent {
    d_ino: u64,
    d_off: i64,
    d_reclen: u16,
    pub(crate) d_type: u8,
    pub(crate) d_name: [c_char; 256],
}

/// dirent.h's `DIR`: the directory's names, read all at once when it is
/// opened (the file service lists a directory in one request), and
/// where readdir has got to.
pub struct Dir {
    pub(crate) path: String,
    /// The descriptor it reads (fdopendir), or dirfd made for it; -1
    /// for none. closedir closes it.
    fd: c_int,
    pub(crate) entries: Vec<(String, u8)>,
    /// Each entry's file (LIST_IDS, k264-3), for d_ino: as many as
    /// `entries`, or none (a listing, fs_query.h's: numbered by path).
    ids: Vec<u64>,
    pub(crate) next: usize,
    pub(crate) entry: Dirent,
    /// A live query's (fs_query.h, J113): its changes, after the names
    /// it found first. Closed with the DIR.
    pub(crate) live: Option<taaj::files::LiveQuery>,
}

impl Dir {
    /// A DIR of `entries` (name and DT_ kind) read as if from the
    /// directory at `path` (from the root): fs_query.h's and fs_index.h's
    /// lists, which readdir reads too.
    pub(crate) fn listing(path: String, entries: Vec<(String, u8)>, live: Option<taaj::files::LiveQuery>) -> *mut Dir {
        Box::into_raw(Box::new(Dir {
            path,
            fd: -1,
            entries,
            ids: Vec::new(),
            next: 0,
            entry: Dirent { d_ino: 0, d_off: 0, d_reclen: 0, d_type: 0, d_name: [0; 256] },
            live,
        }))
    }
}

/// `opendir(path)`: a directory to read the names of with readdir, or
/// null with errno. "." and ".." come first, as on Unix.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn opendir(path: *const c_char) -> *mut Dir {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail_null(code),
    };
    let listed = with(|state| {
        let files = state.files().ok_or(EACCES)?;
        // /proc/self is /proc/PID, which only this program knows (J66).
        let own = crate::at::own(&format!("/{}", files.resolve(name))).transpose()?;
        let name = own.as_deref().unwrap_or(name);
        // Where the links on the way led (k264-3): the entries' paths,
        // which d_ino numbers them by, are as stat's of the same names.
        let (found, reached) = files.metadata_reached(name, true).map_err(reason)?;
        if found.kind != Kind::Directory {
            return Err(ENOTDIR);
        }
        let mut entries = Vec::from([(String::from("."), DT_DIR), (String::from(".."), DT_DIR)]);
        let mut ids = Vec::from([0, 0]);
        // Listed with each file's number (LIST_IDS), where the service
        // has one: d_ino is then what lstat's st_ino says of each name,
        // a hard link's too (CPython's DirEntry.inode()).
        files
            .list_identified(&format!("/{reached}"), |entry, kind, _size, file| {
                let kind = match kind {
                    Kind::Directory => DT_DIR,
                    Kind::Symlink => DT_LNK,
                    Kind::Socket => DT_SOCK,
                    Kind::File => DT_REG,
                };
                entries.push((String::from(entry), kind));
                ids.push(file);
            })
            .map_err(reason)?;
        Ok((format!("/{reached}"), entries, ids))
    });
    match listed {
        Ok((path, entries, ids)) => {
            let dir = Dir::listing(path, entries, None);
            // SAFETY: just made, and not yet anyone else's.
            unsafe { (*dir).ids = ids };
            dir
        }
        Err(code) => fail_null(code),
    }
}

/// `readdir(dir)`: the next name, or null at the end. The entry is the
/// DIR's own, overwritten by the next call.
///
/// # Safety
/// `dir` must come from opendir and not have been closed.
#[no_mangle]
pub unsafe extern "C" fn readdir(dir: *mut Dir) -> *mut Dirent {
    // SAFETY: the caller's promise.
    let dir = unsafe { &mut *dir };
    let Some((name, kind)) = dir.entries.get(dir.next) else {
        return ptr::null_mut();
    };
    let file = dir.ids.get(dir.next).copied().unwrap_or(0);
    dir.next += 1;
    let whole = match name.as_str() {
        "." => dir.path.clone(),
        ".." => String::from("/"), // only its number is affected, and nothing uses it
        _ if dir.path == "/" => format!("/{name}"),
        _ => format!("{}/{name}", dir.path),
    };
    let entry = &mut dir.entry;
    entry.d_ino = numbered(&whole, file);
    entry.d_off = dir.next as i64;
    entry.d_reclen = core::mem::size_of::<Dirent>() as u16;
    entry.d_type = *kind;
    let n = name.len().min(255);
    for (to, from) in entry.d_name.iter_mut().zip(name.bytes().take(n)) {
        *to = from as c_char;
    }
    entry.d_name[n] = 0;
    entry
}

/// `rewinddir(dir)`: readdir starts again from the first name (the
/// names read when it was opened).
///
/// # Safety
/// `dir` must come from opendir and not have been closed.
#[no_mangle]
pub unsafe extern "C" fn rewinddir(dir: *mut Dir) {
    // SAFETY: the caller's promise.
    unsafe { (*dir).next = 0 };
}

/// `telldir(dir)` (XSI): where readdir has got to - the number of the
/// next entry, which seekdir takes back.
///
/// # Safety
/// `dir` must come from opendir and not have been closed.
#[no_mangle]
pub unsafe extern "C" fn telldir(dir: *mut Dir) -> c_long {
    // SAFETY: the caller's promise.
    unsafe { (*dir).next as c_long }
}

/// `seekdir(dir, place)` (XSI): readdir goes on from a place telldir
/// gave. The names are the ones read when the DIR was opened, so a
/// place stays good; one past the end (not telldir's) is the end.
///
/// # Safety
/// `dir` must come from opendir and not have been closed.
#[no_mangle]
pub unsafe extern "C" fn seekdir(dir: *mut Dir, place: c_long) {
    // SAFETY: the caller's promise.
    let dir = unsafe { &mut *dir };
    dir.next = usize::try_from(place).unwrap_or(usize::MAX).min(dir.entries.len());
}

/// `closedir(dir)`: done with it.
///
/// # Safety
/// `dir` must come from opendir and not have been closed.
#[no_mangle]
pub unsafe extern "C" fn closedir(dir: *mut Dir) -> c_int {
    if dir.is_null() {
        return fail(EBADF);
    }
    // SAFETY: the caller's promise: it came from Box::into_raw in opendir.
    let dir = unsafe { Box::from_raw(dir) };
    if dir.fd >= 0 {
        crate::descriptors::close(dir.fd);
    }
    0
}

/// The path from the root that descriptor `fd` was opened on, if it is
/// a file's or a directory's.
fn path_of(fd: c_int) -> Result<String, c_int> {
    match crate::descriptors::open_at(fd) {
        // A path, not a picked file's mark (`File::path`): that is no
        // name here, and a file's anyway.
        Some(crate::descriptors::Open::File(file)) => Some(file.lock().path.clone()).filter(|path| path.starts_with('/')).ok_or(ENOTDIR),
        Some(_) => Err(ENOTDIR),
        None => Err(EBADF),
    }
}

/// `fdopendir(fd)`: opendir on what `fd` - opened with O_DIRECTORY - is
/// open on. The DIR then owns `fd`: closedir closes it.
#[no_mangle]
pub extern "C" fn fdopendir(fd: c_int) -> *mut Dir {
    let path = match path_of(fd) {
        Ok(path) => path,
        Err(code) => return fail_null(code),
    };
    let Ok(path) = alloc::ffi::CString::new(path) else { return fail_null(EINVAL) };
    // SAFETY: a string ending in a zero.
    let dir = unsafe { opendir(path.as_ptr()) };
    if !dir.is_null() {
        // SAFETY: just made.
        unsafe { (*dir).fd = fd };
    }
    dir
}

/// `dirfd(dir)`: a descriptor for the directory `dir` reads - the one
/// fdopendir was given, or one opened now (O_DIRECTORY) and kept until
/// closedir. -1 with errno if it cannot be opened.
///
/// # Safety
/// `dir` must come from opendir or fdopendir and not have been closed.
#[no_mangle]
pub unsafe extern "C" fn dirfd(dir: *mut Dir) -> c_int {
    // SAFETY: the caller's promise.
    let dir = unsafe { &mut *dir };
    if dir.fd < 0 {
        let Ok(path) = alloc::ffi::CString::new(dir.path.clone()) else { return fail(EINVAL) };
        // SAFETY: a string ending in a zero.
        dir.fd = unsafe { crate::descriptors::__taaj_open(path.as_ptr(), crate::descriptors::O_DIRECTORY) };
    }
    dir.fd
}

/// `fchdir(fd)`: chdir to the directory `fd` (opened with O_DIRECTORY)
/// is open on. ENOTDIR for anything else, EBADF for no descriptor.
#[no_mangle]
pub extern "C" fn fchdir(fd: c_int) -> c_int {
    let path = match path_of(fd) {
        Ok(path) => path,
        Err(code) => return fail(code),
    };
    let Ok(path) = alloc::ffi::CString::new(path) else { return fail(EINVAL) };
    // SAFETY: a string ending in a zero.
    unsafe { chdir(path.as_ptr()) }
}

// ---- marking a file changed -------------------------------------------

/// `UTIME_NOW` and `UTIME_OMIT` (sys/stat.h), in a timespec's
/// nanoseconds: now, and leave as it is.
const UTIME_NOW: c_long = (1 << 30) - 1;
const UTIME_OMIT: c_long = (1 << 30) - 2;

/// One of `utimensat`'s times as the file service takes it (J76): None
/// for UTIME_OMIT; nanoseconds since 1970 - the clock's for UTIME_NOW.
fn when(time: &Time) -> Result<Option<u64>, c_int> {
    match time.nanoseconds {
        UTIME_OMIT => Ok(None),
        UTIME_NOW => Ok(Some(taaj::realtime_ns())),
        nanoseconds if (0..1_000_000_000).contains(&nanoseconds) && time.seconds >= 0 => {
            Ok(Some(time.seconds as u64 * 1_000_000_000 + nanoseconds as u64))
        }
        _ => Err(EINVAL),
    }
}

/// The two times `times` says (null: both now). A change time of now is
/// a touch - its stamp moved, as `make` reads it - and None here.
///
/// # Safety
/// `times` null or valid for reading two.
unsafe fn times_of(times: *const Time) -> Result<(Option<u64>, Option<u64>, bool), c_int> {
    if times.is_null() {
        return Ok((None, None, true));
    }
    // SAFETY: the caller's promise.
    let (read, changed) = unsafe { (&*times, &*times.add(1)) };
    let touch = changed.nanoseconds == UTIME_NOW;
    Ok((when(read)?, if touch { None } else { when(changed)? }, touch))
}

/// Touches the file `name`, from `dirfd` (at.rs).
fn touch(dirfd: c_int, name: &str) -> Result<(), c_int> {
    let place = with(|state| crate::at::place(state, dirfd, name))?;
    place.files.touch(&place.name).map_err(reason)
}

/// `utimensat(dirfd, path, times, flags)`: the file's times (J76): the
/// time it was last read, and the time it last changed - now (null, or
/// UTIME_NOW: a touch, its stamp moved too), a time, or left
/// (UTIME_OMIT). `path` is taken from the directory `dirfd` is open on
/// (at.rs). A store that keeps no times says ENOTSUP to a time given,
/// having changed nothing (libc-conf-1: never 0 for times not set).
///
/// # Safety
/// `path` null or a string ending in a zero byte; `times` null or valid
/// for reading two.
#[no_mangle]
pub unsafe extern "C" fn utimensat(dirfd: c_int, path: *const c_char, times: *const Time, _flags: c_int) -> c_int {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    // SAFETY: the caller's promise.
    let set = unsafe { times_of(times) }.and_then(|(read, changed, now)| {
        // The times first, the touch after (libc-conf-1): a store that
        // refuses the times (ENOTSUP) has then changed nothing.
        if read.is_some() || changed.is_some() {
            let place = with(|state| crate::at::place(state, dirfd, name))?;
            place.files.set_times(&place.name, read, changed).map_err(reason)?;
        }
        if now {
            touch(dirfd, name)?;
        }
        Ok(())
    });
    match set {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `futimens(fd, times)`: as utimensat, for an open file.
///
/// # Safety
/// `times` null or valid for reading two.
#[no_mangle]
pub unsafe extern "C" fn futimens(fd: c_int, times: *const Time) -> c_int {
    let file = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::File(file)) => Ok(file.clone()),
        Some(_) => Err(EINVAL),
        None => Err(EBADF),
    });
    // The file itself, on its own channel: wherever its name went.
    let done = file.and_then(|file| {
        // SAFETY: the caller's promise.
        let (read, changed, now) = unsafe { times_of(times) }?;
        let file = file.lock();
        // As utimensat: the times, then the touch.
        if read.is_some() || changed.is_some() {
            file.file.set_times(read, changed).map_err(reason)?;
        }
        if now {
            file.file.touch().map_err(reason)?;
        }
        Ok(())
    });
    match done {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `utime(path, times)` (utime.h) and `utimes(path, times)` (sys/time.h):
/// with no times, marks the file changed now; with times, sets them, as
/// utimensat.
///
/// # Safety
/// `path` null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn utime(path: *const c_char, times: *const core::ffi::c_void) -> c_int {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    if times.is_null() {
        return match touch(AT_FDCWD, name) {
            Ok(()) => 0,
            Err(code) => fail(code),
        };
    }
    // struct utimbuf: the time read, the time changed, whole seconds,
    // each a time_t.
    // SAFETY: the caller's promise.
    let (read, changed) = unsafe { (*times.cast::<TimeT>(), *times.cast::<TimeT>().add(1)) };
    let seconds = |s: TimeT| Time { seconds: s, nanoseconds: 0 };
    let both = [seconds(read), seconds(changed)];
    // SAFETY: `both` is two times.
    unsafe { utimensat(AT_FDCWD, path, both.as_ptr(), 0) }
}

/// `utimes(path, times)`: as utime, its times two `struct timeval`s
/// (seconds and microseconds).
///
/// # Safety
/// `path` null or a string ending in a zero byte; `times` null or valid
/// for reading two timevals.
#[no_mangle]
pub unsafe extern "C" fn utimes(path: *const c_char, times: *const core::ffi::c_void) -> c_int {
    if times.is_null() {
        // SAFETY: the caller's promise, passed on.
        return unsafe { utime(path, times) };
    }
    let pair = times.cast::<crate::system::Timeval>();
    // SAFETY: the caller's promise: two (seconds, microseconds) pairs.
    let both = unsafe {
        [
            Time { seconds: (*pair).tv_sec, nanoseconds: (*pair).tv_usec * 1000 },
            Time { seconds: (*pair.add(1)).tv_sec, nanoseconds: (*pair.add(1)).tv_usec * 1000 },
        ]
    };
    // SAFETY: `both` is two times.
    unsafe { utimensat(AT_FDCWD, path, both.as_ptr(), 0) }
}

pub(crate) fn fail_null<T>(code: c_int) -> *mut T {
    errno.store(code, core::sync::atomic::Ordering::Relaxed);
    ptr::null_mut()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_is_what_sys_stat_h_says() {
        // dev, ino, nlink (8 each), mode, uid, gid (4 each), a hole to
        // the next 8, rdev, size, blksize, blocks, then three timespecs.
        assert_eq!(core::mem::offset_of!(Stat, st_mode), 24);
        assert_eq!(core::mem::offset_of!(Stat, st_rdev), 40);
        assert_eq!(core::mem::offset_of!(Stat, st_size), 48);
        assert_eq!(core::mem::offset_of!(Stat, st_mtim), 88);
        assert_eq!(core::mem::size_of::<Stat>(), 120);
        assert_eq!(core::mem::offset_of!(Dirent, d_type), 18);
        assert_eq!(core::mem::offset_of!(Dirent, d_name), 19);
    }

    #[test]
    fn a_path_has_one_number_and_different_paths_different_ones() {
        assert_eq!(inode("/docs/notes"), inode("/docs/notes"));
        assert_ne!(inode("/docs/notes"), inode("/docs/note"));
        assert_ne!(inode("/a/b"), inode("/ab"));
        assert_ne!(inode(""), 0);
    }
}

/// `chdir(path)`: names that do not start with '/' are taken from
/// `path` from now on, and getcwd says it. Only for this program: the
/// directory it was started in is the file service channel's, and the
/// channel stays; what changes is the directory this library puts in
/// front of names.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn chdir(path: *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    with(|state| {
        let Some(files) = state.files() else { return fail(EACCES) };
        match files.stat(name) {
            Ok((Kind::Directory, _)) => {}
            Ok((Kind::File | Kind::Symlink | Kind::Socket, _)) => return fail(ENOTDIR),
            Err(error) => return fail(reason(error)),
        }
        // The same namespace, with names taken from there.
        let moved = files.moved_to(name);
        state.files = Some(Some(alloc::sync::Arc::new(moved)));
        0
    })
}

/// Makes the file at `path` (from the root) exactly `length` bytes:
/// cut short, or with zeros added - one TRUNCATE (`Files::truncate`),
/// as ftruncate's. Before (batch1-watch-fix, MaK's find) a shorter file
/// was read and written again whole - emptied first - so on a full disk
/// truncate left it empty: data lost. Now nothing of it is rewritten. A
/// shorter size needs no new room for its data (TaajFS spends its
/// removal spare on it, as on a removal); a longer one that does not fit
/// is refused (ENOSPC) and the file is as it was.
fn cut_to(files: &taaj::files::Files, path: &str, length: u64) -> Result<(), c_int> {
    let size = match files.stat(path).map_err(reason)? {
        (Kind::File, size) => size,
        (Kind::Directory, _) => return Err(EISDIR),
        // (stat follows links: one left leads nowhere.)
        (Kind::Symlink, _) => return Err(ELOOP),
        // A socket's name holds no bytes: as Linux's truncate says.
        (Kind::Socket, _) => return Err(EINVAL),
    };
    if length == size {
        return Ok(());
    }
    // Looked at first (above): TRUNCATE makes a file that is not there,
    // and truncate says ENOENT.
    files.truncate(path, length).map_err(reason)
}

/// `truncate(path, length)`: the file becomes `length` bytes long.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn truncate(path: *const c_char, length: i64) -> c_int {
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    let Ok(length) = u64::try_from(length) else { return fail(EINVAL) };
    with(|state| {
        let Some(files) = state.files() else { return fail(EACCES) };
        let whole = format!("/{}", files.resolve(name));
        match cut_to(files, &whole, length) {
            Ok(()) => 0,
            Err(code) => fail(code),
        }
    })
}

/// `ftruncate(fd, length)`: truncate, for a file open for writing.
#[no_mangle]
pub extern "C" fn ftruncate(fd: c_int, length: i64) -> c_int {
    let Ok(length) = u64::try_from(length) else { return fail(EINVAL) };
    // A shared memory object (J59): its size, set once (shm.rs).
    let shm = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::Shm(shm)) => Some(shm.clone()),
        _ => None,
    });
    if let Some(shm) = shm {
        return crate::shm::truncate(&shm, length);
    }
    let file = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::File(file)) if file.lock().writes() => Ok(file.clone()),
        Some(_) => Err(EINVAL), // POSIX: not a file open for writing
        None => Err(EBADF),
    });
    // On the file's own channel, the table let go: the service sets the
    // size (protocol::TRUNCATE), filling with zeros when it grows.
    match file.and_then(|file| file.lock().file.truncate(length).map_err(reason)) {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `link(from, to)`: a second name for a file (J109: TaajFS version 9),
/// the same file under both. EXDEV across file services; EPERM where
/// the store has no hard links (/tmp, a FAT volume) and for a
/// directory, as Linux; EEXIST if `to` is there.
///
/// # Safety
/// Both null or strings ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn link(from: *const c_char, to: *const c_char) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { linkat(AT_FDCWD, from, AT_FDCWD, to, 0) }
}

/// `linkat(fromfd, from, tofd, to, flags)`: link, each name from its
/// own directory descriptor (at.rs). With no flags a symbolic link is
/// linked itself, as Linux does; with AT_SYMLINK_FOLLOW, what it leads
/// to (`followed`). Other flags: EINVAL.
///
/// # Safety
/// Both names null or strings ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn linkat(fromfd: c_int, from: *const c_char, tofd: c_int, to: *const c_char, flags: c_int) -> c_int {
    use crate::at::AT_SYMLINK_FOLLOW;
    if flags & !AT_SYMLINK_FOLLOW != 0 {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise, for each.
    let (from, to) = match unsafe { (text(from), text(to)) } {
        (Ok(from), Ok(to)) => (from, to),
        (Err(code), _) | (_, Err(code)) => return fail(code),
    };
    if flags & AT_SYMLINK_FOLLOW != 0 {
        return match followed(fromfd, from) {
            Ok(from) => crate::descriptors::link_places(fromfd, &from, tofd, to),
            Err(code) => fail(code),
        };
    }
    crate::descriptors::link_places(fromfd, from, tofd, to)
}

/// How many symbolic links `followed` goes through before it says
/// ELOOP: sys/param.h's MAXSYMLINKS, as Linux.
const SYMLINKS_MAX: usize = 40;

/// The name `name` (from `dirfd`) leads to once every symbolic link it
/// ends in is followed: a link's target from the root if it starts with
/// '/', else from the link's own directory. (Links in the directories
/// on the way are the file service's to follow, as for every name.)
/// The name itself if it is no link; ENOENT and the like if it is not
/// there; ELOOP if it is still a link after SYMLINKS_MAX were followed.
fn followed(dirfd: c_int, name: &str) -> Result<String, c_int> {
    let mut name = String::from(name);
    // SYMLINKS_MAX links followed, and the name then read once more.
    for _ in 0..=SYMLINKS_MAX {
        let target = with(|state| crate::at::place(state, dirfd, &name)).and_then(|place| match place.files.read_link(&place.name) {
            Ok(target) => Ok(Some(target)),
            // Not a link: the file service's answer to reading one.
            Err(taaj::files::FileError::Refused(taaj::files::Status::BadRequest)) => Ok(None),
            Err(error) => Err(reason(error)),
        })?;
        let Some(target) = target else { return Ok(name) };
        name = match (target.starts_with('/'), name.rfind('/')) {
            (false, Some(slash)) => format!("{}/{}", &name[..slash], target),
            _ => target,
        };
    }
    Err(ELOOP)
}

/// `symlink(target, path)`: a symbolic link at `path` to `target`
/// (J77: TaajFS version 8). EPERM where the store has none (/tmp).
///
/// # Safety
/// Both null or strings ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn symlink(target: *const c_char, path: *const c_char) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { symlinkat(target, AT_FDCWD, path) }
}

/// `symlinkat(target, dirfd, path)`: symlink, `path` from `dirfd`.
///
/// # Safety
/// As for symlink.
#[no_mangle]
pub unsafe extern "C" fn symlinkat(target: *const c_char, dirfd: c_int, path: *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    let target = match unsafe { text(target) } {
        Ok("") => return fail(ENOENT),
        Ok(target) => alloc::string::String::from(target),
        Err(code) => return fail(code),
    };
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    // A store that keeps no links (a memory file system) refuses the
    // request as one it does not know: EPERM, as POSIX says for a file
    // system that has none.
    let made = with(|state| crate::at::place(state, dirfd, name)).and_then(|place| match place.files.symlink(&target, &place.name) {
        Err(taaj::files::FileError::Refused(taaj::files::Status::BadRequest)) => Err(EPERM),
        done => done.map_err(reason),
    });
    match made {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `readlink(path, buffer, size)`: what a symbolic link points at. There
/// are none: EINVAL ("not a symbolic link") for anything that is there,
/// ENOENT for what is not.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn readlink(path: *const c_char, buffer: *mut c_char, size: usize) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { readlinkat(AT_FDCWD, path, buffer, size) }
}

/// `readlinkat(dirfd, path, buffer, size)`: readlink, from `dirfd`. One
/// link exists (J66): /proc/self/exe, to the program's own file, as on
/// Linux - where LLVM's getMainExecutable reads it. Its path goes into
/// `buffer`, as much as fits, with no zero byte after it (POSIX);
/// returns how many bytes. ENOENT for a program with no file.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte, and `buffer`
/// must have room for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn readlinkat(dirfd: c_int, path: *const c_char, buffer: *mut c_char, size: usize) -> isize {
    // SAFETY: the caller's promise.
    if let Ok("/proc/self/exe") = unsafe { text(path) } {
        let Some(file) = crate::executable() else { return fail(ENOENT) };
        let n = file.len().min(size);
        if n > 0 && buffer.is_null() {
            return fail(EFAULT);
        }
        // SAFETY: the caller's promise: `size` bytes at `buffer`.
        unsafe { ptr::copy_nonoverlapping(file.as_ptr(), buffer.cast::<u8>(), n) };
        return n as isize;
    }
    // SAFETY: the caller's promise.
    let name = match unsafe { text(path) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    let target = with(|state| crate::at::place(state, dirfd, name)).and_then(|place| match place.files.read_link(&place.name) {
        Ok(target) => Ok(target),
        // Not a link: EINVAL, as POSIX says. The service says the same
        // of a name that is not there, which is ENOENT (or what else
        // lstat finds wrong): CPython's test_os asks (k264-1).
        Err(taaj::files::FileError::Refused(taaj::files::Status::BadRequest)) => match place.files.lstat(&place.name) {
            Ok(_) => Err(EINVAL),
            Err(error) => Err(reason(error)),
        },
        Err(error) => Err(reason(error)),
    });
    match target {
        Ok(target) => {
            let n = target.len().min(size);
            if n > 0 && buffer.is_null() {
                return fail(EFAULT);
            }
            // SAFETY: the caller's promise: `size` bytes at `buffer`.
            unsafe { ptr::copy_nonoverlapping(target.as_ptr(), buffer.cast::<u8>(), n) };
            n as isize
        }
        Err(code) => fail::<isize>(code),
    }
}

/// `chown(path, owner, group)`: the file's owner and group (J76: kept,
/// not enforced). -1 (as an unsigned, (uid_t)-1) for either leaves it.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn chown(path: *const c_char, owner: c_uint, group: c_uint) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { fchownat(AT_FDCWD, path, owner, group, 0) }
}

/// `lchown(path, owner, group)`: chown of a symbolic link itself - which
/// TaajFS's CHOWN is, of any name: it does not follow the last.
///
/// # Safety
/// As for chown.
#[no_mangle]
pub unsafe extern "C" fn lchown(path: *const c_char, owner: c_uint, group: c_uint) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { fchownat(AT_FDCWD, path, owner, group, crate::at::AT_SYMLINK_NOFOLLOW) }
}

/// The owner and group to set: what is there for a -1.
fn owners(meta: &taaj::files::Metadata, owner: c_uint, group: c_uint) -> (u32, u32) {
    (if owner == c_uint::MAX { meta.meta.owner } else { owner }, if group == c_uint::MAX { meta.meta.group } else { group })
}

/// `fchownat(dirfd, path, owner, group, flags)`: as chown, from `dirfd`.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn fchownat(dirfd: c_int, path: *const c_char, owner: c_uint, group: c_uint, flags: c_int) -> c_int {
    let follow = flags & crate::at::AT_SYMLINK_NOFOLLOW == 0;
    // SAFETY: the caller's promise.
    unsafe {
        change_at(dirfd, path, |files, name| {
            let (owner, group) = owners(&files.metadata(name, follow)?, owner, group);
            files.set_owner(name, owner, group)
        })
    }
}

/// `fchown(fd, owner, group)`: the same, for an open descriptor.
#[no_mangle]
pub extern "C" fn fchown(fd: c_int, owner: c_uint, group: c_uint) -> c_int {
    change_fd(fd, |file| {
        let (owner, group) = owners(&file.metadata()?, owner, group);
        file.set_owner(owner, group)
    })
}
