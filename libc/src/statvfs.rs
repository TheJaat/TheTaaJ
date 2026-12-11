//! sys/statvfs.h: how big a file system is and how much room is left
//! (K227), from the file protocol's SPACE.
//!
//! The answer is the volume's that the path (or the open file) is on:
//! "/" is TaajFS's, "/mnt" the FAT volume's. A service that cannot say -
//! /tmp's files in memory, /proc, /dev - is ENOSYS, as Linux says for a
//! file system without the call; nothing is made up.
//!
//! TaajFS has no fixed table of files: an inode takes a block like
//! anything else. So f_files and f_ffree say the blocks, as btrfs does:
//! as many files as there are blocks for. f_fsid is the volume's id's
//! first eight bytes (volid-1), or 0 for a volume without one: TheTaaJ
//! has no device numbers a program could give.

use core::ffi::{c_char, c_int, c_ulong};

use taaj::files::{FileError, Space, Status, SPACE_READ_ONLY};

use crate::descriptors::{fail, reason};
use crate::errno::{EFAULT, ENOSYS};
use crate::xattr::Target;

/// sys/statvfs.h's `struct statvfs`.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Statvfs {
    pub f_bsize: c_ulong,
    pub f_frsize: c_ulong,
    pub f_blocks: c_ulong,
    pub f_bfree: c_ulong,
    pub f_bavail: c_ulong,
    pub f_files: c_ulong,
    pub f_ffree: c_ulong,
    pub f_favail: c_ulong,
    pub f_fsid: c_ulong,
    pub f_flag: c_ulong,
    pub f_namemax: c_ulong,
}

/// `ST_RDONLY`: the file system cannot be changed through this name.
pub const ST_RDONLY: c_ulong = 1;
/// `ST_NOSUID`: no program here runs as its file's owner - so on every
/// file system TheTaaJ has.
pub const ST_NOSUID: c_ulong = 2;

/// What SPACE said, as C wants it. (Checked on TheTaaJ by the files
/// boot test's statvfs.c: libc's host tests are files without `taaj`.)
fn from_space(space: &Space) -> Statvfs {
    let block = c_ulong::from(space.block_size);
    Statvfs {
        f_bsize: block,
        f_frsize: block,
        f_blocks: space.blocks,
        f_bfree: space.free,
        f_bavail: space.available,
        f_files: space.blocks,
        f_ffree: space.free,
        f_favail: space.available,
        f_fsid: space.volume_id.map_or(0, |id| c_ulong::from_le_bytes(id[..8].try_into().unwrap_or([0; 8]))),
        f_flag: ST_NOSUID | if space.flags & SPACE_READ_ONLY != 0 { ST_RDONLY } else { 0 },
        f_namemax: c_ulong::from(space.name_max),
    }
}

/// A refusal, as errno: a store that cannot say is ENOSYS.
fn refused(error: FileError) -> c_int {
    match error {
        FileError::Refused(Status::NotSupported) => ENOSYS,
        error => reason(error),
    }
}

fn answer(target: Result<Option<Target>, c_int>, out: *mut Statvfs) -> c_int {
    if out.is_null() {
        return fail(EFAULT);
    }
    let space = match target {
        Ok(Some(Target::Path { files, name })) => files.space(&name),
        Ok(Some(Target::Open(file))) => file.lock().file.space(),
        Ok(None) => return fail(crate::errno::ENOENT),
        Err(code) => return fail(code),
    };
    match space {
        // SAFETY: `out` is not null, and the caller's promise.
        Ok(space) => unsafe { out.write(from_space(&space)) },
        Err(error) => return fail(refused(error)),
    }
    0
}

/// `statvfs(path, out)`: the size and room of the file system `path` is
/// on. ENOSYS where the service cannot say.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte; `out` null or
/// a writable `struct statvfs`.
#[no_mangle]
pub unsafe extern "C" fn statvfs(path: *const c_char, out: *mut Statvfs) -> c_int {
    // SAFETY: the caller's promise, passed on.
    answer(unsafe { Target::path(path, false) }, out)
}

/// `fstatvfs(fd, out)`: as statvfs, of the file system an open file is
/// on. ENOTSUP for a descriptor that is not a file (a pipe, a socket).
///
/// # Safety
/// `out` must be null or a writable `struct statvfs`.
#[no_mangle]
pub unsafe extern "C" fn fstatvfs(fd: c_int, out: *mut Statvfs) -> c_int {
    answer(Target::fd(fd).map(Some), out)
}

