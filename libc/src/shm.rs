//! Shared memory objects by name (J59): POSIX's shm_open and
//! shm_unlink, and on the descriptor shm_open gives - ftruncate, fstat,
//! mmap and close.
//!
//! The objects are the file service's (/shm, kept in its memory only:
//! fileserver::shm): everyone who opens a name gets the same memory
//! object, so what one program writes through a MAP_SHARED mapping the
//! others see at once - nothing is copied. Here a descriptor holds the
//! name, whether it may write, and its copy of the object once it has
//! one.
//!
//! What differs from POSIX, said where it matters:
//!
//!   - an object's size is set once (its first ftruncate): the same
//!     size again is 0, another ENOTSUP - others may have it mapped;
//!   - O_TRUNC is ignored: an object made already keeps its size and
//!     its bytes;
//!   - mmap maps the object from its start (`offset` 0, EINVAL
//!     otherwise), no more than its size rounded up to a page (ENXIO),
//!     and fails with ENXIO while it has no size - POSIX would map and
//!     fault at the first touch: here a program that opened a name its
//!     maker has not sized yet asks again;
//!   - permission is the program's file service channel's: one that may
//!     change files may make, size, write and remove (EACCES if not);
//!   - a descriptor stays with the object it opened, by its id, but an
//!     object removed before anyone sized it can no longer be sized: it
//!     exists nowhere yet. Its ftruncate is then EINVAL, its mmap ENXIO,
//!     and its fstat says 0 bytes - POSIX would size it;
//!   - mode is kept as given (no umask), and never checked: the channel
//!     is the permission;
//!   - 256 names at most in all (ENFILE past them), and 64 MiB.
//!
//! **Objects with no name** (webkit-1): `shm_open(SHM_ANON, O_RDWR, mode)`
//! (FreeBSD's; close-on-exec, as POSIX says of shm_open) and
//! `memfd_create(name, flags)` (Linux's) give an object of this
//! program's own, made by the kernel when it is sized - no file service
//! is asked, so a program with no files has them. Its size is set once
//! (`ftruncate`; the object is made then, at that size, up to
//! abi::MEMORY_MAX as the program's memory allows - not the file
//! service's 64 MiB, and no name counts against its 256), mmap maps it
//! from its start, and it lives as long as a descriptor or a mapping of
//! it. `memfd_create`'s name is only checked (Linux keeps it for /proc);
//! MFD_CLOEXEC is the only flag - sealing (MFD_ALLOW_SEALING) is not
//! offered: EINVAL. As for a named object, read and write are EBADF and
//! lseek ESPIPE: it is mapped, not written. It does not leave this
//! program yet: posix_spawn does not hand it on, and descriptors do not
//! go over sockets (SCM_RIGHTS) - WebKit's use, which webkit-1 adds
//! next.

use alloc::string::String;
use core::ffi::{c_char, c_int, CStr};

use taaj::files::{shm_name_ok, SHM_CREATE, SHM_EXCLUSIVE, SHM_WRITE};
use taaj::files::{FileError, Status};
use taaj::Handle;

use crate::descriptors::{reason, shared, with, Open, Shared};
use crate::descriptors::fail;
use crate::errno::*;

const O_ACCMODE: c_int = 3;
const O_RDONLY: c_int = 0;
const O_RDWR: c_int = 2;
const O_CREAT: c_int = 0o100;
const O_EXCL: c_int = 0o200;

/// `SHM_ANON` as sys/mman.h says it: FreeBSD's `(char *)1`.
const SHM_ANON: usize = 1;
/// memfd_create's flags (Linux's numbers).
const MFD_CLOEXEC: u32 = 1;
/// The longest name memfd_create takes, as Linux: 249 bytes ("memfd:"
/// and the name fit NAME_MAX).
const MFD_NAME_MAX: usize = 249;

/// The ids of objects with no name: from the top down (below u64::MAX,
/// which is `(ino_t)-1`), so that one is never a file service's (which
/// count up from 1) - fstat's st_ino tells two apart, and two
/// descriptors of one object say one id.
static NEXT_UNNAMED: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(u64::MAX - 1);

fn unnamed_id() -> u64 {
    NEXT_UNNAMED.fetch_sub(1, core::sync::atomic::Ordering::Relaxed)
}

/// What a descriptor shm_open gave stands for, shared with its `dup`s.
pub(crate) struct ShmObject {
    /// The name in /shm, without the '/'; empty for an object with no
    /// name (SHM_ANON, memfd_create), which no file service knows.
    pub(crate) name: String,
    /// Opened O_RDWR.
    pub(crate) writes: bool,
    /// Which object of that name it opened (the file service's id): an
    /// object asked for again by name must be this one.
    pub(crate) id: u64,
    /// Its copy of the object, once it has one: closed with the last
    /// descriptor sharing this.
    pub(crate) object: Option<Handle>,
    pub(crate) size: u64,
    pub(crate) mode: u32,
}

