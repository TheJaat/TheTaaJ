//! Starting programs: `posix_spawn`, `posix_spawnp`, and waiting for
//! them - `waitpid`, `wait`, `wait4`.
//!
//! TheTaaJ starts a program as the shell does: this program reads the
//! file into a memory object (it has the files, init does not need
//! them) and asks init - the service "init" - to start it, handing down
//! some of its own handles: its standard output and error, and its
//! channel to the registry, so that the new program has the same names
//! as this one and no more. init gives it nothing of its own. A program
//! that was not given "init" cannot start another: EPERM.
//!
//! What the new program gets:
//!   - its arguments, `argv[1..]`, and its name `argv[0]`;
//!   - its file, as a path from the root (what it learns as its own:
//!     `__taaj_executable`);
//!   - this program's current directory;
//!   - this program's descriptors, as Unix's exec leaves them: all but
//!     those marked close-on-exec - standard output and error (and
//!     whether the output is the screen), and 3 and up (a file by its
//!     name, offset and flags; a pipe's end as a handle, both in a
//!     channel of their own, abi::startup::DESCRIPTORS, which libc's
//!     start reads into the new program's table, descriptors.rs). And
//!     this program's standard input, if it is a pipe or a file - not
//!     if it is the keyboard, which is read by whoever asked for the
//!     line: a started program gets no keyboard, and an exec's next
//!     self gets this program's (`Exec::hand_down`, J57). (Until
//!     k260-1 no standard input was handed on at all, and git's remote
//!     helper, started by `git remote-http` with the pipe git gave it,
//!     read nothing.) Bytes this program has read from it and not yet
//!     used stay here, as a stdio buffer's do on Unix;
//!   - this program's services;
//!   - this program's namespace: each directory it mounted, at the same
//!     place (J62, namespace.rs), with the descriptors;
//!   - this program's umask (J122), with them too - if it is not 022,
//!     what a program told none starts with;
//!   - the environment, `envp` (abi::init::ENVIRONMENT), which libc's
//!     start makes `environ` (lib.rs).
//!
//! File actions (`standard_for`) are done on what would be the new
//! program's descriptors, and it gets what comes out. As 0, 1 or 2, a
//! file is a stream the file service keeps (STREAM_OUT, STREAM_IN), so
//! that whatever the program writes reaches the file with nobody here
//! to copy it; as 3 and up, the file itself.
//!
//! Attributes (`check_attributes`): those that ask what a new program
//! is anyway are taken; a signal mask it cannot have is refused.
//! POSIX_SPAWN_SETPGROUP (`process_group`, k45-tty-1) starts it in a new
//! group it leads (0) or in a sibling's (that sibling's number), which
//! killpg and waitpid then name; any other group is refused. The
//! scheduling ones (POSIX_SPAWN_SETSCHEDULER and
//! POSIX_SPAWN_SETSCHEDPARAM, spawn-sched-1) are given before the
//! program's first instruction: it is started stopped
//! (abi::init::STOPPED), given its priority, then let go
//! (`give_scheduling`).
//!
//! `system` and `popen` run a command line through the same: a
//! pipeline of programs with redirections (words.rs) is started from
//! here; anything more - `;`, `&&`, `$VAR`, wildcards - is handed to
//! the shell, `/sh -c command` (sh.rs, sh_system.rs), which starts its
//! commands through the same again.
//!
//! A process ID here is this program's own number for a child, from 2
//! up, good for waitpid: TheTaaJ names a process by a handle, not by a
//! number everyone shares.

use crate::descriptors::with;
use crate::descriptors::reason;
use crate::errno::{E2BIG, EACCES, EAGAIN, EBADF, ECHILD, EINVAL, EIO, ENOENT, ENOEXEC, ENOMEM, ENOSYS, ENOTDIR, EPERM, ESRCH};

// open's flags (fcntl.h), as descriptors.rs has them.
const O_RDONLY: c_int = 0;
const O_ACCMODE: c_int = 3;
const O_CREAT: c_int = 0o100;
const O_TRUNC: c_int = 0o1000;
const O_WRONLY: c_int = 1;
const O_RDWR: c_int = 2;
const O_APPEND: c_int = 0o2000;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_uint, CStr};
use core::sync::atomic::{AtomicI32, Ordering};
use taaj::Handle;

/// `posix_spawn_file_actions_t` (spawn.h): how many actions were added,
/// and the list of them, kept on the heap (`destroy` gives it back).
#[repr(C)]
pub struct FileActions {
    actions: c_int,
    _pad: c_int,
    list: *mut Vec<Action>,
    _reserved: [c_int; 4],
}

/// One file action: what to do to the new program's descriptors, in
/// order, before it starts - as Unix does them in the child between
/// fork and exec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// `descriptor` open on `path`, with open's flags - and its mode,
    /// for a file it makes (J122: less the umask).
    Open { descriptor: c_int, path: String, flags: c_int, mode: c_uint },
    Close(c_int),
    /// Every descriptor from this one up closed
    /// (posix_spawn_file_actions_addclosefrom_np, as glibc's).
    CloseFrom(c_int),
    /// `to` a copy of `from`.
    Dup2 { from: c_int, to: c_int },
    /// The new program's whole tree is the directory `path` names
    /// (posix_spawn_file_actions_addroot_np, J63): not an action on a
    /// descriptor, but on its namespace.
    Root(String),
    /// Its current directory `path`, from the one before
    /// (posix_spawn_file_actions_addchdir, POSIX 2024; for Rust's std's
    /// Command::current_dir, J15).
    Chdir(String),
}

/// `posix_spawnattr_t` (spawn.h): its flags and what they set; 32 bytes,
/// as before they were named.
#[repr(C)]
pub struct Attributes {
    flags: c_int,
    /// POSIX_SPAWN_SETPGROUP's group.
    group: c_int,
    /// POSIX_SPAWN_SETSIGMASK's mask and POSIX_SPAWN_SETSIGDEF's set, a
    /// sigset_t (unsigned long) each, as two ints: the struct is aligned
    /// as an int.
    mask: [c_int; 2],
    defaults: [c_int; 2],
    /// POSIX_SPAWN_SETSCHEDULER's policy, and the sched_param's priority
    /// both flags use (spawn-sched-1: what were two reserved ints, so a
    /// zeroed or posix_spawnattr_init'ed one is SCHED_OTHER, 0).
    policy: c_int,
    priority: c_int,
}

// posix_spawnattr_setflags' flags (Linux's numbers, spawn.h).
const POSIX_SPAWN_RESETIDS: c_int = 0x01;
const POSIX_SPAWN_SETPGROUP: c_int = 0x02;
const POSIX_SPAWN_SETSIGDEF: c_int = 0x04;
const POSIX_SPAWN_SETSIGMASK: c_int = 0x08;
const POSIX_SPAWN_SETSCHEDPARAM: c_int = 0x10;
const POSIX_SPAWN_SETSCHEDULER: c_int = 0x20;
const POSIX_SPAWN_SETSID: c_int = 0x80;
/// Every flag posix_spawnattr_setflags takes.
const KNOWN_FLAGS: c_int = POSIX_SPAWN_RESETIDS
    | POSIX_SPAWN_SETPGROUP
    | POSIX_SPAWN_SETSIGDEF
    | POSIX_SPAWN_SETSIGMASK
    | POSIX_SPAWN_SETSCHEDPARAM
    | POSIX_SPAWN_SETSCHEDULER
    | POSIX_SPAWN_SETSID;

fn set_of(halves: [c_int; 2]) -> u64 {
    (halves[0] as u32 as u64) | ((halves[1] as u32 as u64) << 32)
}

fn halves_of(set: u64) -> [c_int; 2] {
    [set as u32 as c_int, (set >> 32) as u32 as c_int]
}

/// Whether the attributes ask only what a new program here is anyway, or
/// can be given: 0, or the error posix_spawn returns. A program starts
/// from its file with every signal at its default and none blocked, as
/// its own process group and session, as user and group 0. So
/// SETSIGDEF, SETSID and RESETIDS ask what is so; SETSIGMASK only the
/// empty mask; anything else cannot be done here. (The scheduling flags
/// are `scheduling`'s, SETPGROUP `process_group`'s.)
fn check_attributes(attributes: &Attributes) -> c_int {
    if attributes.flags & !KNOWN_FLAGS != 0 {
        return ENOSYS;
    }
    if attributes.flags & POSIX_SPAWN_SETSIGMASK != 0 && set_of(attributes.mask) != 0 {
        return ENOSYS;
    }
    0
}

/// The process groups this program's children are in (K45, k45-tty-1):
/// one entry for each child posix_spawn started - its number, its
/// group's number, and this program's handle to the kernel's group of
/// processes it was started in, with KILL (kill's and killpg's
/// authority). Every child of posix_spawn is started in a kernel group
/// (K100's) beside this program, as before: a new one of its own, or
/// with POSIX_SPAWN_SETPGROUP a sibling's. Signalled through it
/// (JOB_TERMINAL's SIGNAL), a group reaches each of its members and
/// every program they start, as POSIX's process group does.
///
/// A group's number (`group_id`): the leader's child number for
/// SETPGROUP 0 (a sibling's group then has that number); `OWN` for a
/// child in this program's own group - no flag, or SETPGROUP getpgrp() -
/// whose number is `getpgrp()`, this program's pid. Children's numbers
/// are libc's own, from CHILD_FIRST up, never a pid the kernel gives
/// (k45-tty-1's review: they were from 2, the same numbers as getpid's,
/// so a child's group could take this program's group's number).
///
/// An entry outlives its child (`child` None, waited for) while its
/// kernel group still has processes - a grandchild - and no other entry
/// holds the same group: killpg reaches the grandchild, as POSIX's group
/// lives while any process is in it (`prune`).
///
/// No group is ever looked up by number in the kernel: the handle is
/// held here. So only a group of this program's own children can be
/// joined - the "same session" POSIX asks for, by holding the group; any
/// other number is EPERM.
struct Member {
    child: Option<c_int>,
    group_id: c_int,
    group: Handle,
    /// This entry and no other (k45-tty-1's third review): a handle's
    /// number is given out again once closed, so `prune` knows the
    /// entries it judged by this, never by the handle.
    serial: u64,
}

/// The next `Member::serial`.
static MEMBER_SERIAL: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);

/// `Member::group_id` for this program's own group (`getpgrp()`).
const OWN: c_int = 0;

/// The first number a child is given (k45-tty-1's review): 2^30, above
/// any pid - the kernel's count up from 1 and would need a billion
/// processes to reach it - so that a child's number and a group's are
/// never this program's pid (getpid, getpgrp) or each other's.
pub(crate) const CHILD_FIRST: c_int = 1 << 30;

/// A lock whose holder runs no signal handler (signal-safe-1,
/// threads::QuietMutex), as CHILDREN's: waitpid, async-signal-safe,
/// reaches it (`forget_member`, `in_group`), and a SIGCHLD handler that
/// calls waitpid while its thread held it waited for itself for ever.
static GROUPS: crate::threads::QuietMutex<Vec<Member>> = crate::threads::QuietMutex::new(Vec::new());

/// The number `group_id` stands for.
fn group_number(group_id: c_int) -> c_int {
    if group_id == OWN {
        crate::system::getpgrp()
    } else {
        group_id
    }
}

/// The group a new child of posix_spawn is started in, for
/// POSIX_SPAWN_SETPGROUP if it is asked: its `group_id` (None: the child
/// leads it, its own number) and the handle, which `adopt` keeps.
/// Without the flag, or SETPGROUP getpgrp(): a new kernel group in this
/// program's own group (OWN) - Ok(None) if none could be made, as before
/// (init then puts it among the sessions). SETPGROUP 0: a new group the
/// child leads. A number of a group of this program's children: a copy
/// of it. Anything else EPERM; below 0 EINVAL.
fn process_group(attributes: Option<&Attributes>) -> Result<Option<(Option<c_int>, Handle)>, c_int> {
    let asked = attributes.filter(|a| a.flags & POSIX_SPAWN_SETPGROUP != 0).map(|a| a.group);
    match asked {
        Some(group) if group < 0 => Err(EINVAL),
        Some(0) => taaj::sched_group_create(None).map(|group| Some((None, group))).map_err(|_| EAGAIN),
        None => Ok(taaj::sched_group_create(None).ok().map(|group| (Some(OWN), group))),
        Some(group) if group == crate::system::getpgrp() => Ok(taaj::sched_group_create(None).ok().map(|group| (Some(OWN), group))),
        Some(group) if group >= CHILD_FIRST => {
            prune();
            let members = GROUPS.lock();
            match members.iter().find(|member| member.group_id == group) {
                Some(member) => {
                    let rights = abi::rights::DUPLICATE | abi::rights::TRANSFER | abi::rights::KILL;
                    taaj::duplicate(member.group, rights).map(|copy| Some((Some(group), copy))).map_err(|_| EAGAIN)
                }
                None => Err(EPERM),
            }
        }
        Some(_) => Err(EPERM),
    }
}

/// A child waited for (waitpid, waitid): its entry kept for its group
/// while the group has processes (`prune`).
fn forget_member(child: c_int) {
    for member in GROUPS.lock().iter_mut().filter(|member| member.child == Some(child)) {
        member.child = None;
    }
    prune();
}

/// The entries of children waited for whose groups are over: closed. One
/// is over when another entry holds the same group (a sibling's group,
/// still named by it), or when the kernel says no process of it is left
/// (JOB_TERMINAL's SIGNAL, signal 0). A kernel that cannot say (before
/// k45-tty-1's review): kept, as long as this program runs.
fn prune() {
    let lingering: Vec<(Handle, c_int, u64)> = {
        let members = GROUPS.lock();
        members.iter().filter(|member| member.child.is_none()).map(|member| (member.group, member.group_id, member.serial)).collect()
    };
    if lingering.is_empty() {
        return;
    }
    // Judged without the lock (the kernel is asked), so by serial: under
    // the lock again only these entries go - not another that has the
    // same handle number since (the third review).
    let mut over: Vec<u64> = Vec::new();
    for &(handle, group_id, serial) in &lingering {
        let shared = group_id != OWN && GROUPS.lock().iter().any(|other| other.group_id == group_id && other.serial != serial && !over.contains(&other.serial));
        if shared || taaj::job_terminal_count(handle) == Ok(0) {
            over.push(serial);
        }
    }
    // Only the entries this call took out are closed (k45-tty-1's second
    // review): two threads pruning at once may both find a group over,
    // and one handle must not be closed twice - the second close could
    // close a handle number given out again meanwhile.
    let removed = crate::take_out::take_out(&mut GROUPS.lock(), |member| member.child.is_none() && over.contains(&member.serial), |member| member.group);
    for handle in removed {
        let _ = taaj::close(handle);
    }
}

/// The process group of this program's child `child`, if posix_spawn
/// started it (getpgid, k45-tty-1): its group's, this program's own
/// (`getpgrp`) for a child started in no other.
pub(crate) fn group_of(child: c_int) -> Option<c_int> {
    let group_id = GROUPS.lock().iter().find(|member| member.child == Some(child)).map(|member| member.group_id)?;
    Some(group_number(group_id))
}

/// Whether waitpid(-`group`) and waitid(P_PGID, `group`) wait for
/// `child` (k45-tty-1): it is in that group - a child with no entry (one
/// popen or system started) in this program's own.
fn in_group(group: c_int, child: c_int) -> bool {
    match group_of(child) {
        Some(found) => found == group,
        None => group == crate::system::getpgrp(),
    }
}

/// killpg(group, signal) and kill(-group, signal) for the processes of
/// `group` but this program (k45-tty-1): the signal sent to every
/// program in it, through the kernel's groups (JOB_TERMINAL's SIGNAL), or
/// for signal 0 only found. For `getpgrp()`, this program's own group:
/// its children in no other group and what they started - 0 even with
/// none, signal.c then signals this program itself. Else 0, or ESRCH if
/// `group` is no group of this program's children; EINVAL for a signal
/// there is not.
#[no_mangle]
pub extern "C" fn __taaj_signal_group(group: c_int, signal: c_int) -> c_int {
    if !(0..=abi::signal::MAX as c_int).contains(&signal) {
        return EINVAL;
    }
    let own = group == crate::system::getpgrp();
    if !own && group < CHILD_FIRST {
        return ESRCH;
    }
    prune();
    let wanted = if own { OWN } else { group };
    // Copies, so the lock is not held over the calls: every entry of the
    // own group (each child's group is its own), one of another.
    let copies: Vec<Handle> = {
        let members = GROUPS.lock();
        let found = members.iter().filter(|member| member.group_id == wanted);
        let found: Vec<&Member> = if own { found.collect() } else { found.take(1).collect() };
        if found.is_empty() && !own {
            return ESRCH;
        }
        if signal == 0 {
            return 0;
        }
        let mut copies = Vec::new();
        for member in found {
            match taaj::duplicate(member.group, abi::rights::KILL) {
                Ok(copy) => copies.push(copy),
                Err(_) => {
                    // No copy (out of handles): EAGAIN, as before the
                    // review's round - nothing sent yet (k45-tty-1's
                    // second review: errors said again, not 0).
                    for copy in copies {
                        let _ = taaj::close(copy);
                    }
                    return EAGAIN;
                }
            }
        }
        copies
    };
    // A group the kernel refuses the signal to: ESRCH for one named by
    // number, as before; in this program's own group the others still go
    // and itself is signalled after (signal.c) - nothing to say there.
    let mut refused = false;
    for handle in copies {
        refused |= taaj::job_terminal_signal(handle, signal as u64).is_err();
        let _ = taaj::close(handle);
    }
    if refused && !own {
        return ESRCH;
    }
    // The own group's children with no group of their own here (popen's,
    // system's, or a start whose group could not be made): each itself.
    if own {
        let plain: Vec<Handle> = {
            let members = GROUPS.lock();
            children(|list| list.iter().filter(|&&(id, _)| !members.iter().any(|member| member.child == Some(id))).map(|&(_, handle)| handle).collect())
        };
        for handle in plain {
            let _ = taaj::signal_send(handle, signal as u64);
        }
    }
    0
}

