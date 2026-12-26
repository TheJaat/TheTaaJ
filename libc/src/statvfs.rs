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
//! first eight bytes (volid-1; four on i686, where it is a 32-bit
//! unsigned long), or 0 for a volume without one: TheTaaJ
//! has no device numbers a program could give.

use core::ffi::{c_char, c_int, c_ulong};

use taaj::files::{FileError, Space, Status, SPACE_READ_ONLY};

use crate::descriptors::{fail, reason};
use crate::errno::{EFAULT, ENOSYS};
use crate::xattr::Target;

/// sys/statvfs.h's `fsblkcnt_t` and `fsfilcnt_t`: 64 bits on every
/// machine (`unsigned long` on the 64-bit ones, `unsigned long long` on
/// i686), as SPACE's counts are.
pub type FsCount = u64;

/// sys/statvfs.h's `struct statvfs`: `unsigned long` is 32 bits on
/// i686 (ILP32), the counts 64.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Statvfs {
    pub f_bsize: c_ulong,
    pub f_frsize: c_ulong,
    pub f_blocks: FsCount,
    pub f_bfree: FsCount,
    pub f_bavail: FsCount,
    pub f_files: FsCount,
    pub f_ffree: FsCount,
    pub f_favail: FsCount,
    pub f_fsid: c_ulong,
    pub f_flag: c_ulong,
    pub f_namemax: c_ulong,
}

// sys/statvfs.h's layout (clang's for each target, k175-6b): two
// unsigned longs, six 64-bit counts, three unsigned longs - 88 bytes on
// the 64-bit machines, 68 on i686 (its counts 4-aligned), 72 on ARMv7
// and RV32 (k175-armv7-2, k175-rv32-2: their counts 8-aligned, the
// structure padded to 8).
#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    core::mem::offset_of!(Statvfs, f_blocks) == 16
        && core::mem::offset_of!(Statvfs, f_fsid) == 64
        && core::mem::size_of::<Statvfs>() == 88
);
#[cfg(target_arch = "x86")]
const _: () = assert!(
    core::mem::offset_of!(Statvfs, f_blocks) == 8
        && core::mem::offset_of!(Statvfs, f_fsid) == 56
        && core::mem::size_of::<Statvfs>() == 68
);
// RV32 and ARMv7 (k175-rv32-2): the counts 8-aligned, so 4 bytes of tail
// after the last unsigned long - 72 (clang's for riscv32 and armv7a).
#[cfg(all(target_pointer_width = "32", not(target_arch = "x86")))]
const _: () = assert!(
    core::mem::offset_of!(Statvfs, f_blocks) == 8
        && core::mem::offset_of!(Statvfs, f_fsid) == 56
        && core::mem::size_of::<Statvfs>() == 72
);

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
        f_fsid: space.volume_id.map_or(0, |id| {
            const BYTES: usize = core::mem::size_of::<c_ulong>();
            let mut first = [0; BYTES];
            first.copy_from_slice(&id[..BYTES]);
            c_ulong::from_le_bytes(first)
        }),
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

