//! The file mode mask (`umask`, J122) and what the processes waited for
//! used (`times`' tms_cutime, getrusage's RUSAGE_CHILDREN): this
//! program's own, kept here, and the deciding about them - with no
//! system calls, so that it is tested on the host (`make libc-test`
//! compiles this file alone). status.rs and descriptors.rs ask it what
//! a new file's or directory's mode is to be; spawn.rs hands the mask
//! down to the programs this one starts (abi::descriptors::MASK) and
//! adds what each child used once it is waited for; descriptors.rs
//! takes a parent's mask at the start.
//!
//! Until J122's rest `umask` was a constant 022 - a mask set was
//! forgotten - and open's third argument was never read: every file was
//! made 0644, whatever was asked.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// What a program that is told no mask starts with: 022, as on Unix -
/// and what the parent leaves out when it hands down (spawn.rs).
pub const DEFAULT: u32 = 0o022;

/// The mode the file service gives a file it makes (fileserver's
/// stores, TaajFS's MODE_FILE): what is asked for need not be set again
/// when it comes to this.
pub const SERVICE_FILE: u32 = 0o644;

/// The mode it gives a directory (TaajFS's MODE_DIR).
pub const SERVICE_DIRECTORY: u32 = 0o755;

/// This program's mask: the permission bits only.
static MASK: AtomicU32 = AtomicU32::new(DEFAULT);

/// The nanoseconds of processor time the children waited for used.
static CHILDREN_NS: AtomicU64 = AtomicU64::new(0);

/// The mask now.
pub fn get() -> u32 {
    MASK.load(Ordering::Relaxed)
}

/// Sets the mask to `mask`'s permission bits; the one before.
pub fn set(mask: u32) -> u32 {
    MASK.swap(mask & 0o777, Ordering::Relaxed)
}

/// The mask to hand down to a child: None for the default, which a
/// child starts with anyway (no entry, no channel made for it alone).
pub fn handed_down(mask: u32) -> Option<u16> {
    (mask & 0o777 != DEFAULT).then_some((mask & 0o777) as u16)
}

/// The mode `asked` comes to under `mask`: the bits the mask names
/// taken away. Only the permission bits are masked (POSIX: "the file
/// permission bits"); set-user-ID, set-group-ID and sticky stay.
pub fn made(asked: u32, mask: u32) -> u32 {
    asked & 0o7777 & !(mask & 0o777)
}

/// How open makes a file (`plan`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Opened as asked, nothing more: no O_CREAT, or the mode it comes
    /// to is the service's own - one request, as before.
    AsAsked,
    /// O_CREAT|O_EXCL: if the open succeeds the file is new - its mode
    /// set to this after.
    Exclusive(u32),
    /// O_CREAT alone, with a mode the service would not give: made with
    /// O_EXCL first, so that only a file made here has its mode set (to
    /// this); there already, it is opened as asked (a second request,
    /// only then).
    ExclusiveFirst(u32),
}

/// What open is to do for `flags` (O_CREAT and O_EXCL as given),
/// `asked` (open's third argument) and the mask.
pub fn plan(create: bool, exclusive: bool, asked: u32, mask: u32) -> Plan {
    let mode = made(asked, mask);
    match (create, exclusive) {
        (false, _) => Plan::AsAsked,
        _ if mode == SERVICE_FILE => Plan::AsAsked,
        (true, true) => Plan::Exclusive(mode),
        (true, false) => Plan::ExclusiveFirst(mode),
    }
}

/// The mode to set on a directory just made with `asked` (mkdir's), or
/// None if the service's own is it.
pub fn directory(asked: u32, mask: u32) -> Option<u32> {
    let mode = made(asked, mask);
    (mode != SERVICE_DIRECTORY).then_some(mode)
}

/// A child waited for used `nanoseconds`: counted.
pub fn child_used(nanoseconds: u64) {
    let _ = CHILDREN_NS.try_update(Ordering::Relaxed, Ordering::Relaxed, |was| Some(was.saturating_add(nanoseconds)));
}

/// What the children waited for used, in all.
pub fn children_ns() -> u64 {
    CHILDREN_NS.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mask_takes_permission_bits_away() {
        assert_eq!(made(0o666, 0o022), 0o644);
        assert_eq!(made(0o666, 0o077), 0o600);
        assert_eq!(made(0o777, 0o027), 0o750);
        assert_eq!(made(0o600, 0), 0o600);
        assert_eq!(made(0o4755, 0o022), 0o4755, "set-user-ID stays");
        assert_eq!(made(0o1777, 0o7777), 0o1000, "only the permission bits are masked");
        assert_eq!(made(0o170644, 0), 0o644, "a kind's bits are no mode");
    }

    #[test]
    fn open_asks_once_unless_the_mode_is_not_the_services() {
        assert_eq!(plan(false, false, 0o600, 0o022), Plan::AsAsked, "nothing is made");
        assert_eq!(plan(false, true, 0o600, 0o077), Plan::AsAsked, "O_EXCL means nothing without O_CREAT");
        assert_eq!(plan(true, false, 0o666, 0o022), Plan::AsAsked, "the service's 0644");
        assert_eq!(plan(true, true, 0o644, 0), Plan::AsAsked);
        assert_eq!(plan(true, true, 0o600, 0o022), Plan::Exclusive(0o600));
        assert_eq!(plan(true, false, 0o666, 0o077), Plan::ExclusiveFirst(0o600));
        assert_eq!(plan(true, false, 0o666, 0), Plan::ExclusiveFirst(0o666));
        assert_eq!(plan(true, false, 0o755, 0o022), Plan::ExclusiveFirst(0o755));
    }

    #[test]
    fn a_directory_is_set_only_when_not_the_services() {
        assert_eq!(directory(0o777, 0o022), None);
        assert_eq!(directory(0o755, 0), None);
        assert_eq!(directory(0o777, 0o077), Some(0o700));
        assert_eq!(directory(0o700, 0o022), Some(0o700));
        assert_eq!(directory(0o777, 0), Some(0o777));
    }

    #[test]
    fn only_a_mask_not_the_default_goes_down() {
        assert_eq!(handed_down(0o022), None);
        assert_eq!(handed_down(0o077), Some(0o077));
        assert_eq!(handed_down(0), Some(0));
        assert_eq!(handed_down(0o7022), None, "the permission bits only");
    }

    #[test]
    fn the_mask_and_the_childrens_time_are_kept() {
        assert_eq!(get(), DEFAULT);
        assert_eq!(set(0o7077), DEFAULT);
        assert_eq!(get(), 0o077, "the permission bits only");
        assert_eq!(set(DEFAULT), 0o077);
        assert_eq!(children_ns(), 0);
        child_used(1_500);
        child_used(2_500);
        assert_eq!(children_ns(), 4_000);
        child_used(u64::MAX);
        assert_eq!(children_ns(), u64::MAX, "saturates, never wraps");
    }
}