/// The level the new program must be given before it runs, from the
/// scheduling flags (sched::spawn_level: POSIX_SPAWN_SETSCHEDULER the
/// attributes' policy and priority, POSIX_SPAWN_SETSCHEDPARAM alone the
/// attributes' priority in this process's policy - from a niced
/// SCHED_OTHER process, its nice, as Linux; spawn-sched-2), or None. EINVAL and
/// EPERM before anything is started.
fn scheduling(attributes: &Attributes) -> Result<Option<crate::sched::Level>, c_int> {
    crate::sched::spawn_level(
        attributes.flags & POSIX_SPAWN_SETSCHEDULER != 0,
        attributes.flags & POSIX_SPAWN_SETSCHEDPARAM != 0,
        attributes.policy,
        attributes.priority,
    )
}

/// The children not yet waited for: their numbers, and their processes.
/// Behind a lock, which is held only to look or change, never while
/// waiting for a child: any thread may start or wait for one. No signal
/// handler runs on the thread that holds it (signal-safe-1,
/// threads::QuietMutex): a SIGCHLD handler that calls waitpid - a shell's
/// does - while its thread was in posix_spawn's `adopt`, or in another
/// waitpid, waited for the lock its own thread held, for ever. A signal
/// that comes meanwhile is delivered as the lock is let go.
static CHILDREN: crate::threads::QuietMutex<Vec<(c_int, Handle)>> = crate::threads::QuietMutex::new(Vec::new());
static NEXT_ID: AtomicI32 = AtomicI32::new(CHILD_FIRST);

/// Children's numbers kept back from c_int's top (k45-tty-1's second
/// review): a start is refused (EAGAIN) once fewer are left, before
/// NEXT_ID could wrap to a negative number - kill(-N) names groups with
/// those - with room for the starts other threads have begun.
const IDS_KEPT: c_int = 1 << 16;

/// Whether a child can still be given a number of its own: EAGAIN if not.
fn ids_left() -> Result<(), c_int> {
    if NEXT_ID.load(Ordering::Relaxed) < c_int::MAX - IDS_KEPT {
        Ok(())
    } else {
        Err(EAGAIN)
    }
}

/// For tests only (ctty's group checks, k45-tty-1's second review): the
/// next child's number set to `next`; the number it would have had is
/// returned, to be set back. Only a program's own numbering changes.
#[no_mangle]
pub extern "C" fn __taaj_test_next_child(next: c_int) -> c_int {
    NEXT_ID.swap(next, Ordering::Relaxed)
}
/// The program images this process's starts have read (K212,
/// images-1): a program started again from an unchanged file is not
/// read again (taaj::images). Serves the process's namespace: replaced
/// (a mount, `chdir`), the images go.
static IMAGES: taaj::sync::Mutex<taaj::images::Images> = taaj::sync::Mutex::new(taaj::images::Images::new());

/// How many of this process's starts were served from a kept image
/// (images-1): for schedbench's `images` check, which must see a start
/// served so, and the start after a file's change not. TheTaaJ's own,
/// not POSIX.
#[no_mangle]
pub extern "C" fn __taaj_spawn_images_hits() -> u64 {
    IMAGES.lock().hits()
}

/// How many of this process's starts were given the file service's
/// image of the program (k212-shared-images-1), not read here: for
/// schedbench's `images`, which measures a second spawner's first start.
/// TheTaaJ's own, not POSIX.
#[no_mangle]
pub extern "C" fn __taaj_spawn_images_shared() -> u64 {
    IMAGES.lock().shared()
}

fn children<R>(f: impl FnOnce(&mut Vec<(c_int, Handle)>) -> R) -> R {
    f(&mut CHILDREN.lock())
}

/// The process handle of the child numbered `id`, not yet waited for
/// (sched.rs: setpriority and sched_setaffinity on a child).
pub(crate) fn child_process(id: c_int) -> Option<Handle> {
    children(|list| list.iter().find(|&&(other, _)| other == id).map(|&(_, handle)| handle))
}

/// `posix_spawn_file_actions_init(actions)`: no actions. 0.
///
/// # Safety
/// `actions` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_init(actions: *mut FileActions) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { actions.write(FileActions { actions: 0, _pad: 0, list: core::ptr::null_mut(), _reserved: [0; 4] }) };
    0
}

/// `posix_spawn_file_actions_destroy(actions)`: the list given back. 0.
///
/// # Safety
/// `actions` made by posix_spawn_file_actions_init.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_destroy(actions: *mut FileActions) -> c_int {
    // SAFETY: the caller's promise; `list` is null or from Box::into_raw.
    unsafe {
        if let Some(actions) = actions.as_mut() {
            if !actions.list.is_null() {
                drop(alloc::boxed::Box::from_raw(actions.list));
            }
            actions.list = core::ptr::null_mut();
            actions.actions = 0;
        }
    }
    0
}

/// Adds one action. EBADF for a descriptor that cannot be one.
///
/// # Safety
/// `actions` made by posix_spawn_file_actions_init.
unsafe fn add(actions: *mut FileActions, action: Action) -> c_int {
    // SAFETY: the caller's promise.
    let Some(actions) = (unsafe { actions.as_mut() }) else { return EINVAL };
    let bad = |fd: c_int| !(0..OPEN_MAX).contains(&fd);
    if match &action {
        Action::Open { descriptor, .. } => bad(*descriptor),
        Action::Close(fd) | Action::CloseFrom(fd) => bad(*fd),
        Action::Dup2 { from, to } => bad(*from) || bad(*to),
        Action::Root(_) | Action::Chdir(_) => false,
    } {
        return EBADF;
    }
    if actions.list.is_null() {
        actions.list = alloc::boxed::Box::into_raw(alloc::boxed::Box::new(Vec::new()));
    }
    // SAFETY: from Box::into_raw, and only this list's owner uses it.
    unsafe { (*actions.list).push(action) };
    actions.actions += 1;
    0
}

/// The descriptors a program may have (descriptors.rs's OPEN_MAX).
const OPEN_MAX: c_int = crate::descriptors::OPEN_MAX as c_int;

/// `posix_spawn_file_actions_addopen(actions, fd, path, flags, mode)`:
/// the new program's `fd` open on `path`. As 0, 1 or 2, a stream:
/// written - from the start with O_TRUNC, at the end otherwise - or
/// read, from the start (the file service's STREAM_OUT and STREAM_IN).
/// Above, the file, made ready here as open would (made, emptied) and
/// handed down by name. A file made gets `mode` less the umask, as
/// open's (J122).
///
/// # Safety
/// `actions` made by posix_spawn_file_actions_init; `path` a string.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addopen(
    actions: *mut FileActions,
    descriptor: c_int,
    path: *const c_char,
    flags: c_int,
    mode: c_int,
) -> c_int {
    if path.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise: a string.
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    // SAFETY: the caller's promise.
    unsafe { add(actions, Action::Open { descriptor, path, flags, mode: mode as c_uint }) }
}

/// `posix_spawn_file_actions_addclose(actions, fd)`: the new program
/// does not get `fd`.
///
/// # Safety
/// `actions` made by posix_spawn_file_actions_init.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addclose(actions: *mut FileActions, descriptor: c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { add(actions, Action::Close(descriptor)) }
}

/// `posix_spawn_file_actions_addclosefrom_np(actions, fd)` (glibc's,
/// and so Python's subprocess's close_fds, K264): the new program gets
/// none of the descriptors from `fd` up, but what later actions give it.
///
/// # Safety
/// `actions` made by posix_spawn_file_actions_init.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addclosefrom_np(actions: *mut FileActions, descriptor: c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { add(actions, Action::CloseFrom(descriptor)) }
}

/// `posix_spawn_file_actions_adddup2(actions, from, to)`: the new
/// program's `to` is what its `from` is - this program's, or what an
/// earlier action made it. A pipe's end given as 0, 1 or 2 is how one
/// program's output becomes another's input.
///
/// # Safety
/// `actions` made by posix_spawn_file_actions_init.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_adddup2(actions: *mut FileActions, from: c_int, to: c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { add(actions, Action::Dup2 { from, to }) }
}

/// `posix_spawn_file_actions_addroot_np(actions, path)` (spawn.h,
/// TheTaaJ's own, as glibc's addchdir_np is glibc's): the new program's
/// whole tree is the directory `path` names - "/" is that directory,
/// its current directory too - and nothing else (J63, a sandbox).
///
/// It is a sandbox because of what the program is given, not because of
/// what it is asked not to do: the directory's channel, mounted at "/"
/// (J62), and a registry of only the names `BOX_KEEPS` lists (init,
/// imaged, swap, net, jit: no file service, disk or handle on other
/// processes), so it holds no channel to any file outside that
/// directory, whatever it does - a program written without libc
/// included. The service lets no name on a directory's channel out of
/// it (".." is refused there). The directory is mounted to change, if
/// this program may change it, and to read otherwise. Its descriptors
/// it gets as any program would: what it is handed, it has - so a
/// descriptor from 3 up left without close-on-exec (a directory's
/// above all, which `openat` names files under) is a way out the
/// starter gives it; a starter that means a box closes them
/// (posix_spawn_file_actions_addclosefrom_np).
///
/// # Safety
/// `actions` made by posix_spawn_file_actions_init; `path` a string.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addroot_np(actions: *mut FileActions, path: *const c_char) -> c_int {
    if path.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise: a string.
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    // SAFETY: the caller's promise.
    unsafe { add(actions, Action::Root(path)) }
}

/// `posix_spawn_file_actions_addchdir(actions, path)` (POSIX 2024), and
/// glibc's `_np` name for it: the new program's current directory is
/// `path` - from the one before it, the last such action's or this
/// program's. A relative path to the program is from there too, as
/// POSIX says. ENOENT or ENOTDIR from posix_spawn if it is not a
/// directory.
///
/// # Safety
/// `actions` made by posix_spawn_file_actions_init; `path` a string.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addchdir(actions: *mut FileActions, path: *const c_char) -> c_int {
    if path.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise: a string.
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    // SAFETY: the caller's promise.
    unsafe { add(actions, Action::Chdir(path)) }
}

/// # Safety
/// As posix_spawn_file_actions_addchdir.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addchdir_np(actions: *mut FileActions, path: *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { posix_spawn_file_actions_addchdir(actions, path) }
}

/// The directory a Root action names, open: to change if it may be,
/// to read if not. ENOTDIR, ENOENT and the rest as open says them.
fn open_root(path: &str) -> Result<taaj::files::File, c_int> {
    use taaj::files::{open, FileError, Status};
    let files = with(|state| state.files().cloned()).ok_or(EACCES)?;
    let wanted = open::DIRECTORY | open::READ;
    match files.open(path, wanted | open::WRITE) {
        Err(FileError::Refused(Status::ReadOnly)) => files.open(path, wanted),
        opened => opened,
    }
    .map_err(reason)
}

/// `posix_spawnattr_init(attributes)`: none. 0.
///
/// # Safety
/// `attributes` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_init(attributes: *mut Attributes) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { attributes.write(Attributes { flags: 0, group: 0, mask: [0; 2], defaults: [0; 2], policy: 0, priority: 0 }) };
    0
}

/// `posix_spawnattr_setflags(attributes, flags)`: which of the attributes
/// posix_spawn is to use. EINVAL for a flag it does not know; one it
/// knows but cannot do is refused when posix_spawn is called.
///
/// # Safety
/// `attributes` made by posix_spawnattr_init.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setflags(attributes: *mut Attributes, flags: core::ffi::c_short) -> c_int {
    let flags = c_int::from(flags) & 0xffff;
    if flags & !KNOWN_FLAGS != 0 {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { (*attributes).flags = flags };
    0
}

/// # Safety
/// `attributes` made by posix_spawnattr_init; `flags` valid for writing.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getflags(attributes: *const Attributes, flags: *mut core::ffi::c_short) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { flags.write((*attributes).flags as core::ffi::c_short) };
    0
}

/// `posix_spawnattr_setpgroup(attributes, group)`: POSIX_SPAWN_SETPGROUP's
/// group (0: the child's own, what it has here).
///
/// # Safety
/// `attributes` made by posix_spawnattr_init.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setpgroup(attributes: *mut Attributes, group: c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { (*attributes).group = group };
    0
}

/// # Safety
/// `attributes` made by posix_spawnattr_init; `group` valid for writing.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getpgroup(attributes: *const Attributes, group: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { group.write((*attributes).group) };
    0
}

/// `posix_spawnattr_setsigmask(attributes, mask)`: POSIX_SPAWN_SETSIGMASK's
/// mask (only the empty one can be given: a program starts with none).
///
/// # Safety
/// `attributes` made by posix_spawnattr_init; `mask` a sigset_t.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setsigmask(attributes: *mut Attributes, mask: *const u64) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { (*attributes).mask = halves_of(mask.read_unaligned()) };
    0
}

/// # Safety
/// `attributes` made by posix_spawnattr_init; `mask` valid for writing.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getsigmask(attributes: *const Attributes, mask: *mut u64) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { mask.write_unaligned(set_of((*attributes).mask)) };
    0
}

/// `posix_spawnattr_setsigdefault(attributes, set)`: POSIX_SPAWN_SETSIGDEF's
/// signals (each at its default in a new program already).
///
/// # Safety
/// `attributes` made by posix_spawnattr_init; `set` a sigset_t.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setsigdefault(attributes: *mut Attributes, set: *const u64) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { (*attributes).defaults = halves_of(set.read_unaligned()) };
    0
}

/// # Safety
/// `attributes` made by posix_spawnattr_init; `set` valid for writing.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getsigdefault(attributes: *const Attributes, set: *mut u64) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { set.write_unaligned(set_of((*attributes).defaults)) };
    0
}

/// `posix_spawnattr_setschedpolicy(attributes, policy)`:
/// POSIX_SPAWN_SETSCHEDULER's policy - SCHED_OTHER, SCHED_FIFO or
/// SCHED_RR (those sched.rs knows), EINVAL for any other.
///
/// # Safety
/// `attributes` made by posix_spawnattr_init.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setschedpolicy(attributes: *mut Attributes, policy: c_int) -> c_int {
    if !crate::sched::policy_known(policy) {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { (*attributes).policy = policy };
    0
}

/// # Safety
/// `attributes` made by posix_spawnattr_init; `policy` valid for writing.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getschedpolicy(attributes: *const Attributes, policy: *mut c_int) -> c_int {
    // EINVAL for nowhere to write, as posix_spawnattr_getschedparam
    // (spawn-sched-2, TheJat-WSL's review of spawn-sched-1).
    if policy.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { policy.write((*attributes).policy) };
    0
}

/// `posix_spawnattr_setschedparam(attributes, param)`: the priority both
/// scheduling flags give. Any number: whether it suits the policy is
/// posix_spawn's EINVAL, as pthread_attr_setschedparam's is
/// pthread_create's (and glibc's).
///
/// # Safety
/// `attributes` made by posix_spawnattr_init; `param` a sched_param.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setschedparam(attributes: *mut Attributes, param: *const crate::sched::SchedParam) -> c_int {
    if param.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { (*attributes).priority = (*param).sched_priority };
    0
}

/// # Safety
/// `attributes` made by posix_spawnattr_init; `param` valid for writing.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getschedparam(attributes: *const Attributes, param: *mut crate::sched::SchedParam) -> c_int {
    if param.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { (*param).sched_priority = (*attributes).priority };
    0
}

/// `posix_spawnattr_destroy(attributes)`: 0.
#[no_mangle]
pub extern "C" fn posix_spawnattr_destroy(_attributes: *mut Attributes) -> c_int {
    0
}

/// `posix_spawn(pid, path, actions, attributes, argv, envp)`: starts the
/// program in the file `path` (from the current directory, unless it
/// starts with '/'). 0 and the child's number in `*pid`, or an error
/// number (not -1 and errno: posix_spawn returns it).
///
/// # Safety
/// `pid` null or valid for writing; `path` a string; `actions` and
/// `attributes` null or valid; `argv` an array of strings ending in null.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn(
    pid: *mut c_int,
    path: *const c_char,
    actions: *const FileActions,
    attributes: *const Attributes,
    argv: *const *const c_char,
    envp: *const *const c_char,
) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { spawn(pid, path, actions, attributes, argv, envp, false) }
}

/// `posix_spawnp(...)`: posix_spawn, but a name with no '/' in it is a
/// command, looked for as the shell looks for it: in PATH, or with none
/// (TheTaaJ sets none) in the root, /bin, then /system/bin - a package's
/// programs last (`search_path`, j99-system-2).
///
/// # Safety
/// As posix_spawn.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnp(
    pid: *mut c_int,
    file: *const c_char,
    actions: *const FileActions,
    attributes: *const Attributes,
    argv: *const *const c_char,
    envp: *const *const c_char,
) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { spawn(pid, file, actions, attributes, argv, envp, true) }
}