impl Drop for ShmObject {
    fn drop(&mut self) {
        if let Some(object) = self.object {
            let _ = taaj::close(object);
        }
    }
}

/// The file service's answer as errno: a channel that may not change
/// files is a permission, not a read-only file system, here.
fn shm_reason(error: FileError) -> c_int {
    match error {
        FileError::Refused(Status::ReadOnly) => EACCES,
        error => reason(error),
    }
}

/// POSIX's name - "/name" - as /shm's: the leading '/'s taken off, then
/// one name. EINVAL for none or one with '/' inside, ENAMETOOLONG past
/// 255 bytes.
fn name_of(name: *const c_char) -> Result<String, c_int> {
    if name.is_null() {
        return Err(EINVAL);
    }
    // SAFETY: the caller's string, ending in a zero byte (checked not null).
    let name = unsafe { CStr::from_ptr(name) }.to_str().map_err(|_| EINVAL)?;
    let name = name.trim_start_matches('/');
    if name.len() > 255 {
        return Err(ENAMETOOLONG);
    }
    if !shm_name_ok(name) {
        return Err(EINVAL);
    }
    Ok(String::from(name))
}

fn files() -> Result<alloc::sync::Arc<taaj::files::Files>, c_int> {
    with(|state| state.files().cloned()).ok_or(ENOSYS)
}

/// `shm_open(name, oflag, mode)`: a descriptor for the shared memory
/// object `name`, O_RDONLY or O_RDWR, made if O_CREAT (with `mode`), and
/// not if it is there with O_EXCL (EEXIST). ENOENT without O_CREAT for
/// a name not there.
///
/// # Safety
/// `name` is null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn shm_open(name: *const c_char, oflag: c_int, mode: u32) -> c_int {
    let writes = match oflag & O_ACCMODE {
        O_RDONLY => false,
        O_RDWR => true,
        _ => return fail(EINVAL),
    };
    if name as usize == SHM_ANON {
        // FreeBSD: an object nobody else can open is only of use to
        // write - O_RDONLY is EINVAL. O_CREAT and O_EXCL change nothing;
        // close-on-exec, as POSIX and FreeBSD give shm_open's.
        return if writes { unnamed(mode, true) } else { fail(EINVAL) };
    }
    let name = match name_of(name) {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    let files = match files() {
        Ok(files) => files,
        Err(code) => return fail(code),
    };
    let mut flags = if writes { SHM_WRITE } else { 0 };
    if oflag & O_CREAT != 0 {
        flags |= SHM_CREATE;
        if oflag & O_EXCL != 0 {
            flags |= SHM_EXCLUSIVE;
        }
    }
    let opened = match files.shm_open(&name, flags, mode & 0o7777) {
        Ok(opened) => opened,
        // POSIX's ENFILE: too many shared memory objects in the system.
        Err(FileError::Refused(Status::Full)) => return fail(ENFILE),
        Err(error) => return fail(shm_reason(error)),
    };
    let open = Open::Shm(shared(ShmObject { name, writes, id: opened.id, object: opened.object, size: opened.size, mode: opened.mode }));
    with(|state| match state.free_slot() {
        // Close-on-exec, as POSIX gives shm_open's (webkit-1: it was not,
        // which meant nothing while objects never went to a child).
        Some(slot) => {
            state.table[slot] = Some(open);
            state.set_cloexec(slot, true);
            slot as c_int
        }
        // `open` dropped: its object's copy closed.
        None => fail(EMFILE),
    })
}

/// A descriptor for a new object with no name, not sized yet; EMFILE
/// with the table full.
fn unnamed(mode: u32, cloexec: bool) -> c_int {
    let open = Open::Shm(shared(ShmObject { name: String::new(), writes: true, id: unnamed_id(), object: None, size: 0, mode: mode & 0o7777 }));
    with(|state| match state.free_slot() {
        Some(slot) => {
            state.table[slot] = Some(open);
            state.set_cloexec(slot, cloexec);
            slot as c_int
        }
        None => fail(EMFILE),
    })
}

/// `memfd_create(name, flags)` (Linux's): a descriptor for a new object
/// with no name, read and written, sized by ftruncate - as
/// shm_open(SHM_ANON), but close-on-exec only with MFD_CLOEXEC. `name`
/// null is EFAULT (Linux's), over 249 bytes EINVAL; `flags` MFD_CLOEXEC
/// or none (EINVAL otherwise: no sealing, no huge pages).
///
/// # Safety
/// `name` is null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn memfd_create(name: *const c_char, flags: u32) -> c_int {
    if name.is_null() {
        return fail(EFAULT);
    }
    if flags & !MFD_CLOEXEC != 0 {
        return fail(EINVAL);
    }
    // SAFETY: the caller's string, ending in a zero byte (checked not null).
    if unsafe { CStr::from_ptr(name) }.to_bytes().len() > MFD_NAME_MAX {
        return fail(EINVAL);
    }
    unnamed(0o600, flags & MFD_CLOEXEC != 0)
}

