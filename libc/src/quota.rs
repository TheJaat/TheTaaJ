//! sys/quota.h: an owner's disk quota (fstools-1), from the file
//! protocol's QUOTA_GET and QUOTA_SET - Linux's `quotactl`, its commands
//! Q_GETQUOTA and Q_SETQUOTA for user quotas.
//!
//! `special` names the file system as Linux's names its block device:
//! here any path on the volume ("/" is TaajFS's). Linux counts limits in
//! blocks of 1 KiB (QIF_DQBLKSIZE) and use in bytes; TaajFS counts blocks
//! of 4 KiB, so a limit is rounded up to whole TaajFS blocks when set.
//! TaajFS has hard limits only: the soft ones read as 0, and one set is
//! taken as the limit when no hard one is given. A volume that keeps no
//! quotas is ESRCH, as Linux says for quotas not turned on; one where
//! the service cannot keep them (memory, /dev, /proc), ENOSYS.

use core::ffi::{c_char, c_int};

use taaj::files::{FileError, Status};

use crate::descriptors::{fail, reason, text};
use crate::errno::{EFAULT, EINVAL, ENOSYS, ESRCH};

/// sys/quota.h's `struct dqblk`.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Dqblk {
    pub dqb_bhardlimit: u64,
    pub dqb_bsoftlimit: u64,
    pub dqb_curspace: u64,
    pub dqb_ihardlimit: u64,
    pub dqb_isoftlimit: u64,
    pub dqb_curinodes: u64,
    pub dqb_btime: u64,
    pub dqb_itime: u64,
    pub dqb_valid: u32,
}

pub const USRQUOTA: c_int = 0;
pub const Q_GETQUOTA: c_int = 0x800007;
pub const Q_SETQUOTA: c_int = 0x800008;
/// dqb_valid's bits: the limits in blocks and in files, and the use.
pub const QIF_BLIMITS: u32 = 1;
pub const QIF_SPACE: u32 = 2;
pub const QIF_ILIMITS: u32 = 4;
pub const QIF_INODES: u32 = 8;
pub const QIF_ALL: u32 = 0x3f;
/// Linux's unit for block limits.
const QIF_DQBLKSIZE: u64 = 1024;
/// TaajFS's block, in Linux's units.
const PER_BLOCK: u64 = taajfs_block() / QIF_DQBLKSIZE;

const fn taajfs_block() -> u64 {
    4 << 10
}

fn refused(error: FileError) -> c_int {
    match error {
        FileError::Refused(Status::NotSupported) => ESRCH,
        FileError::Refused(Status::NotPermitted) => crate::errno::EPERM,
        error => reason(error),
    }
}

/// What QUOTA_GET said, as C wants it. (Checked on TheTaaJ by
/// fstools64-test's cquota.c: libc's host tests are of files without
/// `taaj`.)
fn from_quota([block_limit, file_limit, blocks, files]: [u64; 4]) -> Dqblk {
    Dqblk {
        dqb_bhardlimit: block_limit * PER_BLOCK,
        dqb_curspace: blocks * taajfs_block(),
        dqb_ihardlimit: file_limit,
        dqb_curinodes: files,
        dqb_valid: QIF_BLIMITS | QIF_SPACE | QIF_ILIMITS | QIF_INODES,
        ..Dqblk::default()
    }
}

/// `quotactl(cmd, special, id, addr)`: Q_GETQUOTA fills `addr` (a
/// `struct dqblk`) with owner `id`'s limits and use on the volume
/// `special` is on; Q_SETQUOTA sets its limits from `addr`. Group quotas,
/// and every other command, are EINVAL; a volume without quotas, ESRCH.
///
/// # Safety
/// `special` must be null or a string ending in a zero byte; `addr` null
/// or a `struct dqblk`, writable for Q_GETQUOTA.
#[no_mangle]
pub unsafe extern "C" fn quotactl(cmd: c_int, special: *const c_char, id: c_int, addr: *mut c_char) -> c_int {
    // As unsigned, as Linux reads it: QCMD(Q_GETQUOTA, USRQUOTA) is past
    // an int's top bit, so the int C passes is negative.
    let bits = cmd as u32;
    let (command, kind) = ((bits >> 8) as c_int, (bits & 0xff) as c_int);
    if kind != USRQUOTA || id < 0 || ![Q_GETQUOTA, Q_SETQUOTA].contains(&command) {
        return fail(EINVAL);
    }
    let block = addr.cast::<Dqblk>();
    if block.is_null() {
        return fail(EFAULT);
    }
    // SAFETY: the caller's promise.
    let path = match unsafe { text(special) } {
        Ok(path) => path,
        Err(code) => return fail(code),
    };
    let Some(files) = taaj::file_service() else {
        return fail(ENOSYS);
    };
    let owner = id as u32;
    if command == Q_GETQUOTA {
        return match files.quotas(path, Some(owner)) {
            Ok(quotas) => match quotas.first() {
                Some(&(_, quota)) => {
                    // SAFETY: not null, and the caller's promise.
                    unsafe { block.write(from_quota(quota)) };
                    0
                }
                None => fail(ESRCH),
            },
            Err(error) => fail(refused(error)),
        };
    }
    // SAFETY: not null, and the caller's promise.
    let wanted = unsafe { block.read() };
    let hard_or_soft = |hard: u64, soft: u64| if hard != 0 { hard } else { soft };
    let blocks = hard_or_soft(wanted.dqb_bhardlimit, wanted.dqb_bsoftlimit).div_ceil(PER_BLOCK);
    let count = hard_or_soft(wanted.dqb_ihardlimit, wanted.dqb_isoftlimit);
    match files.set_quota(path, owner, blocks, count) {
        Ok(()) => 0,
        Err(error) => fail(refused(error)),
    }
}