/// # Safety
/// As posix_spawn.
unsafe fn spawn(
    pid: *mut c_int,
    path: *const c_char,
    actions: *const FileActions,
    attributes: *const Attributes,
    argv: *const *const c_char,
    envp: *const *const c_char,
    command: bool,
) -> c_int {
    // SAFETY: the caller's promise: null, or made by posix_spawnattr_init.
    let attributes = unsafe { attributes.as_ref() };
    if let Some(attributes) = attributes {
        match check_attributes(attributes) {
            0 => {}
            refused => return refused,
        }
    }
    // The priority it must start with, if any: refused here (EINVAL,
    // EPERM) before anything is read or started.
    // No attributes: the caller's policy and priority, inherited
    // (k45-k253-1; POSIX's default).
    let level = match attributes.map_or_else(|| crate::sched::spawn_level(false, false, 0, 0), scheduling) {
        Err(refused) => return refused,
        Ok(level) => level,
    };
    // SAFETY: the caller's promise: null, or made by
    // posix_spawn_file_actions_init and added to.
    let actions: &[Action] = match unsafe { actions.as_ref() } {
        // SAFETY: the list the add functions made and `actions` keeps, live until `posix_spawn_file_actions_destroy`.
        Some(actions) if !actions.list.is_null() => unsafe { &*actions.list },
        _ => &[],
    };
    if path.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise: a string.
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    let mut words = Vec::new();
    if !argv.is_null() {
        let mut at = argv;
        // SAFETY: an array of strings ending in null, as promised.
        while let Some(word) = unsafe { at.read().as_ref() } {
            // SAFETY: a string of the array, which ends in a zero byte, as promised.
            words.push(unsafe { CStr::from_ptr(word) }.to_string_lossy().into_owned());
            // SAFETY: not past the null that ends the array: the entry at `at` was not it.
            at = unsafe { at.add(1) };
        }
    }
    // SAFETY: the caller's promise: null, or strings ending in null.
    let environment = unsafe { environment_of(envp) };
    // The group to start it in (k45-tty-1): this program's own, or with
    // POSIX_SPAWN_SETPGROUP a new one it leads or a sibling's - kept by
    // `adopt` for kill and killpg.
    let group = match process_group(attributes) {
        Ok(group) => group,
        Err(refused) => return refused,
    };
    let started = run(&path, &words, actions, command, &environment, level, group);
    if let (Err(_), Some((_, handle))) = (started, group) {
        let _ = taaj::close(handle);
    }
    match started {
        Ok(id) => {
            if !pid.is_null() {
                // SAFETY: the caller's promise.
                unsafe { pid.write(id) };
            }
            0
        }
        Err(code) => code,
    }
}

/// Starts the program `path` with `words` (argv, its name first) and
/// the file actions done: its number, for waitpid, or an error number.
/// (posix_spawn; system and popen start theirs through `start`.)
/// `level`: the priority (and FIFO flag) it gets before its first
/// instruction (`give_scheduling`), or None for the kernel's own:
/// DEFAULT, or its starter's nice (K190).
/// `group`: the process group to start it in and its number
/// (`process_group`), or None for a kernel group made by `start`. Kept
/// by `adopt` once it started; on an error the caller's to close.
fn run(path: &str, words: &[String], actions: &[Action], command: bool, environment: &[u8], level: Option<crate::sched::Level>, group: Option<(Option<c_int>, Handle)>) -> Result<c_int, c_int> {
    ids_left()?;
    let name = words.first().cloned().unwrap_or_else(|| String::from(path));
    // The last Root action, if any: the new program's tree.
    let root = match actions.iter().rev().find_map(|action| if let Action::Root(path) = action { Some(path) } else { None }) {
        Some(path) => Some(open_root(path)?),
        None => None,
    };
    // The Chdir actions, in order: the new program's current directory.
    let chdir: Vec<String> = actions.iter().filter_map(|action| if let Action::Chdir(path) = action { Some(path.clone()) } else { None }).collect();
    // Within a new tree (Root) a directory would be named from that
    // tree, which is not looked up here yet: not both.
    if root.is_some() && !chdir.is_empty() {
        return Err(ENOSYS);
    }
    let standard = standard_for(actions)?;
    let process = start(path, &name, words.get(1..).unwrap_or(&[]), command, standard, environment, root, &chdir, false, level, group.map(|(_, handle)| handle))?;
    Ok(adopt(process, group))
}

/// A child just started: numbered, listed for waitpid, and watched, so
/// that its end sends this program SIGCHLD (which does nothing unless
/// caught - signal.c). init started it, so it is not the kernel's idea
/// of this program's child: the kernel is asked to tell (PROCESS_NOTIFY)
/// - its SIGCHLD's si_pid this number, not the kernel's pid (sigqueue-1).
/// `group` (posix_spawn's, `process_group`): its group, entered before
/// the child is listed (k45-tty-1's review), so that no waitpid finds it
/// without its group - and none that reaps it leaves the entry behind.
pub(crate) fn adopt(process: Handle, group: Option<(Option<c_int>, Handle)>) -> c_int {
    // Never this program's own number (k45-tty-1's second review): a
    // kernel pid from 2^30 up could be one of these, and kill and getpgid
    // must never mistake a child for the program or its group.
    let me = crate::system::getpid();
    let mut id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    if id == me {
        id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    }
    let _ = taaj::process_notify_as(process, abi::signal::SIGCHLD, id as u64);
    if let Some((group_id, handle)) = group {
        let serial = MEMBER_SERIAL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        GROUPS.lock().push(Member { child: Some(id), group_id: group_id.unwrap_or(id), group: handle, serial });
    }
    children(|list| list.push((id, process)));
    id
}

extern "C" {
    /// This program's environment (libc/c/unix.c).
    static environ: *const *const c_char;
}

/// An environment - `NAME=value` strings, then null - as the words of a
/// Run request (abi::init::ENVIRONMENT): each ending in a zero byte.
/// Null is this program's own (`environ`); a string with no '=' is left
/// out.
///
/// # Safety
/// `list` null or an array of strings ending in null.
pub(crate) unsafe fn environment_of(list: *const *const c_char) -> Vec<u8> {
    // SAFETY: environ is always such an array (unix.c).
    let mut at = if list.is_null() { unsafe { environ } } else { list };
    let mut out = Vec::new();
    // SAFETY: the caller's promise, or environ's.
    while let Some(entry) = unsafe { at.read().as_ref() } {
        // SAFETY: an entry of the environment: a string ending in a zero byte.
        let entry = unsafe { CStr::from_ptr(entry) }.to_bytes();
        if entry.contains(&b'=') {
            out.extend_from_slice(entry);
            out.push(0);
        }
        // SAFETY: not past the null that ends the array: the entry at `at` was not it.
        at = unsafe { at.add(1) };
    }
    out
}

/// What a descriptor of the new program is, while the actions are done.
#[derive(Clone)]
enum Source {
    /// This program's own standard input, output or error.
    Input,
    Output,
    Error,
    /// A channel end: a pipe's, or a stream opened for the new program;
    /// `reads` for one to read from. A pipe's read end keeps its
    /// reader: bytes it took from the channel and has not handed out
    /// go to the new program first (`forwarded`).
    Channel { handle: Handle, reads: bool, reader: Option<crate::pipes::ReadEnd> },
    /// A file: its channel (with the descriptors that share it), the
    /// name it was opened by, the place, open's flags.
    File { file: crate::descriptors::SharedFile, offset: u64, flags: c_int },
    /// A socket or a shared memory object (webkit-1): handed on at 3
    /// and up as passing.rs describes it - a socket pair's end, an
    /// object sized. `asked`: an action put it there (dup2); if it
    /// cannot travel the spawn fails with why. Merely inherited, it is
    /// dropped instead, as every socket and object was before.
    Travels { open: crate::descriptors::Open, asked: bool },
}

/// One of the new program's descriptors beyond 0, 1 and 2, as it is
/// handed down (abi::descriptors): a handle of its own for a stream.
enum Given {
    /// A file: a copy of its channel, and the rest abi::descriptors's
    /// Entry::File says.
    File { handle: Handle, path: String, offset: u64, flags: c_int },
    Read(Handle),
    Write(Handle),
    /// A directory mounted in this program's namespace (J62): a copy of
    /// its channel, and where.
    Mount { handle: Handle, path: String },
    /// A socket pair's end or a shared memory object (webkit-1), as
    /// passing.rs describes it: its copy closed when this is dropped.
    Passed(crate::passing::Described),
}

/// The new program's descriptors: its standard input, output and error,
/// and the rest - handles of its own, to be handed down (closed by
/// whoever does not hand them).
pub(crate) struct Standard {
    input: Option<Handle>,
    output: Option<Handle>,
    error: Option<Handle>,
    /// Its output is this program's, and that is the screen.
    screen: bool,
    /// Its standard error is not the screen (abi::startup::ERROR_ELSEWHERE,
    /// j82-shell-1): this program's own errors, or its output (2>&1),
    /// and that was sent to a file or another program.
    error_elsewhere: bool,
    /// Its input is this program's keyboard (abi::startup::KEYBOARD): a
    /// channel to the shell, read a line at a time once asked for. Only
    /// an exec hands it on (`Exec::hand_down`, J57); never a spawn.
    keyboard: bool,
    /// Its descriptors from 3 on.
    rest: Vec<(u8, Given)>,
}

impl Standard {
    fn close(self) {
        for handle in [self.input, self.output, self.error].into_iter().flatten() {
            let _ = taaj::close(handle);
        }
        for (_, given) in self.rest {
            match given {
                Given::Read(handle) | Given::Write(handle) | Given::File { handle, .. } | Given::Mount { handle, .. } => {
                    let _ = taaj::close(handle);
                }
                // Its copy closed as it is dropped.
                Given::Passed(_) => {}
            }
        }
    }
}

/// Does the actions on what would be the new program's descriptors and
/// makes handles for them.
///
/// It starts as this program's table - every descriptor, as Unix's
/// child has them between fork and exec - except standard input when
/// that is the keyboard or this program's own input (a keyboard, a file
/// or a pipe would be read by both: the new program gets one only when
/// asked for, by an action, or when this program's 0 was redirected).
/// Descriptors marked close-on-exec are there while the actions run -
/// a dup2 from one is how a pipe this library made for itself (pipes.rs
/// `private_pipe`) reaches the program - and are dropped after. A
/// socket pair's end and a shared memory object go at 3 and up
/// (webkit-1, passing.rs). One that cannot travel - another socket, an
/// object not sized - fails the spawn with why when an action asks for
/// it, and is dropped when merely inherited; at 0, 1 or 2, EBADF when an
/// action puts one there, dropped when merely inherited.
fn standard_for(actions: &[Action]) -> Result<Standard, c_int> {
    use crate::descriptors::Open;
    use taaj::rights::{DUPLICATE, RECEIVE, SEND, TRANSFER};
    // Streams opened for the new program: ours, closed once it has its
    // copies, whatever happens.
    let mut opened: Vec<Handle> = Vec::new();
    let result = with(|state| {
        // (descriptor, what it is, dropped at the end: close-on-exec)
        let mut table: Vec<(c_int, Source, bool)> = Vec::new();
        for (fd, open) in state.table.iter().enumerate() {
            let source = match open {
                // This program's own standard input: handed on as Unix's
                // exec leaves descriptor 0 - but not a keyboard (above).
                Some(Open::Input) => (!taaj::input_is_keyboard()).then_some(Source::Input),
                Some(Open::Output) => Some(Source::Output),
                Some(Open::Error) => Some(Source::Error),
                Some(Open::PipeRead(end)) => Some(Source::Channel { handle: end.channel.0, reads: true, reader: Some(end.clone()) }),
                Some(Open::PipeWrite(end)) => Some(Source::Channel { handle: end.channel.0, reads: false, reader: None }),
                Some(Open::File(shared)) => {
                    let (offset, flags) = {
                        let file = shared.lock();
                        (file.offset, file.flags)
                    };
                    Some(Source::File { file: shared.clone(), offset, flags })
                }
                // A socket or a shared memory object: at 3 and up, if
                // it can travel (webkit-1, passing.rs).
                Some(open @ (Open::Socket(_) | Open::Shm(_))) => Some(Source::Travels { open: open.clone(), asked: false }),
                // The keyboard is not handed down, as standard input
                // is not when it is the keyboard (above): a child has
                // its own way to the keyboard and the screen. Nor a
                // window's channel (taaj_window_fd): the window is this
                // program's.
                Some(Open::Terminal | Open::Watch(_)) | None => None,
            };
            if let Some(source) = source {
                table.push((fd as c_int, source, state.is_cloexec(fd)));
            }
        }
        let set = |table: &mut Vec<(c_int, Source, bool)>, fd: c_int, source: Option<Source>| {
            table.retain(|(n, _, _)| *n != fd);
            if let Some(source) = source {
                table.push((fd, source, false));
            }
        };
        for action in actions {
            match action {
                // The namespace's and the directory's, done by `run`.
                Action::Root(_) | Action::Chdir(_) => {}
                Action::Close(fd) => set(&mut table, *fd, None),
                Action::CloseFrom(fd) => table.retain(|(n, _, _)| n < fd),
                Action::Dup2 { from, to } => {
                    let source = table.iter().find(|(n, _, _)| n == from).map(|(_, source, _)| source.clone());
                    // This program's own input, which the table leaves
                    // out: given when asked for by number.
                    let source = match source {
                        // A socket or an object is not handed on at 0, 1
                        // or 2: asked for there, EBADF, as before it
                        // could travel at all.
                        Some(Source::Travels { .. }) if (0..=2).contains(to) => return Err(EBADF),
                        Some(Source::Travels { open, .. }) => Source::Travels { open, asked: true },
                        Some(source) => source,
                        None if *from == 0 && matches!(state.table.first(), Some(Some(Open::Input))) => Source::Input,
                        None => return Err(EBADF),
                    };
                    set(&mut table, *to, Some(source));
                }
                Action::Open { descriptor, path, flags, mode } if *descriptor > 2 => {
                    // Beyond 0, 1 and 2 a file stays a file: opened here,
                    // as open would, and its channel handed down.
                    let files = state.files().ok_or(EACCES)?;
                    let flags = flags & !crate::pipes::O_CLOEXEC;
                    // As open: O_NOFOLLOW to the service with the rest
                    // (k264-3: it was not looked at here), and the path
                    // it was opened at, links followed, for its fstat.
                    // Made with its mode less the umask, as open (J122).
                    let open_as = |flags: c_int| crate::descriptors::open_reaching(files, path, crate::descriptors::open_flags(flags));
                    let (file, reached) = crate::descriptors::open_making(flags, *mode, open_as).map_err(reason)?;
                    let from_root = alloc::format!("/{reached}");
                    let file = crate::descriptors::shared(crate::descriptors::File::new(file, from_root, 0, flags));
                    set(&mut table, *descriptor, Some(Source::File { file, offset: 0, flags }));
                }
                Action::Open { descriptor, path, flags, mode } => {
                    let files = state.files().ok_or(EACCES)?;
                    // A file this makes gets its mode less the umask, as
                    // open's (J122) - set by its name once the stream is
                    // made, if it was not there before: a stream has no
                    // EXCLUSIVE to tell (`mask::plan` with no O_EXCL).
                    let made_mode = match crate::mask::plan(flags & O_CREAT != 0, false, *mode, crate::mask::get()) {
                        crate::mask::Plan::ExclusiveFirst(mode) if files.stat(path).is_err() => Some(mode),
                        _ => None,
                    };
                    // A stream goes one way: a file opened to read and
                    // write is read as standard input, written as the
                    // others.
                    let reads = match flags & O_ACCMODE {
                        O_RDONLY => true,
                        O_RDWR => *descriptor == 0,
                        _ => false,
                    };
                    // O_NOFOLLOW (k264-3): a stream has no such flag in
                    // the file protocol (STREAM_IN, STREAM_OUT), so the
                    // name is looked at first: a link put there between
                    // the look and the stream is followed - only here.
                    if flags & crate::descriptors::O_NOFOLLOW != 0 && matches!(files.lstat(path), Ok((taaj::files::Kind::Symlink, _))) {
                        return Err(crate::errno::ELOOP);
                    }
                    let stream = if reads {
                        // O_CREAT: the file made only once the stream is
                        // known to be served - a store that serves none
                        // (smbfs, smb-1) refuses with the file untouched.
                        match files.stream_in(path) {
                            Err(taaj::files::FileError::Refused(taaj::files::Status::NotFound)) if flags & O_CREAT != 0 => {
                                files.append(path, &[]).map_err(reason)?;
                                files.stream_in(path)
                            }
                            other => other,
                        }
                    } else {
                        if flags & O_CREAT == 0 {
                            files.stat(path).map_err(reason)?;
                        }
                        files.stream_out(path, flags & O_TRUNC == 0)
                    };
                    let stream = stream.map_err(reason)?;
                    if let Some(mode) = made_mode {
                        let _ = files.set_mode(path, mode);
                    }
                    opened.push(stream);
                    set(&mut table, *descriptor, Some(Source::Channel { handle: stream, reads, reader: None }));
                }
            }
        }
        table.retain(|(fd, _, dropped)| !dropped && (0..OPEN_MAX).contains(fd));
        // A file as 0, 1 or 2 must be a stream: written to its end, or
        // read from where the descriptor had got to.
        let mut streams = Vec::new();
        for (fd, source, dropped) in &mut table {
            if let (0..=2, Source::File { file, offset, flags }) = (*fd, &*source) {
                // Which way, as for an Open action above: a file opened
                // to read and write is read as standard input, written
                // as the others. (spawn-stdin-1: an O_RDWR file - Python's
                // stdin=DEVNULL, its TemporaryFile - was made an output
                // stream as 0, which init could not give as an input:
                // the start failed, EIO.)
                let reads = match flags & O_ACCMODE {
                    O_RDONLY => true,
                    O_RDWR => *fd == 0,
                    _ => false,
                };
                // The wrong way round - a file only written as standard
                // input, one only read as standard output - is not handed
                // down (`wrong_way`): no stream opened for it.
                if wrong_way(*fd, reads) {
                    *dropped = true;
                    continue;
                }
                // The file's lock let go before `source` is replaced.
                let stream = {
                    let file = file.lock();
                    if reads { file.file.stream_in_from(*offset) } else { file.file.stream_out() }
                };
                let stream = stream.map_err(reason)?;
                streams.push(stream);
                *source = Source::Channel { handle: stream, reads, reader: None };
            }
        }
        opened.extend(streams);
        table.retain(|(_, _, dropped)| !dropped);
        Ok(table)
    });
    let made = result.and_then(|table| {
        let find = |fd: c_int| table.iter().find(|(n, _, _)| *n == fd).map(|(_, source, _)| source.clone());
        let screen = matches!(find(1), Some(Source::Output)) && taaj::output_is_screen();
        // A handle of the new program's own for what `source` is.
        let copy = |fd: c_int, source: &Source| -> Result<Option<(Handle, bool)>, c_int> {
            // This program's keyboard is never handed on from here, even
            // when an action asks for descriptor 0 by number: a copy
            // would go without abi::startup::KEYBOARD, so the program
            // would wait for lines the shell sends only when asked
            // (stream::WANT) - for ever. An exec hands it on itself,
            // with the flag (`Exec::hand_down`). (Before j57-7 init's
            // keyboard could not be copied at all, which hid this.)
            if matches!(source, Source::Input) && taaj::input_is_keyboard() {
                return Ok(None);
            }
            let (handle, reads) = match source {
                // This program's own input, begun and not read whole: its
                // held bytes first, as for a pipe below (git-ssh-1: sshd's
                // `git receive-pack` and its `unpack-objects`).
                Source::Input if fd == 0 => match crate::descriptors::take_input_held() {
                    Some((held, channel)) => {
                        return forwarded(held, channel, None).map(|handle| Some((handle, true))).map_err(|_| EPERM);
                    }
                    None => (taaj::stdin(), true),
                },
                Source::Input => (taaj::stdin(), true),
                Source::Output => (taaj::stdout(), false),
                Source::Error => (taaj::stderr(), false),
                // Only as standard input: the hand-off of a stream this
                // program has begun to read. An end merely inherited (3
                // and up) is still this program's to read - git's own
                // sideband pipe is, while its unpack-objects runs - and
                // a forwarder would take it away.
                Source::Channel { reader: Some(reader), .. } if fd == 0 && reader.has_held() => {
                    let held = reader.take_held();
                    return forwarded(held, reader.channel.0, Some(reader.clone())).map(|handle| Some((handle, true))).map_err(|_| EPERM);
                }
                Source::Channel { handle, reads, .. } => (Some(*handle), *reads),
                Source::File { .. } | Source::Travels { .. } => return Ok(None),
            };
            // A standard handle this program was not given: the new one
            // does not get it either. One that cannot be handed on (a
            // keyboard: typed lines go to whoever asked) is refused.
            let Some(handle) = handle else { return Ok(None) };
            let rights = if reads { RECEIVE } else { SEND };
            match taaj::duplicate(handle, rights | DUPLICATE | TRANSFER) {
                Ok(copy) => Ok(Some((copy, reads))),
                // Standard input handed on only because it is there: if
                // it cannot be, the new program starts without it, as
                // before k260-1, rather than not at all.
                Err(_) if matches!(source, Source::Input) => Ok(None),
                Err(_) => Err(EPERM),
            }
        };
        let mut standard = Standard { input: None, output: None, error: None, screen, error_elsewhere: false, keyboard: false, rest: Vec::new() };
        for (fd, source, _) in &table {
            let made = match copy(*fd, source) {
                Ok(made) => made,
                Err(code) => {
                    standard.close();
                    return Err(code);
                }
            };
            match (*fd, made, source) {
                // A pipe's write end as standard input, this program's
                // input as standard output, and the like: not handed
                // down (`wrong_way`).
                (fd @ (0 | 1), Some((handle, reads)), _) if wrong_way(fd, reads) => {
                    let _ = taaj::close(handle);
                }
                (0, made, _) => standard.input = made.map(|(handle, _)| handle),
                (1, made, _) => standard.output = made.map(|(handle, _)| handle),
                // Standard error: this program's own (the screen), or its
                // stdout (2>&1), as the new program's stderr, as before. A pipe or a file goes
                // as descriptor 2 in the descriptors channel, as 3 and up
                // do: the taaj crate's stderr is the screen only, so a
                // pipe given there would never be written as a stream
                // (K261: cargo reads rustc's warnings from a pipe). So
                // does this program's input as 2 (2<&0), a handle to read
                // (spawn-stdin-1: as stderr init could not give it, EIO).
                (2, made, Source::Error | Source::Output) => {
                    standard.error = made.map(|(handle, _)| handle);
                    standard.error_elsewhere =
                        if matches!(source, Source::Error) { !taaj::error_is_screen() } else { !taaj::output_is_screen() };
                }
                (2, Some((handle, reads)), _) => {
                    standard.rest.push((2, if reads { Given::Read(handle) } else { Given::Write(handle) }))
                }
                (fd, Some((handle, reads)), _) => {
                    standard.rest.push((fd as u8, if reads { Given::Read(handle) } else { Given::Write(handle) }))
                }
                (fd, None, Source::File { file, offset, flags }) => {
                    let file = file.lock();
                    match file.file.share() {
                        Ok(handle) => standard.rest.push((fd as u8, Given::File { handle, path: file.path.clone(), offset: *offset, flags: *flags })),
                        Err(_) => {
                            standard.close();
                            return Err(crate::errno::EMFILE);
                        }
                    }
                }
                // Described here, with no lock of the table held (a
                // socket's or an object's own lock is taken). Asked for
                // by an action and refused: the spawn fails with why
                // (EOPNOTSUPP, EINVAL, the file service's reason for a
                // named object), never half done. Merely inherited, it
                // is dropped, as every socket and object was before -
                // unless this library ran out of handles or memory
                // making the copy, which fails the spawn as for a file.
                (fd @ 3.., None, Source::Travels { open, asked }) => match crate::passing::describe(open) {
                    Ok(described) => standard.rest.push((fd as u8, Given::Passed(described))),
                    Err(code) if !*asked && code != crate::errno::EMFILE && code != ENOMEM => {}
                    Err(code) => {
                        standard.close();
                        return Err(code);
                    }
                },
                (_, None, _) => {}
            }
        }
        Ok(standard)
    });
    for handle in opened {
        let _ = taaj::close(handle);
    }
    made
}