/// `shm_unlink(name)`: the name gone; every descriptor and mapping of
/// the object keeps it.
///
/// # Safety
/// `name` is null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn shm_unlink(name: *const c_char) -> c_int {
    // SHM_ANON is no name to remove (and no string to read).
    if name as usize == SHM_ANON {
        return fail(EINVAL);
    }
    let result = name_of(name).and_then(|name| files().and_then(|files| files.shm_unlink(&name).map_err(shm_reason)));
    match result {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// The object, asked of the service again if this descriptor has none
/// yet - another program may have sized it since. ENXIO if it still has
/// no size - and if its name is gone, or now another object's (another
/// id): the one this descriptor opened was removed unsized, and never
/// will have one (the review of shm-idl-1: it took the new object).
fn object(shm: &mut ShmObject) -> Result<Handle, c_int> {
    if let Some(object) = shm.object {
        return Ok(object);
    }
    // One with no name has its object from its ftruncate only.
    if shm.name.is_empty() {
        return Err(ENXIO);
    }
    let files = files()?;
    let opened = match files.shm_open(&shm.name, if shm.writes { SHM_WRITE } else { 0 }, 0) {
        Ok(opened) => opened,
        Err(FileError::Refused(Status::NotFound)) => return Err(ENXIO),
        Err(error) => return Err(shm_reason(error)),
    };
    if opened.id != shm.id {
        if let Some(other) = opened.object {
            let _ = taaj::close(other);
        }
        return Err(ENXIO);
    }
    let object = opened.object.ok_or(ENXIO)?;
    shm.object = Some(object);
    shm.size = opened.size;
    Ok(object)
}

/// For passing.rs's `describe`: the object (this descriptor's copy, not
/// to be closed by the caller), whether the descriptor writes, and its
/// mode. EINVAL while it has no object - not sized yet, named or not:
/// there is nothing to send; the file service's reason for a named one
/// it could not give.
pub(crate) fn described(shm: &Shared<ShmObject>) -> Result<(Handle, bool, u32), c_int> {
    let mut shm = shm.lock();
    let object = object(&mut shm).map_err(|code| if code == ENXIO { EINVAL } else { code })?;
    Ok((object, shm.writes, shm.mode))
}

/// For passing.rs's `adopt`: a descriptor of a memory object that came
/// from another program, as one with no name - its own id (this
/// program's counter: the same object received twice has two), `size`
/// what the object says (whole pages), `object` the descriptor's to
/// close.
pub(crate) fn adopted(object: Handle, writes: bool, size: u64, mode: u32) -> Open {
    Open::Shm(shared(ShmObject { name: String::new(), writes, id: unnamed_id(), object: Some(object), size, mode: mode & 0o7777 }))
}

/// ftruncate on a shm_open descriptor: its size, set once.
pub(crate) fn truncate(shm: &Shared<ShmObject>, length: u64) -> c_int {
    let mut shm = shm.lock();
    if !shm.writes {
        return fail(EINVAL); // POSIX: not open for writing
    }
    if shm.object.is_some() {
        return if shm.size == length { 0 } else { fail(ENOTSUP) };
    }
    // Asking for none is asking for nothing.
    if length == 0 {
        return 0;
    }
    if shm.name.is_empty() {
        // The kernel makes it, zeroed, at once. Past the largest object
        // (abi::MEMORY_MAX) is EINVAL; past the program's memory, ENOMEM.
        return match taaj::memory_create(length) {
            Ok(object) => {
                shm.object = Some(object);
                shm.size = length;
                0
            }
            Err(taaj::Error::InvalidArgument) => fail(EINVAL),
            Err(taaj::Error::TooManyHandles) => fail(EMFILE),
            Err(_) => fail(ENOMEM),
        };
    }
    let made = files().and_then(|files| {
        files.shm_size(&shm.name, shm.id, length).map_err(|error| match error {
            // Its object was removed before anyone sized it (the name
            // gone, or another object's now): there is nothing to size.
            FileError::Refused(Status::NotFound) => EINVAL,
            error => shm_reason(error),
        })
    });
    match made {
        Ok(object) => {
            shm.object = Some(object);
            shm.size = length;
            0
        }
        Err(code) => fail(code),
    }
}

/// fstat on a shm_open descriptor: the object's size, mode bits and id
/// (its st_ino: the same for every descriptor of one object). The
/// caller holds no table lock: this may ask the service.
pub(crate) fn stat(shm: &Shared<ShmObject>) -> (u64, u32, u64) {
    let mut shm = shm.lock();
    // Sized meanwhile by another program: its size said.
    let _ = object(&mut shm);
    (shm.size, shm.mode, shm.id)
}

/// F_GETFL on a shm_open descriptor: O_RDONLY or O_RDWR.
pub(crate) fn flags(shm: &Shared<ShmObject>) -> c_int {
    if shm.lock().writes {
        O_RDWR
    } else {
        O_RDONLY
    }
}

/// `__taaj_shm_object(fd, handle, size, writable)` (for mmap.c, J59):
/// for a shm_open descriptor, a copy of its object for one mapping -
/// writable if the descriptor may write - its size, and whether it may
/// be mapped writable: 1. 0 for any other descriptor; -1 with errno
/// (ENXIO while it has no size).
///
/// # Safety
/// The three pointers are writable.
#[no_mangle]
pub unsafe extern "C" fn __taaj_shm_object(fd: c_int, handle: *mut u64, size: *mut u64, writable: *mut c_int) -> c_int {
    use taaj::rights::{READ, WRITE};
    let found = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::Shm(shm)) => Some(shm.clone()),
        _ => None,
    });
    let Some(shm) = found else { return 0 };
    let mut shm = shm.lock();
    let copy = object(&mut shm).and_then(|object| taaj::duplicate(object, READ | if shm.writes { WRITE } else { 0 }).map_err(|_| ENFILE));
    match copy {
        Ok(copy) => {
            // SAFETY: the caller's words, as the C prototype says.
            unsafe {
                *handle = copy;
                *size = shm.size;
                *writable = c_int::from(shm.writes);
            }
            1
        }
        Err(code) => fail(code),
    }
}