/// Whether a stream as the new program's descriptor `fd` goes the wrong
/// way: standard input one only to write (a pipe's write end, a file
/// opened O_WRONLY), standard output one only to read. init hands the
/// standard handles on with the rights their place needs (RECEIVE for
/// the input, SEND for the output: init.rs's `serve_request`), which a
/// handle the other way has not - the kernel refuses the start, and
/// posix_spawn said EIO. Unix starts the child, whose read or write
/// there fails (EBADF); here the child starts without it - its input at
/// end of file, its output nowhere. Descriptor 2 and up carry either
/// (the descriptors channel's Read and Write).
fn wrong_way(fd: c_int, reads: bool) -> bool {
    match fd {
        0 => !reads,
        1 => reads,
        _ => false,
    }
}

/// A pipe's read end for a new program's standard input when this
/// program has already taken bytes from its channel and not handed
/// them out: a channel message is taken whole, so `read(fd, buf, 12)`
/// of a 16 KiB message keeps the rest here, where a Unix pipe would
/// have left it in the pipe for whoever reads next. (git's fetch reads a pack's 12-byte
/// header and starts `git unpack-objects` on the same pipe for the
/// rest: K260 found it, "early EOF".) The new program gets a pipe of
/// its own, and a thread here writes into it the bytes held, then
/// everything that comes on the old channel, until it ends - so this
/// program must outlive the reading, as one that waits for its child
/// does. Only then: an end with nothing held is handed on itself.
///
/// The same for this program's own standard input (git-ssh-1), whose
/// bytes taaj::Input holds as a pipe's Reader does: `held` and the
/// channel they came from; `end`, a pipe's read end, kept open by the
/// thread until it is done (standard input is open for the program's
/// life).
fn forwarded(held: Vec<u8>, channel: Handle, end: Option<crate::pipes::ReadEnd>) -> Result<Handle, taaj::Error> {
    let (tx, rx) = taaj::channel_create()?;
    let work = move || {
        let _end = end;
        let mut ok = held.is_empty() || taaj::write_to_stream(tx, &held).is_ok();
        // On the heap: write_to_stream has a message's room on the stack
        // too (the first try's 32 KiB stack overflowed).
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        while ok {
            match taaj::receive(channel, &mut message, &mut []) {
                Ok((length, _)) if length > 1 && message[0] == abi::stream::DATA => {
                    ok = taaj::write_to_stream(tx, &message[1..length]).is_ok();
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let _ = taaj::close(tx);
    };
    match taaj::thread::spawn_with(128 * 1024, work) {
        // Not joined: it ends with the stream, and holds nothing else.
        Ok(thread) => {
            core::mem::forget(thread);
            Ok(rx)
        }
        Err(error) => {
            let _ = taaj::close(rx);
            Err(error)
        }
    }
}

/// The new program's descriptors beyond 0, 1 and 2 as a channel to hand
/// down (abi::startup::DESCRIPTORS), the handles in its messages; the
/// far end closed, so that the program reads them all and does not
/// wait. None if there are none. The handles in `rest` go with the
/// messages, or are closed.
///
/// The channel holds CHANNEL_QUEUE_MAX (32) messages, all sent before
/// the program starts - an exec or a program started stopped has no one
/// to send later. So (webkit-1) the umask goes first, alone (no handle),
/// then the mounts in the order they were made and the descriptors,
/// each alone while they fit (`abi::descriptors::Plan`) and the overflow
/// in BATCH messages of up to 8: 256 entries in all, mounts included
/// (OPEN_MAX), or 248 with a umask sent. A child whose
/// library is from before BATCH reads the singles and stops at the
/// first batch, losing only the overflow - which failed the spawn with
/// EMFILE before. More than fits: EMFILE, and nothing sent.
fn descriptors_channel(rest: Vec<(u8, Given)>, mounts: Vec<(String, Handle)>, mask: Option<u16>) -> Result<Option<Handle>, c_int> {
    use abi::descriptors::{Batch, Entry, Plan};
    if rest.is_empty() && mounts.is_empty() && mask.is_none() {
        return Ok(None);
    }
    // The mounts first, in the order they were made (a later one at the
    // same place, or deeper, is seen over an earlier one): the namespace
    // (J62, namespace.rs).
    let handle_of = |given: &Given| match given {
        Given::File { handle, .. } | Given::Read(handle) | Given::Write(handle) | Given::Mount { handle, .. } => *handle,
        Given::Passed(described) => described.handle.handle(),
    };
    let sound = |descriptor: u8, given: &Given| -> bool {
        match given {
            Given::File { path, .. } => Entry::File { descriptor, flags: 0, offset: 0, path }.is_sound(),
            Given::Mount { path, .. } => Entry::Mount { path }.is_sound(),
            Given::Passed(described) => described.entry(descriptor).is_sound(),
            Given::Read(_) | Given::Write(_) => true,
        }
    };
    // What the child would drop, dropped here, its handle closed: a file
    // opened by no path of this program's (a chosen file's "chooser:")
    // goes in no batch, and alone it would be refused there anyway.
    let mut givens: Vec<(u8, Given)> = Vec::new();
    for (descriptor, given) in mounts.into_iter().map(|(path, handle)| (0u8, Given::Mount { handle, path })).chain(rest) {
        if sound(descriptor, &given) {
            givens.push((descriptor, given));
        } else if !matches!(given, Given::Passed(_)) {
            let _ = taaj::close(handle_of(&given));
        }
    }
    let mut sent = alloc::vec![false; givens.len()];
    let result = (|| {
        let entries: Vec<Entry<'_>> = givens
            .iter()
            .map(|(descriptor, given)| match given {
                Given::File { path, offset, flags, .. } => Entry::File { descriptor: *descriptor, flags: *flags, offset: *offset, path },
                Given::Read(_) => Entry::Read { descriptor: *descriptor },
                Given::Write(_) => Entry::Write { descriptor: *descriptor },
                Given::Mount { path, .. } => Entry::Mount { path },
                Given::Passed(described) => described.entry(*descriptor),
            })
            .collect();
        let room = abi::CHANNEL_QUEUE_MAX - usize::from(mask.is_some());
        let plan = Plan::new(&entries, room).ok_or(crate::errno::EMFILE)?;
        let (tx, rx) = taaj::channel_create().map_err(|_| ENOMEM)?;
        let filled = (|| {
            let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
            // The umask (J122), first, if it is not the default the
            // child starts with anyway (`mask::handed_down`).
            if let Some(mask) = mask {
                let length = Entry::Mask { mask }.encode(&mut message).ok_or(crate::errno::EMFILE)?;
                taaj::send(tx, &message[..length], &[]).map_err(|_| crate::errno::EMFILE)?;
            }
            for at in 0..plan.singles {
                let length = entries[at].encode(&mut message).ok_or(crate::errno::EMFILE)?;
                taaj::send(tx, &message[..length], &[handle_of(&givens[at].1)]).map_err(|_| crate::errno::EMFILE)?;
                sent[at] = true;
            }
            for batch in plan.batches() {
                let length = Batch::encode(&entries[batch.clone()], &mut message).ok_or(crate::errno::EMFILE)?;
                let handles: Vec<Handle> = givens[batch.clone()].iter().map(|(_, given)| handle_of(given)).collect();
                taaj::send(tx, &message[..length], &handles).map_err(|_| crate::errno::EMFILE)?;
                sent[batch].fill(true);
            }
            Ok(())
        })();
        let _ = taaj::close(tx);
        match filled {
            Ok(()) => Ok(rx),
            // The child never gets the channel: what was sent is closed
            // with it.
            Err(code) => {
                let _ = taaj::close(rx);
                Err(code)
            }
        }
    })();
    // Every handle sent went with its message; the rest are closed.
    for ((_, given), sent) in givens.into_iter().zip(sent) {
        match given {
            Given::Passed(described) if sent => {
                described.handle.release();
            }
            // Its copy closed as it is dropped.
            Given::Passed(_) => {}
            _ if sent => {}
            given => {
                let _ = taaj::close(handle_of(&given));
            }
        }
    }
    result.map(Some)
}

/// Reads the program and asks init to start it: the new process, or an
/// error number.
fn start(
    path: &str,
    name: &str,
    arguments: &[String],
    command: bool,
    standard: Standard,
    environment: &[u8],
    root: Option<taaj::files::File>,
    chdir: &[String],
    exec: bool,
    level: Option<crate::sched::Level>,
    group: Option<Handle>,
) -> Result<Handle, c_int> {
    // The file, as a path from the root ("" is the root): a command is
    // looked for in the search path (`search_path`); anything else - "."
    // and ".." too, which must not become /bin/.. - is a path from here.
    let search = command && crate::command::searched(path);
    // K212 step 2: with TAAJ_SPAWN_TIMES=1 in the new program's
    // environment (as init looks for it too), each step of a start is
    // timed and said on stderr. Off otherwise: one look through the
    // environment per start.
    let mut times = Times::new(environment);
    let directories = if search { search_path() } else { Vec::new() };
    let mut unsigned = None;
    let found = with(|state| {
        let namespace = state.files().ok_or(ENOENT)?;
        IMAGES.lock().serve(namespace);
        let here: &taaj::files::Files = namespace;
        // The new program's current directory (posix_spawn_file_actions_
        // addchdir): each from the one before, each a directory; the
        // program's own path is from there too, as POSIX says.
        let moved;
        let files = if chdir.is_empty() {
            here
        } else {
            let mut at = here.moved_to("");
            for path in chdir {
                match at.stat(path) {
                    Ok((taaj::files::Kind::Directory, _)) => at = at.moved_to(path),
                    Ok(_) => return Err(ENOTDIR),
                    Err(error) => return Err(crate::descriptors::reason(error)),
                }
            }
            moved = at;
            &moved
        };
        let file = if search {
            // The first directory that has it (a file); if none does, the
            // error the first gives.
            let candidates: Vec<String> = crate::command::candidates(path, &directories).iter().map(|candidate| files.resolve(candidate)).collect();
            let at = crate::command::first_file(&candidates, |file| matches!(files.stat(&alloc::format!("/{file}")), Ok((taaj::files::Kind::File, _))));
            candidates.get(at.unwrap_or(0)).cloned().ok_or(ENOENT)?
        } else {
            files.resolve(path)
        };
        times.mark(0);
        // `file` is from the root; the calls below take a path from the
        // current directory, so it goes to them as one from the root.
        let from_root = alloc::format!("/{file}");
        // Sealed, read-only for good (J58), and kept for the next start
        // of the same unchanged file (images-1): then not read again. The
        // size, the object, the read and the seal are one step now, timed
        // as the read (the times' other three columns are 0).
        times.mark(1);
        times.mark(2);
        // TAAJ_SPAWN_SHARED=0 in the new program's environment (as
        // TAAJ_SPAWN_TIMES): the file service's image not asked for -
        // to measure a start without it (k212-shared-images-1).
        let shared = !environment.split(|&byte| byte == 0).any(|entry| entry == b"TAAJ_SPAWN_SHARED=0");
        // A package's program (J99, j99-system-2): given only what its
        // package's manifest grants, if its bytes are the ones its package
        // signed - the shell's check (`taaj::signed::package_with`: it
        // seals the image and hashes it, so the bytes checked are the
        // bytes that run). Without this a program in /system got every
        // name its starter had, and its bytes were never compared with
        // anything signed. Anything not in /system is as before: its
        // starter's names (Unix's way - a program's children act for it).
        //
        // /system's word is asked first (spawn-fast-1): the SHA-256 the
        // package signs for the file now. An image this program read,
        // sealed and found to hash to that same SHA-256 at an earlier
        // start, made at this priority, is handed out again - its bytes
        // are those (sealed, J58), so neither the read nor the hash is
        // done again: 1.1 ms of bench-1's 1.7 ms start. Otherwise the
        // file is read and checked as before, and the image kept if the
        // check passed.
        let granted = taaj::signed::grants_of(files, &file);
        let digest = match &granted {
            Some(Ok((digest, _))) => Some(*digest),
            _ => None,
        };
        let priority = digest.and_then(|_| taaj::images::priority());
        let kept = digest.and_then(|digest| IMAGES.lock().signed_lookup(&from_root, &digest, priority));
        let image = match kept {
            Some((memory, size)) => Ok((memory, size, None)),
            None => taaj::images::image_from(&IMAGES, files, &from_root, shared).map(|(memory, size, theirs)| (memory, size, Some(theirs))),
        };
        times.mark(3);
        times.mark(4);
        match image {
            Ok((memory, size, read)) => {
                let packaged = match (read, granted) {
                    // Kept as checked, under the SHA-256 just said: only
                    // its manifest's names are read.
                    (None, Some(Ok((_, text)))) => taaj::signed::package_names(&text),
                    (read, granted) => {
                        let packaged = taaj::signed::package_with(granted, memory, size);
                        // Checked, read here (never the file service's
                        // image: images.rs's "Not kept here"), and made at
                        // the priority asked before the read - known.
                        if let (taaj::signed::Packaged::Signed(_) | taaj::signed::Packaged::Published(..), Some(false), Some(digest)) = (&packaged, read, digest) {
                            if taaj::images::priority() == priority {
                                let room = taaj::memory_limit(0).saturating_sub(taaj::memory_used());
                                IMAGES.lock().signed_keep(&from_root, digest, size, priority, memory, room);
                            }
                        }
                        packaged
                    }
                };
                let grants = match packaged {
                    taaj::signed::Packaged::NotPackage => None,
                    taaj::signed::Packaged::Signed(uses) => Some(uses),
                    // A publisher's (publishers-1): cut by this process's
                    // session, as the shell cuts it.
                    taaj::signed::Packaged::Published(uses, _) => Some(taaj::signed::published_names(files, &uses, false)),
                    // Said once `with` has let go (`complain` writes
                    // through the same state).
                    taaj::signed::Packaged::Unsigned(why) => {
                        unsigned = Some(why);
                        Some(Vec::new())
                    }
                };
                Ok((file, String::from(files.directory()), memory, size, grants))
            }
            Err(taaj::images::ImageError::Stat(_) | taaj::images::ImageError::NotFile) => Err(ENOENT),
            Err(taaj::images::ImageError::Size(_)) => Err(ENOEXEC),
            Err(taaj::images::ImageError::Memory) => Err(ENOMEM),
            Err(taaj::images::ImageError::Read(_)) => Err(EIO),
        }
    });
    // As the shell says it (j99-system-2): the program still starts,
    // with no names - why, on this program's standard error.
    if let Some(why) = unsigned {
        complain(&alloc::format!("{name}: not signed ({why}): started with no names\n"));
    }
    match found {
        // In its own tree, it starts at its root.
        Ok((file, directory, memory, size, grants)) => {
            let directory = if root.is_some() { String::new() } else { directory };
            // k261-cargo-2: this program's names, asked of the registry
            // at every start - never kept from an earlier answer - and an
            // error refuses the start: what it starts must never be
            // handed a copy of a namespace that holds a withheld name
            // (`imaged::withheld`). A program in a tree of its own lists
            // them itself (`sandbox_registry`).
            let listed = match root {
                Some(_) => Vec::new(),
                None => match taaj::services().ok_or(EPERM).and_then(|services| services.list().map_err(|_| EPERM)) {
                    Ok(listed) => listed,
                    Err(code) => {
                        let _ = taaj::close(memory);
                        standard.close();
                        return Err(code);
                    }
                },
            };
            // k261-cargo-2, second review: a start of the system's rustc
            // asks init for build-code (abi::init::CARRY_CODE), and init
            // decides - on the very object it starts, so it is handed the
            // sealed file, never an image: init checks it and has imaged
            // prepare it. Not for an exec, nor in a tree of its own; only
            // by a program holding carried.build-code, and never started
            // stopped for a scheduling level (init refuses it: the
            // process handle would come back with DEBUG) - the third
            // review.
            let carry = root.is_none() && !exec && level.is_none() && crate::imaged::asks_on_carried(&listed, &file);
            // K216: a program linked against shared libraries is started
            // from the image imaged prepares; a static one asks nothing.
            let image = match carry {
                true => Ok(memory),
                false => prepared(&file, memory, size),
            };
            let image = match image {
                Ok(image) => image,
                Err(code) => {
                    let _ = taaj::close(memory);
                    standard.close();
                    return Err(code);
                }
            };
            times.mark(5);
            let asked = ask_init(&file, &directory, image, size, name, arguments, standard, environment, root.as_ref(), grants.as_deref(), exec, level.is_some(), group, &listed, carry);
            // Started stopped (ask_init's `stopped`): its priority, then let go.
            let asked = match (asked, level) {
                (Ok(process), Some(level)) => give_scheduling(process, level),
                (asked, _) => asked,
            };
            times.mark(6);
            times.say();
            asked
        }
        Err(code) => {
            standard.close();
            Err(code)
        }
    }
}

extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
}

/// A child started stopped for posix_spawn's scheduling attributes
/// (`ask_init`'s `stopped`): given `level` - every thread of it, and
/// those it makes - while it waits before its first instruction, then
/// let go. So none of the program's code runs at any other priority.
/// The handle returned is the one to wait for it by: init's, without
/// DEBUG - closing the last handle with DEBUG to a process is what lets
/// a process started stopped go (the kernel's debug.rs, `closed`), and
/// libc never debugs its children.
///
/// Refused (EPERM: this program's ceiling, though `spawn_level` asked
/// it first - only whoever started this program can lower it between),
/// or the copy without DEBUG not made: the child is ended and waited
/// for before posix_spawn returns the error - nothing of it ran, and
/// nothing is left running. POSIX: posix_spawn then returns the error
/// and no child is reported.
fn give_scheduling(started: Handle, level: crate::sched::Level) -> Result<Handle, c_int> {
    use abi::rights::{DUPLICATE, KILL, TRANSFER};
    let kept = match taaj::duplicate(started, DUPLICATE | TRANSFER | KILL) {
        Ok(kept) => kept,
        Err(_) => {
            end_unstarted(started, None);
            return Err(EAGAIN);
        }
    };
    match crate::sched::give_child(kept, level) {
        0 => {
            // Its last handle with DEBUG: the child goes on from its
            // first instruction, at `level`.
            let _ = taaj::close(started);
            Ok(kept)
        }
        refused => {
            end_unstarted(kept, Some(started));
            Err(refused)
        }
    }
}

/// Ends a child that waits stopped before its first instruction and
/// waits until it has ended: `process` a handle with KILL, `debug` the
/// one with DEBUG if it is another. Killed first, then let go (`debug`
/// closed): a killed process stopped by a debugger ends where it waits
/// (debug.rs's `entry`), never reaching its first instruction.
fn end_unstarted(process: Handle, debug: Option<Handle>) {
    let _ = taaj::kill(process);
    if let Some(debug) = debug {
        let _ = taaj::close(debug);
    }
    // A signal handler can interrupt the wait (Interrupted): wait again,
    // so posix_spawn returns only once the killed child has ended (the
    // review of spawn-sched-1).
    while let Err(taaj::Error::Interrupted) = taaj::object_wait(&[process]) {}
    let _ = taaj::close(process);
}

/// What init is handed for the program in `memory` (its sealed file,
/// `size` bytes): the file itself, or - for a program linked against
/// shared libraries, if imaged prepared it - the image, the file then
/// let go of. ENOEXEC if imaged refused it (the reason to stderr).
/// The decision is imaged.rs's, tested on the host.
fn prepared(file: &str, memory: Handle, size: u64) -> Result<Handle, c_int> {
    use crate::imaged::{decide, Answer, Ask, Start, PATIENCE_TICKS, REASON_MAX};
    // The header and program headers, read where the file already is:
    // mapped, read-only. Only the pages read are touched.
    let Ok(address) = taaj::memory_map(memory, false) else {
        return Ok(memory);
    };
    let Ok(length) = usize::try_from(size) else {
        let _ = taaj::memory_unmap(address);
        return Ok(memory);
    };
    // SAFETY: the mapping is `size` bytes, read-only, and is unmapped
    // below, after its last use.
    let bytes = unsafe { core::slice::from_raw_parts(address, length) };
    // Only now, and only for a dynamic program, the registry is asked.
    struct Imaged {
        file: Handle,
    }
    impl Ask for Imaged {
        type Handle = Handle;
        fn ask<'a>(&mut self, request: &[u8], reason: &'a mut [u8; REASON_MAX]) -> Answer<'a, Handle> {
            use taaj::rights::{READ, TRANSFER};
            let Some(service) = taaj::services().and_then(|services| services.lookup("imaged").ok()) else {
                return Answer::None;
            };
            let close = |handles: &[Handle]| {
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
            };
            // The file read-only, and a channel for the answer: the
            // service's own is every asker's.
            let (Ok(file), Ok((ours, theirs))) = (taaj::duplicate(self.file, READ | TRANSFER), taaj::channel_create()) else {
                close(&[service]);
                return Answer::None;
            };
            if taaj::send(service, request, &[file, theirs]).is_err() {
                close(&[service, file, theirs, ours]);
                return Answer::None;
            }
            close(&[service]);
            let mut message = [0u8; 4 + REASON_MAX];
            let mut handles = [0 as Handle; 1];
            // Its patience from the last word, within ten minutes of the ask:
            // WORKING (loader-safe-1) says imaged has got on with this
            // request - a big file from a slow disk - and the answer is still
            // to come.
            let mut waiting = crate::imaged::Waiting::new(taaj::ticks());
            let got = loop {
                let got = match taaj::object_wait_until(&[ours], waiting.until(taaj::ticks(), PATIENCE_TICKS)) {
                    Ok(Some(_)) => taaj::receive(ours, &mut message, &mut handles),
                    _ => Err(taaj::Error::TimedOut),
                };
                match got {
                    Ok((n, count)) if waiting.working(&message[..n], count, taaj::ticks()) => continue,
                    got => break got,
                }
            };
            close(&[ours]);
            let (n, count) = match got {
                Ok(got) => got,
                // imaged ended holding the request: its end of the
                // answer's channel went with it (K216 step 7).
                Err(taaj::Error::PeerClosed) => return Answer::Gone,
                Err(_) => return Answer::None,
            };
            let image = (count > 0).then_some(handles[0]);
            match crate::imaged::prepared(&message[..n]) {
                Some((status, text)) => {
                    reason[..text.len()].copy_from_slice(text.as_bytes());
                    let reason = core::str::from_utf8(&reason[..text.len()]).unwrap_or("");
                    Answer::Given { status, reason, image }
                }
                None => {
                    if let Some(image) = image {
                        close(&[image]);
                    }
                    Answer::None
                }
            }
        }
        fn close(&mut self, handle: Handle) {
            let _ = taaj::close(handle);
        }
    }
    let mut reason = [0u8; REASON_MAX];
    let start = decide(&mut Imaged { file: memory }, bytes, file, &mut reason);
    let _ = taaj::memory_unmap(address);
    match start {
        Start::File => Ok(memory),
        Start::Image(image) => {
            let _ = taaj::close(memory);
            Ok(mine(image))
        }
        Start::Refused(why) => {
            let line = alloc::format!("posix_spawn: imaged refused /{file}: {why}\n");
            // SAFETY: the line's bytes, for as long as the call.
            let _ = unsafe { crate::descriptors::write(2, line.as_ptr().cast(), line.len()) };
            Err(ENOEXEC)
        }
    }
}