/// `__taaj_shm_map(handle, writable)` (for mmap.c, J59): the object
/// mapped as it is - shared, so writes go to every mapping of it. Null
/// if it fails.
#[no_mangle]
pub extern "C" fn __taaj_shm_map(handle: u64, writable: c_int) -> *mut core::ffi::c_void {
    taaj::memory_map(handle, writable != 0).map_or(core::ptr::null_mut(), |start| start.cast())
}

/// `taaj_shm_readonly(fd)` (sys/mman.h, TheTaaJ's own; webkit-1, design
/// webkit.md §10): a new descriptor of `fd`'s object that can only read
/// - its own copy of the object with READ alone (and DUPLICATE and
/// TRANSFER, to be handed on), so no program it reaches can map it
/// writable: rights only shrink. The same name and id (fstat's st_ino),
/// size and mode. Close-on-exec: it is made to be sent (WebKit's
/// `SharedMemory::createHandle(Protection::ReadOnly)`), and a program
/// started meanwhile must not get it; the lowest free number. EBADF if
/// `fd` is not open; EINVAL if it is no shared memory object, or not yet
/// sized (no object to copy) - or the file service's reason for a named
/// one it could not give; EMFILE with the table (or the handles) full.
#[no_mangle]
pub extern "C" fn taaj_shm_readonly(fd: c_int) -> c_int {
    use taaj::rights::{DUPLICATE, READ, TRANSFER};
    let found = with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::Shm(shm)) => Ok(shm.clone()),
        Some(_) => Err(EINVAL),
        None => Err(EBADF),
    });
    let shm = match found {
        Ok(shm) => shm,
        Err(code) => return fail(code),
    };
    // With only the object's own lock held: a named one not sized here
    // may ask the file service.
    let made = {
        let mut shm = shm.lock();
        object(&mut shm).map_err(|code| if code == ENXIO { EINVAL } else { code }).and_then(|object| {
            taaj::duplicate(object, READ | DUPLICATE | TRANSFER).map_err(|error| match error {
                taaj::Error::TooManyHandles => EMFILE,
                taaj::Error::OutOfMemory => ENOMEM,
                _ => EIO,
            })
        }).map(|copy| ShmObject { name: shm.name.clone(), writes: false, id: shm.id, object: Some(copy), size: shm.size, mode: shm.mode })
    };
    let open = match made {
        Ok(object) => Open::Shm(shared(object)),
        Err(code) => return fail(code),
    };
    let placed = with(|state| match state.free_slot() {
        Some(slot) => {
            state.table[slot] = Some(open);
            state.set_cloexec(slot, true);
            Ok(slot as c_int)
        }
        // Closed once the table's lock is let go.
        None => Err(open),
    });
    match placed {
        Ok(fd) => fd,
        Err(open) => {
            drop(open);
            fail(EMFILE)
        }
    }
}