/// imaged's image of a program (K216), made this process's own
/// (k212-shared-images-1): imaged composes it (MEMORY_COMPOSE), so its
/// maker is imaged - and the kernel gives a program its image's maker's
/// priority and memory limit (ipc.rs, `spawn_from`): a program at nice 7,
/// or under a limit, would have started a linked program at imaged's.
/// Composed again here, one piece, its pages shared, not copied: the
/// maker is this process. If that cannot be done (no memory for the list
/// of pages), imaged's is used, as before.
fn mine(image: Handle) -> Handle {
    let pages = taaj::memory_size(image).map(|bytes| bytes / taaj::page_size());
    match pages.and_then(|pages| taaj::memory_compose(&[(image, 0, pages)])) {
        Ok(composed) => {
            let _ = taaj::close(image);
            composed
        }
        Err(_) => image,
    }
}

/// K212 step 2: a start's steps timed, when TAAJ_SPAWN_TIMES=1 is in
/// the new program's environment - the search, the size, the memory
/// object, the read, the seal, and init's answer (whose own steps init
/// says in the log). Said on stderr, one line per start.
struct Times {
    on: bool,
    from: u64,
    at: [u64; 7],
}

impl Times {
    fn new(environment: &[u8]) -> Times {
        let on = environment.split(|&byte| byte == 0).any(|entry| entry == b"TAAJ_SPAWN_TIMES=1");
        Times { on, from: if on { taaj::monotonic_ns() } else { 0 }, at: [0; 7] }
    }

    fn mark(&mut self, step: usize) {
        if self.on {
            self.at[step] = taaj::monotonic_ns();
        }
    }

    fn say(&self) {
        if !self.on {
            return;
        }
        let mut before = self.from;
        let mut us = [0u64; 7];
        for (step, &at) in self.at.iter().enumerate() {
            // A step not reached (an error) counts as nothing.
            let at = at.max(before);
            us[step] = (at - before) / 1000;
            before = at;
        }
        let line = alloc::format!(
            "spawn times: search {} us, size {} us, memory_create {} us, read_into {} us, seal {} us, header and imaged {} us, init's answer {} us\n",
            us[0], us[1], us[2], us[3], us[4], us[5], us[6]
        );
        // SAFETY: the line's bytes, for as long as the call.
        let _ = unsafe { crate::descriptors::write(2, line.as_ptr().cast(), line.len()) };
    }
}

/// Where a command - a name with no '/' - is looked for, in order: the
/// directories in PATH, split at ':' (an empty one is the current
/// directory), or, with no PATH, the shell's own list: the root, /bin,
/// then /system/bin (`lineedit::complete::COMMAND_DIRECTORIES`, J99,
/// j99-system-2). Commands have always been files in the root here; /bin
/// is where a Unix program expects them; /system/bin holds the programs
/// of the packages in use, last, so that a package adds commands but
/// never takes one the system has. One list for the shell and C: until
/// j99-system-2 libc stopped at /bin, and a C program could not start a
/// package's program the shell started by the same name.
fn search_path() -> Vec<String> {
    // SAFETY: a string ending in a zero; getenv's answer is null or one.
    let path = unsafe { getenv(c"PATH".as_ptr()).as_ref() };
    // SAFETY: getenv's answer, a string.
    let path = path.map(|path| unsafe { CStr::from_ptr(path) }.to_string_lossy());
    crate::command::search_path(path.as_deref(), &lineedit::complete::COMMAND_DIRECTORIES)
}

/// Where a command - a name with no '/' - would be started from, as
/// `start` looks for it: the first directory of PATH holding a file of
/// that name, from the root. For the shell's `command -v`, `type` and
/// `hash` (J122). None if none does.
pub(crate) fn find_command(name: &str) -> Option<String> {
    if !crate::command::searched(name) {
        return None;
    }
    let directories = search_path();
    with(|state| {
        let files: &taaj::files::Files = state.files()?;
        let candidates: Vec<String> = crate::command::candidates(name, &directories).iter().map(|candidate| files.resolve(candidate)).collect();
        let at = crate::command::first_file(&candidates, |file| matches!(files.stat(&alloc::format!("/{file}")), Ok((taaj::files::Kind::File, _))))?;
        Some(alloc::format!("/{}", candidates[at]))
    })
}

/// The registry handed to a program this one starts (k261-cargo-2), from
/// this program's names, `listed` (asked at this start): a copy of this
/// program's own if none is withheld (`imaged::withheld`, a carried name
/// or build-code); else a namespace of the child's own with every name
/// but those (`imaged::handed_on`) - /bin/rustc's too, whose build-code
/// init hands it itself. Ok(None): it gets no names (none kept, or the
/// copy could not be made, as before). A namespace that cannot be made
/// refuses the start (EPERM): never the copy instead.
fn child_registry(services: &taaj::services::Services, name: &str, listed: &[String]) -> Result<Option<Handle>, c_int> {
    use taaj::rights::{DUPLICATE, SEND, TRANSFER};
    let handing = crate::imaged::handing(listed);
    crate::imaged::registry_for(
        handing,
        || taaj::duplicate(services.handle(), SEND | DUPLICATE | TRANSFER).ok(),
        || {
            let kept: Vec<(&str, &str)> = listed.iter().filter_map(|listed| crate::imaged::handed_on(listed)).collect();
            services.narrow(&registry_label(name), &kept).map_err(|_| EPERM)
        },
    )
}

/// A namespace's label for the registry's log, from the program's name,
/// as the shell makes one: the last part of a path, each character a
/// name may not have (registry::protocol::valid_name) as '-' - a label
/// the registry refuses would refuse the start.
fn registry_label(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    let label: String = last
        .chars()
        .take(32) // registry::protocol::NAME_MAX
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' { c } else { '-' })
        .collect();
    if label.is_empty() { String::from("program") } else { label }
}

/// The only names a program in a tree of its own keeps of its
/// starter's (box-allowlist-1): those that reach no file, disk or other
/// process's memory - an allow-list, so that a service added later is
/// not handed into a box until someone decides it may be.
///
/// - "init": to start programs; init hands a program only the registry
///   its starter sends, so a box's children are boxed as it is, with its
///   mounts (its "/" alone);
/// - "imaged": the images of dynamic programs, from /system/lib alone,
///   read-only (its file handover is asked only on build-code's
///   channel, never a box's);
/// - "swap": its heap's pages;
/// - "net": the network, which is not the files (a Web browser's
///   network process, boxed, needs it). It reaches this machine's
///   loopback too: a service listening on 127.0.0.1 is reachable from
///   a box (debugserver, while it runs, gives whoever connects the
///   program it debugs), so such a service must check its client;
/// - "jit": code pages made one way, writable then executable.
///
/// Until box-allowlist-1 a box kept every name but a written-out list of file
/// services, which missed /mnt's and /efi's ("mnt", "mnt.look", "efi",
/// "efi.look") and never named the raw disks, "system", "trace" or
/// "files.slots" or "windows": each a way out of the tree (found by the
/// review of WebKit's process design, and by this fix's own).
///
/// A name is matched as the starter holds it, not by the service behind
/// it: a program whose manifest says `uses net from net.admin` would
/// hand net.admin's powers into a box as "net". None of the manifests
/// that do so today (httpd, netfilter, route, timesync, tcpecho,
/// udpecho, netsurvive) holds "init", so none can start a box.
pub(crate) const BOX_KEEPS: [&str; 5] = ["init", "imaged", "swap", "net", "jit"];

/// Whether a program in a tree of its own may be given `name`
/// (`BOX_KEEPS`).
pub(crate) fn box_keeps(name: &str) -> bool {
    BOX_KEEPS.contains(&name)
}

/// A registry for a program in a tree of its own: of this program's
/// names, each meaning what it means here, only those `BOX_KEEPS` lists
/// - no file service, disk, or handle on other processes: a box is what
/// it was given, and it was given one directory. None if nothing is
/// left.
fn sandbox_registry(services: &taaj::services::Services, name: &str) -> Result<Option<Handle>, c_int> {
    let names = services.list().map_err(|_| EPERM)?;
    // Nor a carried name (k261-cargo-1), nor build-code (k261-cargo-2):
    // a box is never handed one.
    let kept: Vec<(&str, &str)> = names
        .iter()
        .map(String::as_str)
        .filter(|name| box_keeps(name) && !crate::imaged::withheld(name))
        .map(|name| (name, name))
        .collect();
    if kept.is_empty() {
        return Ok(None);
    }
    services.narrow(&registry_label(name), &kept).map(Some).map_err(|_| EPERM)
}

/// A registry for a package's program (J99, j99-system-2): of `uses` -
/// its package's names, as `taaj::signed::package` checked them - those
/// this program has (`command::granted`); in a tree of its own
/// (`confined`), only those `BOX_KEEPS` lists, as `sandbox_registry`. None if
/// nothing is left: no names, no channel - an unsigned one's (`uses`
/// empty) included.
///
/// `listed`: this program's names as `start` asked them of the registry
/// for this very start (k261-cargo-2: never an earlier start's) - used
/// as they are rather than asked again (spawn-fast-1: one round trip to
/// the registry less a start). In a tree of its own `start` asks none,
/// and they are asked here.
fn package_registry(services: &taaj::services::Services, name: &str, uses: &[(&'static str, &'static str)], confined: bool, listed: &[String]) -> Result<Option<Handle>, c_int> {
    if uses.is_empty() {
        return Ok(None);
    }
    let asked;
    let listed = if confined {
        asked = services.list().map_err(|_| EPERM)?;
        &asked[..]
    } else {
        listed
    };
    // Never a withheld name (k261-cargo-2: a carried name, build-code),
    // whatever a package's manifest says it uses - as `child_registry`
    // and `sandbox_registry` hand none (stack-night-2: j99-system-2's
    // package programs met k261-cargo-2 here).
    let has: Vec<&str> = listed
        .iter()
        .map(String::as_str)
        .filter(|name| !confined || box_keeps(name))
        .filter(|name| crate::imaged::handed_on(name).is_some())
        .collect();
    let given = crate::command::granted(uses, &has);
    if given.is_empty() {
        return Ok(None);
    }
    services.narrow(name, &given).map(Some).map_err(|_| EPERM)
}

/// The request to init, with the image and the handles handed down
/// (abi::init); init's reply comes on a channel of this request's own
/// (abi::init::REPLY), so that it is not some other program's.
/// A process name the kernel takes (abi::PROGRAM_NAME_MAX bytes at
/// most): `name` if it fits; else its last component, cut on a
/// character's edge if that is still too long.
fn process_name(name: &str) -> &str {
    let most = abi::PROGRAM_NAME_MAX as usize;
    if name.len() <= most {
        return name;
    }
    let last = name.trim_end_matches('/').rsplit('/').next().unwrap_or(name);
    let mut end = last.len().min(most);
    while !last.is_char_boundary(end) {
        end -= 1;
    }
    &last[..end]
}

/// Takes every message waiting at `end`, without waiting for any, and
/// closes the handles they carry (libc-drain-1): what `ask_init` does
/// before it closes an answer channel it did not read. Stops at the
/// first receive that fails - the peer gone with nothing left, or no
/// room in this program's table for a message's handles.
fn drain(end: Handle) {
    let mut bytes = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    while let Ok(Some(_)) = taaj::poll(&[end]) {
        match taaj::receive(end, &mut bytes, &mut handles) {
            Ok((_, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
            Err(_) => return,
        }
    }
}

fn ask_init(
    file: &str,
    directory: &str,
    image: Handle,
    file_size: u64,
    name: &str,
    arguments: &[String],
    standard: Standard,
    environment: &[u8],
    root: Option<&taaj::files::File>,
    grants: Option<&[(&'static str, &'static str)]>,
    exec: bool,
    stopped: bool,
    group: Option<Handle>,
    listed: &[String],
    carry: bool,
) -> Result<Handle, c_int> {
    use abi::startup::{ERROR_ELSEWHERE, KEYBOARD, SCREEN, SERVICES, STDERR, STDIN, STDOUT};
    let mut given = alloc::vec![image];
    let close_given = |given: &[Handle]| {
        for &handle in given {
            let _ = taaj::close(handle);
        }
    };
    let Some(services) = taaj::services() else {
        close_given(&given);
        standard.close();
        return Err(EPERM);
    };
    // Kept from this process's first start, or looked up now, and kept:
    // the registry asked once, not at every start (spawn-10,
    // `taaj::start::kept` - shared with Rust's `taaj::start`).
    let Some(init) = taaj::start::kept(taaj::start::Kept::Init) else {
        close_given(&given);
        standard.close();
        return Err(EPERM); // not given the right to start programs
    };
    // A copy to hand down, which the new program may hand down again -
    // or, from a program holding a withheld name, a namespace of the
    // child's own (k261-cargo-1, k261-cargo-2).
    let registry = match (root, grants) {
        (None, None) => match child_registry(&services, name, listed) {
            Ok(registry) => registry,
            Err(code) => {
                close_given(&given);
                standard.close();
                return Err(code);
            }
        },
        // In a tree of its own: of this program's names, only those
        // BOX_KEEPS lists. None at all if it has none of them.
        (Some(_), None) => match sandbox_registry(&services, name) {
            Ok(registry) => registry,
            Err(code) => {
                close_given(&given);
                standard.close();
                return Err(code);
            }
        },
        // A package's program (j99-system-2): its package's names that
        // this program has - in a tree of its own, only BOX_KEEPS's.
        (root, Some(uses)) => match package_registry(&services, name, uses, root.is_some(), listed) {
            Ok(registry) => registry,
            Err(code) => {
                close_given(&given);
                standard.close();
                return Err(code);
            }
        },
    };
    let Standard { input, output, error, screen, error_elsewhere, keyboard, rest } = standard;
    let mut flags = 0u16;
    // In the order of their bits: stdout, services, stdin, stderr.
    for (handle, flag) in [(output, STDOUT), (registry, SERVICES), (input, STDIN), (error, STDERR)] {
        if let Some(handle) = handle {
            given.push(handle);
            flags |= flag as u16;
        }
    }
    if output.is_some() && screen {
        flags |= SCREEN as u16;
    }
    if error.is_some() && error_elsewhere {
        flags |= ERROR_ELSEWHERE as u16;
    }
    // The keyboard (an exec's, J57): the new program is told its input
    // is a person typing, so that it asks for each line (stream::WANT)
    // as this one did - init then gives it the right to (RECEIVE | SEND).
    if input.is_some() && keyboard {
        flags |= KEYBOARD as u16;
    }
    // This program's mounts, each directory's channel shared: the child
    // sees the same names (J62). A mount whose channel can't be copied
    // is left out.
    let mounts = match root {
        // Its tree: the one directory, at "/".
        Some(root) => root.share().ok().map(|handle| (String::from("/"), handle)).into_iter().collect(),
        // A package's program (j99-system-2): none of this program's. A
        // mount is a directory's channel, a right of its own: handed
        // down, /tmp or /mnt would reach a program its names do not give
        // them to. It mounts what its own names give (`taaj::with_mounts`
        // at its start), as one the shell starts does.
        None if grants.is_some() => Vec::new(),
        None => with(|state| state.files().cloned())
            .map(|files| {
                files
                    .mounts()
                    .iter()
                    .filter_map(|mount| mount.directory.share().ok().map(|handle| (alloc::format!("/{}", mount.at), handle)))
                    .collect()
            })
            .unwrap_or_default(),
    };
    // Then the descriptors from 3 on, the mounts and the umask (J122;
    // only one not 022), if there are any: one channel.
    let descriptors = match descriptors_channel(rest, mounts, crate::mask::handed_down(crate::status::mask_now())) {
        Ok(descriptors) => descriptors,
        Err(code) => {
            close_given(&given);
            return Err(code);
        }
    };
    let with_descriptors = if let Some(channel) = descriptors {
        given.push(channel);
        abi::init::DESCRIPTORS
    } else {
        0
    };
    // Its group of processes (K100, `flags`' abi::startup::GROUP since
    // sched-20 - not a `kind` bit, which has none left; MaK-WSL's mailbox
    // 159): a new one beside this program, in this program's group - so
    // the program started shares its starter's share (a service's helper
    // the service's, a job's compilers the job's), as `taaj::start` does.
    // After the descriptors' handle, before the reply's: init takes it as
    // the last it passes on. Sent, it is the child's (the send moves it);
    // not sent, `close_given` closes it with the rest. Without one - no
    // group could be made - init puts the program among the sessions.
    //
    // Or the group the caller names (posix_spawn's SETPGROUP, k45-tty-1):
    // a copy of it, without KILL - the caller keeps its own, the one it
    // signals the group by (killpg).
    let group = match group {
        Some(group) => match taaj::duplicate(group, abi::rights::DUPLICATE | abi::rights::TRANSFER) {
            Ok(copy) => Some(copy),
            Err(_) => {
                close_given(&given);
                return Err(EAGAIN);
            }
        },
        None => (!exec).then(|| taaj::sched_group_create(None).ok()).flatten(),
    };
    if let Some(group) = group {
        given.push(group);
        flags |= abi::startup::GROUP as u16;
    }
    let mut encoded = [0u8; abi::MESSAGE_MAX as usize];
    let Some(length) = abi::arguments::encode(arguments.iter().map(String::as_str), &mut encoded) else {
        close_given(&given);
        return Err(E2BIG);
    };
    // The environment, if there is one, travels with the arguments
    // (abi::init::ENVIRONMENT).
    let mut packed = [0u8; abi::MESSAGE_MAX as usize];
    let (kind, arguments) = if environment.is_empty() {
        (abi::init::IMAGE | abi::init::REPLY | with_descriptors, &encoded[..length])
    } else {
        let Some(size) = abi::init::pack(&encoded[..length], environment, &mut packed) else {
            close_given(&given);
            return Err(E2BIG);
        };
        (abi::init::IMAGE | abi::init::REPLY | abi::init::ENVIRONMENT | with_descriptors, &packed[..size])
    };
    let whole = alloc::format!("/{file}");
    // The kernel's log (K111): passed on only if this program may write it.
    let kind = if taaj::may_log() { kind | abi::init::LOG } else { kind };
    // An exec's preparing (J57): see the ticket below.
    let kind = if exec { kind | abi::init::EXEC } else { kind };
    // Stopped before its first instruction (abi::init::STOPPED, K262's,
    // made for a debugger), for posix_spawn's scheduling attributes: the
    // process handle comes back with DEBUG, `give_scheduling` sets its
    // priority and lets it go. Never with EXEC (init refuses it: an exec
    // is not started stopped) - no caller asks both.
    let kind = if stopped && !exec { kind | abi::init::STOPPED } else { kind };
    // The name the process goes by (logs, listings): what it was started
    // by, at most abi::PROGRAM_NAME_MAX bytes, which the kernel holds to.
    // A longer one - a deep path: cargo runs its tests by theirs (K261) -
    // is its file's own name, cut there if need be. Which file it is goes
    // apart, in `file`.
    let name = process_name(name);
    // build-code asked for (k261-cargo-2; `carry`): on carried.build-code's
    // channel, which this program holds - asked only then (the third
    // review: on init's own channel init ignores it). The channel is
    // looked up for this start and let go of after it; not found, the
    // start is refused (EPERM), as every failure on this path.
    let mut carried = match carry {
        true => match services.lookup(crate::imaged::CARRIED_CODE) {
            Ok(channel) => Some(channel),
            Err(_) => {
                close_given(&given);
                return Err(EPERM);
            }
        },
        false => None,
    };
    // Until the request is sent: the handles, and that channel too.
    let give_up = |given: &[Handle], carried: Option<Handle>| {
        close_given(given);
        if let Some(channel) = carried {
            let _ = taaj::close(channel);
        }
    };
    let encode = |flags: u16, message: &mut [u8]| abi::init::Run { kind, flags, name, directory, file: &whole, arguments }.encode(message);
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let Some(mut size) = encode(if carry { flags | abi::init::CARRY_CODE } else { flags }, &mut message) else {
        give_up(&given, carried);
        return Err(E2BIG);
    };
    // An exec's (J57, abi::init::EXEC): this process's ticket, last
    // before the reply's channel - init prepares this process's next
    // self, not a new process.
    if exec {
        match taaj::exec_ticket() {
            Ok(ticket) => given.push(ticket),
            Err(_) => {
                give_up(&given, carried);
                return Err(ENOMEM);
            }
        }
    }
    let mut answer = [0u8; 128];
    // Room for every handle sent: a busy answer brings them all back.
    let mut process = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut busy = 0;
    let (reply, mine) = loop {
        let Ok((mine, theirs)) = taaj::channel_create() else {
            give_up(&given, carried);
            return Err(ENOMEM);
        };
        given.push(theirs);
        // One call for the request and its answer (call-reply-1, K212):
        // init is woken onto this CPU and the answer back, where a send
        // and then a receive woke each across CPUs (spawn-7). The request
        // goes on the channel every asker shares; the answer comes at
        // `mine`, whose far end the request carries. (How much a start
        // gains depends on init waiting soon after it answers:
        // call-reply-1's journal.)
        let mut sent = taaj::call_reply(carried.unwrap_or(init), &message[..size], &given, mine, &mut answer, &mut process, None);
        // init's end gone, the request not sent (spawn-10): the handle
        // kept is an init's that has ended - an init started again has
        // another. Looked up afresh, and asked once more; the handles are
        // still ours. (carried.build-code's channel, just looked up, is
        // not kept.)
        if let (Err(taaj::CallReplyError { error: taaj::Error::PeerClosed, sent: false }), None) = (&sent, carried) {
            if let Some(again) = taaj::start::kept_again(taaj::start::Kept::Init, init) {
                sent = taaj::call_reply(again, &message[..size], &given, mine, &mut answer, &mut process, None);
            }
        }
        let reply = match sent {
            Ok(reply) => Ok(reply),
            Err(failed) if !failed.sent => {
                give_up(&given, carried); // not sent: still ours
                let _ = taaj::close(mine);
                return Err(EIO);
            }
            // Sent, the wait broken off (a signal's handler ran): the
            // answer still comes to `mine` - waited for there, never asked
            // twice.
            Err(taaj::CallReplyError { error: taaj::Error::Interrupted, .. }) => taaj::receive(mine, &mut answer, &mut process),
            Err(failed) => Err(failed.error),
        };
        // Busy (abi::init::BUSY, the third review): init could not check
        // one more start for build-code now, and handed every handle but
        // the reply's channel back, in order. Asked again a little later
        // (`after_busy`: longer each time, drawn, some 2 to 3 s in all);
        // then without build-code, on init's own channel, from the image
        // imaged prepares (as any start) - said on standard error, never
        // silently (the fourth review).
        match reply {
            Ok((n, count)) if carried.is_some() && &answer[..n] == abi::init::BUSY && count + 1 == given.len() => {
                let _ = taaj::close(mine);
                given.clear();
                given.extend_from_slice(&process[..count]);
                busy += 1;
                match crate::imaged::after_busy(busy, taaj::monotonic_ns() ^ taaj::process_id()) {
                    crate::imaged::AfterBusy::Again(ticks) => {
                        taaj::sleep(ticks);
                        continue;
                    }
                    crate::imaged::AfterBusy::Without(said) => {
                        let line = alloc::format!("posix_spawn: {said}\n");
                        // SAFETY: the line's bytes, for as long as the call.
                        let _ = unsafe { crate::descriptors::write(2, line.as_ptr().cast(), line.len()) };
                    }
                }
                if let Some(channel) = carried.take() {
                    let _ = taaj::close(channel);
                }
                match prepared(file, given[0], file_size) {
                    Ok(image) => given[0] = image,
                    Err(code) => {
                        close_given(&given);
                        return Err(code);
                    }
                }
                let Some(length) = encode(flags, &mut message) else {
                    close_given(&given);
                    return Err(E2BIG);
                };
                size = length;
            }
            reply => break (reply, mine),
        }
    };
    if let Some(channel) = carried {
        let _ = taaj::close(channel);
    }
    // No answer taken, the request sent: it may still be at `mine` (one
    // too big for `answer`, no room for its handle; call-reply-1's
    // BufferTooSmall keeps it there). Taken and its handle closed first
    // (libc-drain-1): a process handle with DEBUG closed with the
    // channel, unread, would leave a child started stopped stopped for
    // ever - the kernel lets it go when a holder closes it, not when a
    // message carrying it is dropped.
    if reply.is_err() {
        drain(mine);
    }
    let _ = taaj::close(mine);
    match reply {
        Ok((2, 1)) if &answer[..2] == b"ok" => Ok(process[0]),
        Ok((n, count)) => {
            close_given(&process[..count]);
            Err(if answer[..n].ends_with(b"is not a program") { ENOEXEC } else { EIO })
        }
        Err(_) => Err(EIO),
    }
}

/// The exec family (J57): this process becomes `path`, keeping its pid -
/// whoever waits for it, its parent, sees the new program end. What the
/// new program gets is what Unix's exec leaves: the arguments, the
/// environment, the current directory, every descriptor not marked
/// close-on-exec (standard input too), the umask, the signal mask and
/// the ignored signals; caught signals are back to their default.
///
/// The order is abi::exec's: the descriptors handed down as copies
/// (`standard_for`); init asked to prepare the next self with them and
/// this process's ticket (abi::init::EXEC); then PROCESS_EXEC with the
/// mask. The descriptors marked close-on-exec, and every other handle of
/// this program's, are closed by the kernel at the swap - none by this
/// library. Returns (-1, with errno) only if the exec failed, and then
/// with this program as it was: each step closes only what it made.
///
/// # Safety
/// `path` a string; `argv` and `envp` null or arrays of strings ending
/// in null.
unsafe fn exec(path: *const c_char, argv: *const *const c_char, envp: *const *const c_char, command: bool) -> c_int {
    use crate::descriptors::fail;
    if path.is_null() {
        return fail(crate::errno::EFAULT);
    }
    // SAFETY: the caller's promise.
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    let mut words = Vec::new();
    if !argv.is_null() {
        let mut at = argv;
        // SAFETY: an array of strings ending in null, as promised.
        while let Some(word) = unsafe { at.read().as_ref() } {
            // SAFETY: a string of the array, which ends in a zero byte, as promised.
            words.push(unsafe { CStr::from_ptr(word) }.to_string_lossy().into_owned());
            // SAFETY: not past the null that ends the array: the entry at `at` was not it.
            at = unsafe { at.add(1) };
        }
    }
    // SAFETY: the caller's promise.
    let environment = unsafe { environment_of(envp) };
    let mut steps = Exec { path: &path, words: &words, command, environment: &environment };
    fail(abi::exec::exec(&mut steps))
}

extern "C" {
    /// signal.c: the signal mask now.
    fn __taaj_signal_blocked() -> u64;
    /// signal.c: the signals it keeps pending (blocked when they came).
    fn __taaj_signal_kept() -> u64;
}

/// Whether descriptor 0 is this program's own standard input, still
/// there for an exec (not closed, not moved, not marked close-on-exec),
/// and that input is the keyboard. A program whose 0 is anything else -
/// or that was never given the keyboard - hands no keyboard on: the
/// right is the handle, and only one who holds it can copy it.
fn keyboard_on_0() -> bool {
    use crate::descriptors::Open;
    taaj::input_is_keyboard() && with(|state| matches!(state.table.first(), Some(Some(Open::Input))) && !state.is_cloexec(0))
}

/// A copy of the keyboard's channel for an exec's next self: to read
/// the lines (RECEIVE) and to ask for them (SEND, stream::WANT), and to
/// be handed on again by it (DUPLICATE, TRANSFER) - init cuts it down to
/// what it gave this program, never more (init.rs, `serve_request`).
/// None if this program may not copy it. Bytes of a line this program
/// has taken and not yet read (taaj::Input's) are not handed on: they
/// are lost with this program, as a stdio buffer's are on Unix.
fn keyboard_copy() -> Option<Handle> {
    use taaj::rights::{DUPLICATE, RECEIVE, SEND, TRANSFER};
    taaj::duplicate(taaj::stdin()?, RECEIVE | SEND | DUPLICATE | TRANSFER).ok()
}

/// One exec's steps (abi::exec::Steps), with the real calls.
struct Exec<'a> {
    path: &'a str,
    words: &'a [String],
    command: bool,
    environment: &'a [u8],
}

impl abi::exec::Steps for Exec<'_> {
    type Given = Standard;
    type Prepared = Handle;

    fn hand_down(&mut self) -> Result<Standard, c_int> {
        // The keyboard as standard input (J57's last part): handed on as
        // Unix's exec leaves the terminal on descriptor 0. Here it is not
        // shared - typed lines go to whoever asked for them - and an exec
        // shares it with nobody: the copy goes to this process's next
        // self, and the kernel closes this program's own at the swap. The
        // shell's end stays where it was, on the same pid's job, so the
        // new program asks the same shell for its lines.
        if keyboard_on_0() {
            let Some(copy) = keyboard_copy() else {
                // Not this program's to hand on (an init that gives the
                // keyboard without DUPLICATE and TRANSFER - j57-7's
                // journal): the new program starts with no input, as one
                // started by posix_spawn does - and the lines typed stay
                // the shell's.
                return standard_for(&[]);
            };
            return match standard_for(&[]) {
                Ok(mut standard) => {
                    standard.input = Some(copy);
                    standard.keyboard = true;
                    Ok(standard)
                }
                Err(code) => {
                    let _ = taaj::close(copy);
                    Err(code)
                }
            };
        }
        // Descriptor 0 marked close-on-exec: not handed on, whatever it
        // is. (The dup2 below names it, and a dup2 clears the mark - as
        // POSIX's does for posix_spawn's file action; so until j57-7 a
        // close-on-exec standard input went to the next self anyway.)
        if with(|state| state.is_cloexec(0)) {
            return standard_for(&[]);
        }
        // Any other standard input, as exec leaves it: a pipe or a file.
        // If this program has none (0 closed: EBADF), the new one has
        // none either; nor if it cannot be handed on (EPERM).
        match standard_for(&[Action::Dup2 { from: 0, to: 0 }]) {
            Err(EBADF | EPERM) => standard_for(&[]),
            other => other,
        }
    }

    fn prepare(&mut self, given: Standard) -> Result<Handle, c_int> {
        // `start` sends `given` with the request, or closes it.
        let name = self.words.first().map_or(self.path, String::as_str);
        start(self.path, name, self.words.get(1..).unwrap_or(&[]), self.command, given, self.environment, None, &[], true, None, None)
    }

    fn exec(&mut self, prepared: Handle) -> c_int {
        // An asking for keys sent ahead (a raw mode timed by VMIN and
        // VTIME, k45-tty-1's review) taken back: the next program asks
        // when it reads. What came for it and was not read goes back to
        // the shell for the next program (k45-tty-1's second review) -
        // the keyboard is not a channel a forwarder could carry. Here,
        // the next self prepared, the last step before the swap (the
        // third review: an exec that fails sooner - ENOENT in a PATH
        // search - leaves the input as it was).
        crate::descriptors::input_give_back();
        // SAFETY: C functions of libc's (signal.c), taking nothing.
        let (blocked, kept) = unsafe { (__taaj_signal_blocked(), __taaj_signal_kept()) };
        // Returns only if refused; the prepared record is gone either way.
        // The kernel holds the mask from the swap, and the kept signals
        // with it (POSIX: blocked signals stay pending across an exec).
        let code = match taaj::process_exec(prepared, blocked, kept) {
            abi::Error::Interrupted => crate::errno::EINTR,
            abi::Error::OutOfMemory => ENOMEM,
            _ => EIO,
        };
        // Refused: the caller goes on reading, asking again (what it gave
        // back comes to its next WANT).
        crate::descriptors::input_exec_failed();
        code
    }
}

/// `execve(path, argv, envp)`: runs `path` in this program's place
/// (see `exec`). -1 with errno if it could not be started.
///
/// # Safety
/// As `exec`.
#[no_mangle]
pub unsafe extern "C" fn execve(path: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { exec(path, argv, envp, false) }
}

/// `execv(path, argv)`: execve with this program's environment.
///
/// # Safety
/// As `exec`.
#[no_mangle]
pub unsafe extern "C" fn execv(path: *const c_char, argv: *const *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { exec(path, argv, core::ptr::null(), false) }
}

/// `execvp(file, argv)`: execv, a name with no '/' looked for in PATH,
/// or with none in the root, /bin, then /system/bin (`search_path`); a
/// package's program becomes what its package grants (`start`).
///
/// # Safety
/// As `exec`.
#[no_mangle]
pub unsafe extern "C" fn execvp(file: *const c_char, argv: *const *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { exec(file, argv, core::ptr::null(), true) }
}

/// `execvpe(file, argv, envp)`: execvp with an environment of its own.
///
/// # Safety
/// As `exec`.
#[no_mangle]
pub unsafe extern "C" fn execvpe(file: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { exec(file, argv, envp, true) }
}

/// What waitpid says of a child that ended with `code`: its exit code
/// in the second byte, or the signal that ended it in the first - the
/// one it was sent (abi::signal::exit_code), or the one Unix would have
/// stopped it with: SIGSEGV for a program the kernel killed for
/// breaking a rule, SIGKILL for one stopped on request (the shell's
/// `kill`), SIGPIPE for one whose reader went away.
fn status_of(code: i64) -> c_int {
    match code {
        abi::KILLED => 11,
        abi::STOPPED => 9,
        abi::NO_READER => 13,
        code => match abi::signal::of_exit_code(code) {
            Some(signal) => signal as c_int,
            None => ((code & 0xff) as c_int) << 8,
        },
    }
}

/// What became of a child (K45): it ended with an exit code, a signal
/// stopped it, or SIGCONT continued it.
#[derive(Clone, Copy)]
enum Change {
    Ended(i64),
    Stopped(c_int),
    Continued,
}

impl Change {
    /// waitpid's status word, in Linux's layout (sys/wait.h's macros):
    /// an end as `status_of` says; stopped `(signal << 8) | 0x7f`;
    /// continued 0xffff.
    fn status(self) -> c_int {
        match self {
            Change::Ended(code) => status_of(code),
            Change::Stopped(signal) => (signal << 8) | 0x7f,
            Change::Continued => 0xffff,
        }
    }
}

/// The kernel's options (abi::wait_events) for waitpid's WUNTRACED (or
/// waitid's WSTOPPED, the same bit) and WCONTINUED.
fn news_asked(options: c_int) -> u64 {
    let mut news = 0;
    if options & WSTOPPED != 0 {
        news |= abi::wait_events::STOPPED;
    }
    if options & WCONTINUED != 0 {
        news |= abi::wait_events::CONTINUED;
    }
    news
}

/// Waits for a change in one of `handles`: an end, or the news `news`
/// asks for (abi::wait_events). With `no_hang`, None at once if none
/// has ended and none has news asked for: with news, call 91 with
/// NOHANG (k45-kernel-2), whose TimedOut is `wait_events_now`'s None.
/// Err(ECHILD) if the kernel refuses (no such process), Err(EINTR) if a
/// handler installed without SA_RESTART ran on this thread while it
/// waited (eintr-1): the wait is made here, interruptible, and the
/// look without waiting after it.
fn wait_change(handles: &[Handle], news: u64, no_hang: bool) -> Result<Option<(usize, Change)>, c_int> {
    if no_hang {
        return look_change(handles, news);
    }
    let unless = crate::interrupt::Unless::restartable();
    // An end is READY; with news, JOB says an end or news not yet told.
    let what = if news == 0 { abi::wait::READY } else { abi::wait::JOB };
    let entries: Vec<[Handle; 2]> = handles.iter().map(|&handle| [handle, what]).collect();
    let mut woken_for_nothing = false;
    loop {
        if let Some(found) = look_change(handles, news)? {
            return Ok(Some(found));
        }
        // Woken with nothing asked for there - news `news` does not ask
        // about (a continue, for WUNTRACED alone) keeps JOB ready - the
        // next look is a tick later, not at once.
        let waited = if woken_for_nothing {
            unless.wait(&[], Some(taaj::monotonic_ns() + 1_000_000_000 / abi::TICKS_PER_SECOND))
        } else {
            unless.wait(&entries, None)
        };
        match waited {
            Err(taaj::Error::Interrupted) => return Err(crate::errno::EINTR),
            Ok(Some(_)) => woken_for_nothing = true,
            Ok(None) => woken_for_nothing = false,
            // More children than one wait takes (abi::WAIT_HANDLES_MAX),
            // or a handle the wait refuses: the kernel's own wait, which
            // restarts after every handler, as before.
            Err(_) => return blocking_change(handles, news),
        }
    }
}

/// `wait_change`'s wait as the kernel makes it: a handler does not end it.
fn blocking_change(handles: &[Handle], news: u64) -> Result<Option<(usize, Change)>, c_int> {
    if news == 0 {
        return taaj::wait_any(handles).map(|(index, code)| Some((index, Change::Ended(code)))).map_err(|_| ECHILD);
    }
    let (index, event) = taaj::wait_events(handles, news).map_err(|_| ECHILD)?;
    Ok(Some((index, change_of(event))))
}

fn change_of(event: abi::wait_events::Event) -> Change {
    match event {
        abi::wait_events::Event::Ended(code) => Change::Ended(code),
        abi::wait_events::Event::Stopped(signal) => Change::Stopped(signal as c_int),
        abi::wait_events::Event::Continued => Change::Continued,
    }
}

/// `wait_change` with no wait: None if nothing asked for has happened.
fn look_change(handles: &[Handle], news: u64) -> Result<Option<(usize, Change)>, c_int> {
    if news == 0 {
        if matches!(taaj::object_wait_until(handles, 0), Ok(None)) {
            return Ok(None);
        }
        return taaj::wait_any(handles).map(|(index, code)| Some((index, Change::Ended(code)))).map_err(|_| ECHILD);
    }
    let Some((index, event)) = taaj::wait_events_now(handles, news).map_err(|_| ECHILD)? else {
        return Ok(None);
    };
    Ok(Some((index, change_of(event))))
}

/// `waitpid(process, status, options)`: waits for the child `process`
/// to end (or any, for -1; for -N, one in process group N - k45-tty-1:
/// a group posix_spawn's SETPGROUP made, or this program's own, which
/// holds every child started in no other; for 0 this program's own),
/// says how in
/// `*status`, and returns its number. With
/// WUNTRACED (2), a child stopped by a signal is reported too, and with
/// WCONTINUED (8) one continued (K45); either stays a child, to be
/// waited for again. With WNOHANG (1), 0 if none has ended and none
/// has the news asked for (`wait_change`). -1 with ECHILD if there is
/// no such child.
///
/// # Safety
/// `status` must be null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn waitpid(process: c_int, status: *mut c_int, options: c_int) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { wait_used(process, status, options) }.0
}

/// waitpid, and the processor time the child used if it ended (else 0):
/// wait4's usage.
///
/// # Safety
/// As waitpid.
unsafe fn wait_used(process: c_int, status: *mut c_int, options: c_int) -> (c_int, u64) {
    // -pgid (k45-tty-1): the children in that group (`in_group`); 0 those
    // in this program's own (the review); -1 any child, as before.
    let listed: Vec<(c_int, Handle)> = children(|list| list.clone());
    let waiting: Vec<(c_int, Handle)> = listed
        .into_iter()
        .filter(|&(id, _)| match process {
            -1 => true,
            0 => in_group(crate::system::getpgrp(), id),
            group if group < -1 => group.checked_neg().is_some_and(|group| in_group(group, id)),
            _ => id == process,
        })
        .collect();
    if waiting.is_empty() {
        return (crate::descriptors::fail(ECHILD), 0);
    }
    let handles: Vec<Handle> = waiting.iter().map(|&(_, handle)| handle).collect();
    let (index, change) = match wait_change(&handles, news_asked(options), options & WNOHANG != 0) {
        Ok(Some(found)) => found,
        Ok(None) => return (0, 0),
        // eintr-1: wait_change says why (EINTR for a signal, ECHILD).
        Err(code) => return (crate::descriptors::fail(code), 0),
    };
    let (id, handle) = waiting[index];
    let mut used = 0;
    if let Change::Ended(_) = change {
        children(|list| list.retain(|&(other, _)| other != id));
        used = reaped(handle);
        forget_member(id);
    }
    if !status.is_null() {
        // SAFETY: the caller's promise.
        unsafe { status.write(change.status()) };
    }
    (id, used)
}

/// A child waited for that has ended (J122): the processor time it used
/// read from its handle - all of it, now it has ended - and counted to
/// this program's children (`times`' tms_cutime, getrusage's
/// RUSAGE_CHILDREN), then the handle let go. What it used; 0 where the
/// kernel cannot say (one from before clock::PROCESS_CPU_OF).
fn reaped(handle: Handle) -> u64 {
    let used = taaj::process_cpu_ns_of(handle).unwrap_or(0);
    crate::mask::child_used(used);
    let _ = taaj::close(handle);
    used
}

/// signal.h's siginfo_t, as waitid fills it.
#[repr(C)]
pub struct SigInfo {
    si_signo: c_int,
    si_errno: c_int,
    si_code: c_int,
    si_pid: c_int,
    si_addr: *mut u8,
    si_uid: u32,
    si_status: c_int,
    /// sigqueue's value (sigqueue-1): none for a child's news.
    si_value: usize,
}

const P_ALL: c_int = 0;
const P_PID: c_int = 1;
const P_PGID: c_int = 2;
const WNOHANG: c_int = 1;
/// waitpid's WUNTRACED, the same bit.
const WSTOPPED: c_int = 2;
const WEXITED: c_int = 4;
const WCONTINUED: c_int = 8;
const WNOWAIT: c_int = 0x0100_0000;
const CLD_EXITED: c_int = 1;
const CLD_KILLED: c_int = 2;
const CLD_STOPPED: c_int = 5;
const CLD_CONTINUED: c_int = 6;

/// `waitid(type, id, info, options)`: waitpid, saying more. `type` is
/// P_ALL (any child), P_PID (child `id`) or P_PGID (a child in group
/// `id`, 0 this program's own - k45-tty-1's review); `options` asks for at least
/// one of WEXITED, WSTOPPED and WCONTINUED (K45), and may add WNOHANG
/// (if nothing asked for has happened: 0, with `info->si_pid` 0) and
/// WNOWAIT (report an end, but leave the child to be
/// waited for again - a stop or a continue is told once, by the
/// kernel). `*info` says who (si_pid), how (si_code: CLD_EXITED,
/// CLD_KILLED by a signal, CLD_STOPPED, CLD_CONTINUED) and with what
/// (si_status: the exit code, or the signal; SIGCONT for a continue).
/// Without WEXITED an ended child is passed over, left to be waited for;
/// if every child asked about has ended, ECHILD. 0, or -1 with ECHILD
/// (no such child) or EINVAL.
///
/// # Safety
/// `info` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn waitid(kind: c_int, id: u32, info: *mut SigInfo, options: c_int) -> c_int {
    if !matches!(kind, P_ALL | P_PID | P_PGID) || options & (WEXITED | WSTOPPED | WCONTINUED) == 0 || info.is_null() {
        return crate::descriptors::fail(EINVAL);
    }
    // P_PGID (k45-tty-1's review): the children in group `id` - 0 this
    // program's own - as waitpid(-id).
    let group = if id == 0 { crate::system::getpgrp() } else { id as c_int };
    let listed: Vec<(c_int, Handle)> = children(|list| list.clone());
    let mut waiting: Vec<(c_int, Handle)> = listed
        .into_iter()
        .filter(|&(child, _)| match kind {
            P_ALL => true,
            P_PID => child as u32 == id,
            _ => in_group(group, child),
        })
        .collect();
    if waiting.is_empty() {
        return crate::descriptors::fail(ECHILD);
    }
    // SAFETY: the caller's promise.
    let info = unsafe { &mut *info };
    *info = SigInfo { si_signo: 0, si_errno: 0, si_code: 0, si_pid: 0, si_addr: core::ptr::null_mut(), si_uid: 0, si_status: 0, si_value: 0 };
    let ends = options & WEXITED != 0;
    let no_hang = options & WNOHANG != 0;
    let (child, handle, change) = loop {
        let handles: Vec<Handle> = waiting.iter().map(|&(_, handle)| handle).collect();
        let (index, change) = match wait_change(&handles, news_asked(options), no_hang) {
            Ok(Some(found)) => found,
            Ok(None) => return 0,
            Err(code) => return crate::descriptors::fail(code),
        };
        let (child, handle) = waiting[index];
        if let (Change::Ended(_), false) = (change, ends) {
            // An end not asked about: the child stays, but is not waited on here.
            waiting.remove(index);
            if waiting.is_empty() {
                return crate::descriptors::fail(ECHILD);
            }
            continue;
        }
        break (child, handle, change);
    };
    if let Change::Ended(_) = change {
        if options & WNOWAIT == 0 {
            children(|list| list.retain(|&(other, _)| other != child));
            reaped(handle);
            forget_member(child);
        }
    }
    info.si_signo = abi::signal::SIGCHLD as c_int;
    info.si_pid = child;
    (info.si_code, info.si_status) = match change {
        Change::Stopped(signal) => (CLD_STOPPED, signal),
        Change::Continued => (CLD_CONTINUED, abi::signal::SIGCONT as c_int),
        Change::Ended(code) => {
            let status = status_of(code);
            let signal = status & 0x7f;
            if signal != 0 { (CLD_KILLED, signal) } else { (CLD_EXITED, (status >> 8) & 0xff) }
        }
    };
    0
}

/// `__taaj_signal_child(id, signal)` (for signal.c's kill): `signal` to
/// the child numbered `id` - 0 only asks whether there is one. 0, or an
/// error number: ESRCH if this program has no such child - it never
/// started one with that number, or it ended and was waited for. The
/// numbers are this program's own (`adopt`), and TheTaaJ gives it no way
/// to reach a process it was not handed: such a number is no process it
/// could signal, which POSIX calls ESRCH. (It was EPERM, as if the
/// process were there and someone else's; TheJat-WSL's review of
/// sigqueue-1, finding 6.) The kernel's refusal: `send_errno`.
#[no_mangle]
pub extern "C" fn __taaj_signal_child(id: c_int, signal: c_int) -> c_int {
    let Some(handle) = children(|list| list.iter().find(|&&(other, _)| other == id).map(|&(_, handle)| handle)) else {
        return crate::errno::ESRCH;
    };
    if signal == 0 {
        return 0;
    }
    match taaj::signal_send(handle, signal as u64) {
        Ok(()) => 0,
        Err(error) => crate::signals::send_errno(error),
    }
}

/// `__taaj_signal_queue_child(id, info)` (for signal.c's sigqueue,
/// sigqueue-1): `info`'s signal to the child numbered `id`, with its
/// code and value - the kernel says who sent it. 0, or an error number:
/// ESRCH as `__taaj_signal_child`; EPERM for a code no program may send;
/// EAGAIN for a real-time signal the child has too many of waiting.
///
/// # Safety
/// `info` must point to an abi::signal::Info.
#[no_mangle]
pub unsafe extern "C" fn __taaj_signal_queue_child(id: c_int, info: *const abi::signal::Info) -> c_int {
    let Some(handle) = children(|list| list.iter().find(|&&(other, _)| other == id).map(|&(_, handle)| handle)) else {
        return crate::errno::ESRCH;
    };
    // SAFETY: the caller's promise.
    match taaj::signal_queue(handle, unsafe { &*info }) {
        Ok(()) => 0,
        Err(error) => crate::signals::send_errno(error),
    }
}

/// `wait(status)`: waitpid for any child.
///
/// # Safety
/// As waitpid.
#[no_mangle]
pub unsafe extern "C" fn wait(status: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { waitpid(-1, status, 0) }
}

/// `wait3(status, options, usage)`: wait4 for any child.
///
/// # Safety
/// As wait4.
#[no_mangle]
pub unsafe extern "C" fn wait3(status: *mut c_int, options: c_int, usage: *mut u8) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { wait4(-1, status, options, usage) }
}

/// `wait4(process, status, options, usage)`: waitpid that also says how
/// much the child used: its processor time as ru_utime (J122) if it
/// ended - getrusage's way, every other field 0 - all zeros for a stop
/// or a continue.
///
/// # Safety
/// As waitpid; `usage` null or valid for writing a struct rusage.
#[no_mangle]
pub unsafe extern "C" fn wait4(process: c_int, status: *mut c_int, options: c_int, usage: *mut u8) -> c_int {
    // SAFETY: the caller's promise.
    let (id, used) = unsafe { wait_used(process, status, options) };
    if id > 0 && !usage.is_null() {
        // SAFETY: the caller's promise: room for a struct rusage
        // (libc/include/sys/resource.h: two timevals and 14 longs).
        unsafe { usage.cast::<crate::system::Rusage>().write_unaligned(crate::system::Rusage::of(used)) };
    }
    id
}

// ---- system -----------------------------------------------------------

/// Writes `text` to standard error (descriptor 2, wherever it now goes).
fn complain(text: &str) {
    // SAFETY: the bytes of a live string.
    let _ = unsafe { crate::descriptors::write(2, text.as_ptr().cast(), text.len()) };
}

/// `system(command)`: runs a command and waits for it; its status, as
/// waitpid gives it.
///
/// A simple command - words as sh would split them (quotes and
/// backslashes work), pipes (`a | b`) and redirections (`<`, `>`,
/// `>>`, `2>`, `2>&1`, `>&2`) - is started from here (words.rs,
/// `pipeline_of`), each command's first word as posix_spawnp starts a
/// name: a bare name is looked for in the root, /bin, then /system/bin
/// (`search_path`). That is
/// what sh would do with it, without starting sh. A pipeline's status
/// is its last command's, as in sh.
///
/// A command that needs more of a shell - `;`, `&&`, `$`, a wildcard,
/// `VAR=x cmd` - is run by `sh -c command` (sh found as a program is,
/// `find_command`), as POSIX says system runs every command. If there is
/// no sh, it is not run: -1, with ENOSYS,
/// and a line on standard error saying why. A program that cannot be
/// started gives status 127, as sh's "not found" does, with a line
/// saying why, and so does a redirection's file that cannot be opened;
/// one that may not be started (no "init" service) -1 with EPERM. An
/// empty command does nothing, 0. `system(NULL)` says 1: commands can
/// be run.
///
/// # Safety
/// `command` null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn system(command: *const c_char) -> c_int {
    if command.is_null() {
        return 1;
    }
    // SAFETY: the caller's promise.
    let command = unsafe { CStr::from_ptr(command) }.to_string_lossy().into_owned();
    match pipeline(&command, None, None) {
        Ok(ids) => ids.into_iter().fold(0, |_, id| reap(id)),
        Err(Failed::Refused(code)) => crate::descriptors::fail(code),
        Err(Failed::NotStarted(_)) => 127 << 8,
    }
}

/// Why a pipeline did not run.
pub(crate) enum Failed {
    /// -1 and this errno: not run at all.
    Refused(c_int),
    /// A command could not be started, for this reason, and the reason
    /// was said: 127.
    NotStarted(c_int),
}

/// One program of a pipeline to start: its file (as posix_spawnp takes
/// a name), its words (its name first), what to do to its descriptors,
/// and its environment as a Run request has it.
pub(crate) struct Job {
    pub path: String,
    pub words: Vec<String>,
    pub actions: Vec<Action>,
    pub environment: Vec<u8>,
}

/// open's flags for a redirection to a file.
pub(crate) fn output_flags(append: bool) -> c_int {
    O_WRONLY | O_CREAT | if append { O_APPEND } else { O_TRUNC }
}

/// open's flags for reading a file.
pub(crate) const INPUT_FLAGS: c_int = O_RDONLY;

/// open's flags for `<>`: reading and writing, the file made if it is
/// not there.
pub(crate) const READ_WRITE_FLAGS: c_int = O_RDWR | O_CREAT;

/// Waits for child `id`; its status.
pub(crate) fn reap(id: c_int) -> c_int {
    let mut status = 127 << 8;
    // SAFETY: a pointer to our own int.
    unsafe { waitpid(id, &mut status, 0) };
    status
}

/// Closes one of this program's descriptors, quietly.
pub(crate) fn close_fd(fd: Option<c_int>) {
    if let Some(fd) = fd {
        crate::descriptors::close(fd);
    }
}

/// Starts the commands of `command`, each one's output the next one's
/// input; the children, in order. `input`, if given, is a descriptor of
/// this program the first command reads, and `output` one the last
/// writes; both are closed here, whatever happens. A command that
/// cannot be started stops the rest; those already running are waited
/// for. What needs a shell is started as one command: `sh -c command`.
fn pipeline(command: &str, input: Option<c_int>, output: Option<c_int>) -> Result<Vec<c_int>, Failed> {
    use crate::words::{Redirection, Unshelled};
    // SAFETY: environ is always an array of strings.
    let environment = unsafe { environment_of(core::ptr::null()) };
    // A builtin of sh's (echo, cd, exit...) is no program: sh runs it.
    let parsed = crate::words::pipeline_of(command).and_then(|stages| {
        match stages.iter().find(|stage| crate::sh::is_builtin(&stage.words[0])) {
            Some(stage) => Err(Unshelled::Builtin(stage.words[0].clone())),
            None => Ok(stages),
        }
    });
    let jobs: Vec<Job> = match parsed {
        Ok(stages) => stages
            .into_iter()
            .map(|stage| Job {
                path: stage.words[0].clone(),
                actions: stage
                    .redirections
                    .iter()
                    .map(|redirection| match redirection {
                        Redirection::In { fd, path } => Action::Open { descriptor: *fd as c_int, path: path.clone(), flags: INPUT_FLAGS, mode: 0o666 },
                        Redirection::Out { fd, path, append } => {
                            Action::Open { descriptor: *fd as c_int, path: path.clone(), flags: output_flags(*append), mode: 0o666 }
                        }
                        Redirection::Copy { fd, to } => Action::Dup2 { from: *to as c_int, to: *fd as c_int },
                    })
                    .collect(),
                words: stage.words,
                environment: environment.clone(),
            })
            .collect(),
        Err(why) => {
            // sh is started by name, found as any program is - in the
            // root, /bin, then /system/bin (`search_path`) - so it is
            // looked for the same way (cmake-3: a disk with /bin/sh alone
            // was refused; j99-system-2: one list, not a copy of it).
            let there = find_command("sh").is_some();
            if !there {
                close_fd(input);
                close_fd(output);
                let why = match why {
                    Unshelled::Needs(c) => alloc::format!("'{c}' needs a shell"),
                    Unshelled::Unfinished => String::from("a quote or backslash is not finished"),
                    Unshelled::Assignment => String::from("setting a variable for a command needs a shell"),
                    Unshelled::Malformed => String::from("a pipe or a redirection has nothing on one side"),
                    Unshelled::Builtin(name) => alloc::format!("{name} is a shell's"),
                };
                complain(&alloc::format!("system: cannot run \"{command}\": {why}, and there is no sh\n"));
                return Err(Failed::Refused(ENOSYS));
            }
            let words = ["sh", "-c", command].map(String::from).to_vec();
            alloc::vec![Job { path: String::from("sh"), words, actions: Vec::new(), environment }]
        }
    };
    start_jobs(&jobs, input, output, "system")
}

/// Starts `jobs`, each one's output the next one's input, as `pipeline`
/// says; `who` starts the lines said about what went wrong.
pub(crate) fn start_jobs(jobs: &[Job], input: Option<c_int>, mut output: Option<c_int>, who: &str) -> Result<Vec<c_int>, Failed> {
    let mut ids = Vec::new();
    let mut reading = input;
    let mut failed = None;
    for (n, job) in jobs.iter().enumerate() {
        // No number left for a child (k45-tty-1's second review).
        if let Err(code) = ids_left() {
            complain(&alloc::format!("{who}: {}: {}\n", job.words[0], describe(code)));
            failed = Some(Failed::NotStarted(code));
            break;
        }
        let mut actions = Vec::new();
        if let Some(from) = reading {
            actions.push(Action::Dup2 { from, to: 0 });
        }
        // The pipe to the next command: its write end this one's output.
        let mut next = None;
        let writing;
        if n + 1 < jobs.len() {
            let mut ends = [0; 2];
            if crate::pipes::private_pipe(&mut ends) != 0 {
                complain(&alloc::format!("{who}: no descriptor for a pipe\n"));
                failed = Some(Failed::Refused(crate::errno::EMFILE));
                break;
            }
            next = Some(ends[0]);
            writing = Some(ends[1]);
        } else {
            writing = output.take();
        }
        if let Some(from) = writing {
            actions.push(Action::Dup2 { from, to: 1 });
        }
        actions.extend(job.actions.iter().cloned());
        let name = &job.words[0];
        let started = standard_for(&actions)
            .inspect_err(|&code| {
                complain(&alloc::format!("{who}: {name}: a redirection's file cannot be opened: {}\n", describe(code)));
            })
            .and_then(|standard| {
                // The caller's policy and priority, inherited (k45-k253-1),
                // as posix_spawn's with no attributes.
                let level = crate::sched::spawn_level(false, false, 0, 0).unwrap_or(None);
                start(&job.path, name, &job.words[1..], true, standard, &job.environment, None, &[], false, level, None).inspect_err(|&code| {
                    // system says nothing of EPERM: its -1 says it.
                    if code != EPERM || who != "system" {
                        complain(&alloc::format!("{who}: {name}: {}\n", describe(code)));
                    }
                })
            });
        // This program's copies of the ends it gave: the reader sees the
        // end of its input only when every writer's end is closed.
        close_fd(reading);
        close_fd(writing);
        reading = next;
        match started {
            Ok(process) => ids.push(adopt(process, None)),
            Err(EPERM) => {
                failed = Some(Failed::Refused(EPERM));
                break;
            }
            Err(code) => {
                failed = Some(Failed::NotStarted(code));
                break;
            }
        }
    }
    close_fd(reading);
    close_fd(output);
    match failed {
        None => Ok(ids),
        Some(failed) => {
            for id in ids {
                reap(id);
            }
            Err(failed)
        }
    }
}

/// An error number, said for a line on standard error.
fn describe(code: c_int) -> &'static str {
    match code {
        ENOENT => "not found",
        ENOEXEC => "not a program",
        ENOMEM => "no memory for it",
        EPERM => "not given the right to start programs",
        crate::errno::EISDIR => "it is a directory",
        crate::errno::EROFS => "the files are read-only here",
        EACCES => "no files were given",
        crate::errno::ENFILE => "the file service has too many streams open",
        _ => "it could not be read",
    }
}

/// The pipelines popen started, by the descriptor it gave for each.
static POPENED: taaj::sync::Mutex<Vec<(c_int, Handle)>> = taaj::sync::Mutex::new(Vec::new());

/// What popen (unix.c) calls: starts `command`, and gives a descriptor
/// of this program for it - reading its last command's output, or with
/// `writing`, writing its first one's input. -1 and errno if it was not
/// started.
///
/// # Safety
/// `command` a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn __taaj_popen(command: *const c_char, writing: c_int) -> c_int {
    if command.is_null() {
        return crate::descriptors::fail(EINVAL);
    }
    // SAFETY: the caller's promise.
    let command = unsafe { CStr::from_ptr(command) }.to_string_lossy().into_owned();
    let mut ends = [0; 2];
    if crate::pipes::private_pipe(&mut ends) != 0 {
        return -1;
    }
    let (ours, started) = if writing != 0 {
        (ends[1], pipeline(&command, Some(ends[0]), None))
    } else {
        (ends[0], pipeline(&command, None, Some(ends[1])))
    };
    match started {
        Ok(ids) => {
            POPENED.lock().extend(ids.into_iter().map(|id| (ours, id as Handle)));
            ours
        }
        Err(failed) => {
            crate::descriptors::close(ours);
            crate::descriptors::fail(match failed {
                Failed::Refused(code) => code,
                Failed::NotStarted(_) => ENOENT,
            })
        }
    }
}

/// What pclose (unix.c) calls, once the stream is closed: waits for the
/// commands popen started for `fd`; the last one's status. -1 and ECHILD
/// if popen gave no such descriptor.
#[no_mangle]
pub extern "C" fn __taaj_pclose(fd: c_int) -> c_int {
    let ids: Vec<c_int> = {
        let mut list = POPENED.lock();
        let ids = list.iter().filter(|&&(of, _)| of == fd).map(|&(_, id)| id as c_int).collect();
        list.retain(|&(of, _)| of != fd);
        ids
    };
    if ids.is_empty() {
        return crate::descriptors::fail(ECHILD);
    }
    ids.into_iter().fold(0, |_, id| reap(id))
}
