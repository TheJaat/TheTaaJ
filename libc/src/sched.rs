//! Scheduling: `nice`, `getpriority`/`setpriority`, the `sched_*` calls
//! and their `pthread_*` forms (MaK-WSL/sched's J80, with K20; journal
//! entry 124), over the kernel's SCHED_SET and SCHED_GET.
//!
//! A priority is `nice`'s number: -20 the most important, 19 the least,
//! 0 the default. The kernel keeps one per thread, and a process's for
//! its new threads; priorities are strict (see the kernel's sched.rs),
//! so a busy program at a better priority leaves nothing for one at a
//! worse. How far up a program may go is its ceiling: the default (0)
//! for everything the shell or posix_spawn starts. So a program may make
//! itself less important (`nice 10`), and not more (`nice -5` is EPERM).
//!
//! Who: 0 or the program's own number is the program itself; a child it
//! started and has not waited for is that child (its process handle,
//! which carries the right). Anyone else is ESRCH: TheTaaJ gives a
//! program no way to reach a process it was not handed.
//!
//! The policies (K253): SCHED_OTHER is the kernel's fair and background
//! classes (priorities 0 to 19, `nice`'s numbers). SCHED_FIFO and
//! SCHED_RR are its real-time class (K99: priorities -20 to -1, strict
//! between priorities), POSIX's 1..99 mapped onto it by `abi::sched::realtime`
//! - so a program written for Linux's numbers keeps them. They are
//! within the caller's ceiling like any priority: EPERM above it, which
//! for anything the shell or posix_spawn starts means every real-time
//! request, as on Linux without CAP_SYS_NICE. Only a program its starter
//! trusted with a better ceiling (init gives its watched services one)
//! gets real time. SCHED_RR's threads of one real-time priority take
//! turns when a slice ends (the kernel's `tick_slice`: one of the same
//! real-time priority may take the CPU then), every
//! `abi::sched::SLICE_NS` (20 ms) - round robin; `sched_rr_get_interval`
//! says the slice (k253-rr-1). SCHED_FIFO's do not (k45-k253-1): the
//! kernel keeps a FIFO flag for each thread (SCHED_SET of
//! `abi::sched::FIFO`), and a FIFO thread keeps its CPU at its slice's
//! end while only its equals wait - it runs until it blocks, yields or a
//! more important thread wants the CPU, as POSIX says. So each reads
//! back as what was set (until k45-k253-1 SCHED_FIFO was the round
//! robin and read back as SCHED_RR).
//!
//! A program started with posix_spawn inherits its starter's policy and
//! priority unless POSIX_SPAWN_SETSCHEDULER or -SETSCHEDPARAM says
//! otherwise (`spawn_level`); one started by pthread_create its
//! creator's, unless PTHREAD_EXPLICIT_SCHED (`start_level`).

use crate::descriptors::fail;
use crate::errno::{EACCES, EAGAIN, EINVAL, EPERM, ESRCH};
use core::ffi::c_int;
use taaj::Error;

const PRIO_PROCESS: c_int = 0;
// sched.h's numbers, abi's (where the policies' rules are, host-tested).
const SCHED_OTHER: c_int = abi::sched::SCHED_OTHER;
const SCHED_FIFO: c_int = abi::sched::SCHED_FIFO;
const SCHED_RR: c_int = abi::sched::SCHED_RR;

/// `struct sched_param`.
#[repr(C)]
pub struct SchedParam {
    pub(crate) sched_priority: c_int,
}

/// `cpu_set_t`: one bit per CPU, CPU_SETSIZE (1024, as glibc's) of them
/// - the kernel has up to 256 (K258).
#[repr(C)]
pub struct CpuSet {
    bits: [u64; 16],
}

/// The kernel's target for `who`: this process (0, or its own number),
/// or a child's process handle; None if `who` is nobody this program can
/// reach.
fn process(who: c_int) -> Option<u64> {
    if who == 0 || who == crate::system::getpid() {
        Some(0)
    } else {
        crate::spawn::child_process(who)
    }
}

/// `getpriority(which, who)`: the process's priority, -20 to 19. As the
/// value can be -1, a caller tells an error by errno: set it to 0 first.
#[no_mangle]
pub extern "C" fn getpriority(which: c_int, who: c_int) -> c_int {
    if which != PRIO_PROCESS {
        return fail(EINVAL); // no process groups or users here
    }
    let Some(target) = process(who) else { return fail(ESRCH) };
    match taaj::sched_get(abi::sched::PROCESS, target, abi::sched::PRIORITY) {
        Ok(level) => abi::sched::priority(level) as c_int,
        Err(_) => fail(ESRCH),
    }
}

/// `setpriority(which, who, priority)`: every thread of the process, and
/// those it makes later. EACCES for a priority above its ceiling.
#[no_mangle]
pub extern "C" fn setpriority(which: c_int, who: c_int, priority: c_int) -> c_int {
    if which != PRIO_PROCESS {
        return fail(EINVAL);
    }
    let Some(target) = process(who) else { return fail(ESRCH) };
    let level = abi::sched::level(i64::from(priority));
    match taaj::sched_set(abi::sched::PROCESS, target, abi::sched::PRIORITY, level) {
        Ok(()) => 0,
        Err(Error::AccessDenied) => fail(EACCES),
        Err(_) => fail(ESRCH),
    }
}

/// `nice(increment)`: the process's priority moved by `increment`
/// (positive: less important), and the new one returned; -1 with EPERM
/// past the ceiling. Clamped to -20..19, as Linux does.
#[no_mangle]
pub extern "C" fn nice(increment: c_int) -> c_int {
    let Ok(level) = taaj::sched_get(abi::sched::PROCESS, 0, abi::sched::PRIORITY) else { return fail(EPERM) };
    let wanted = (abi::sched::priority(level) + i64::from(increment)).clamp(abi::sched::HIGHEST, abi::sched::LOWEST);
    match taaj::sched_set(abi::sched::PROCESS, 0, abi::sched::PRIORITY, abi::sched::level(wanted)) {
        Ok(()) => wanted as c_int,
        Err(_) => fail(EPERM),
    }
}

/// Reads the affinity of a thread (`target` THREAD) or process into
/// `set`; `bytes` is its size - any size that holds every CPU of the
/// set (call::SCHED_AFFINITY, K258), the rest 0; EINVAL if one does not
/// fit, as Linux's, rather than a set cut short.
///
/// # Safety
/// `set` must be valid for `bytes` bytes.
/// A cpu_set_t is `unsigned long`s, CPU n bit n % 64 of word n / 64
/// (sched.h's macros); the kernel's set is bytes, CPU n bit n % 8 of
/// byte n / 8. The same bytes on a little-endian CPU; on a big-endian
/// one (s390x, k172-4) each word's bytes the other way round - turned
/// here, both ways (the turn is its own inverse). A tail shorter than a
/// word is left as it is.
fn words_from_bytes(buffer: &mut [u8]) {
    if cfg!(target_endian = "big") {
        for word in buffer.chunks_exact_mut(core::mem::size_of::<core::ffi::c_ulong>()) {
            word.reverse();
        }
    }
}

unsafe fn get_affinity(target: u64, id: u64, bytes: usize, set: *mut CpuSet) -> c_int {
    if bytes == 0 || set.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    let buffer = unsafe { core::slice::from_raw_parts_mut(set.cast::<u8>(), bytes) };
    buffer.fill(0);
    match taaj::sched_affinity_get(target, id, buffer) {
        Ok(_) => {
            words_from_bytes(buffer);
            0
        }
        Err(Error::InvalidArgument) => EINVAL, // a CPU of the set past the buffer
        Err(_) => ESRCH,
    }
}

/// Sets it: every CPU in `set` that is there, past the first 64 too.
///
/// # Safety
/// `set` must be valid for `bytes` bytes.
unsafe fn set_affinity(target: u64, id: u64, bytes: usize, set: *const CpuSet) -> c_int {
    if bytes == 0 || set.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    let buffer = unsafe { core::slice::from_raw_parts(set.cast::<u8>(), bytes) };
    let mut swapped;
    let buffer = if cfg!(target_endian = "big") {
        swapped = alloc::vec::Vec::from(buffer);
        words_from_bytes(&mut swapped);
        &swapped[..]
    } else {
        buffer
    };
    match taaj::sched_affinity_set(target, id, buffer) {
        Ok(()) => 0,
        Err(Error::InvalidArgument) => EINVAL, // no CPU there
        Err(_) => ESRCH,
    }
}

/// `sched_setaffinity(pid, size, set)`: the CPUs it may run on. As on
/// Linux, 0 is the calling thread; a child is every thread of the child.
///
/// # Safety
/// `set` must be valid for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn sched_setaffinity(pid: c_int, size: usize, set: *const CpuSet) -> c_int {
    let (target, id) = if pid == 0 {
        (abi::sched::THREAD, 0)
    } else {
        match process(pid) {
            Some(handle) => (abi::sched::PROCESS, handle),
            None => return fail(ESRCH),
        }
    };
    // SAFETY: the caller's promise.
    match unsafe { set_affinity(target, id, size, set) } {
        0 => 0,
        error => fail(error),
    }
}

/// `sched_getaffinity(pid, size, set)`.
///
/// # Safety
/// `set` must be valid for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn sched_getaffinity(pid: c_int, size: usize, set: *mut CpuSet) -> c_int {
    let (target, id) = if pid == 0 {
        (abi::sched::THREAD, 0)
    } else {
        match process(pid) {
            Some(handle) => (abi::sched::PROCESS, handle),
            None => return fail(ESRCH),
        }
    };
    // SAFETY: the caller's promise.
    match unsafe { get_affinity(target, id, size, set) } {
        0 => 0,
        error => fail(error),
    }
}

/// `pthread_setaffinity_np(thread, size, set)`: one thread's CPUs. An
/// error number, not errno, as pthreads do.
///
/// # Safety
/// `set` must be valid for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn pthread_setaffinity_np(thread: usize, size: usize, set: *const CpuSet) -> c_int {
    let id = if thread == crate::threads::pthread_self() { Some(0) } else { crate::threads::kernel_id(thread) };
    let Some(id) = id else { return ESRCH };
    // SAFETY: the caller's promise.
    unsafe { set_affinity(abi::sched::THREAD, id, size, set) }
}

/// `pthread_getaffinity_np(thread, size, set)`.
///
/// # Safety
/// `set` must be valid for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn pthread_getaffinity_np(thread: usize, size: usize, set: *mut CpuSet) -> c_int {
    let id = if thread == crate::threads::pthread_self() { Some(0) } else { crate::threads::kernel_id(thread) };
    let Some(id) = id else { return ESRCH };
    // SAFETY: the caller's promise.
    unsafe { get_affinity(abi::sched::THREAD, id, size, set) }
}

/// Who a policy call is for: (target, id) for the kernel, as the
/// affinity calls do - 0 the calling thread (as on Linux), a child every
/// thread of the child. None if `pid` is nobody this program can reach.
fn policy_target(pid: c_int) -> Option<(u64, u64)> {
    if pid == 0 {
        Some((abi::sched::THREAD, 0))
    } else {
        process(pid).map(|handle| (abi::sched::PROCESS, handle))
    }
}

/// The kernel's priority for `policy` and `param`, or an error number.
/// SCHED_FIFO and SCHED_RR are the kernel's real-time class (K99):
/// POSIX's 1..99 mapped onto -1..-20 (`abi::sched::realtime`). SCHED_OTHER
/// takes priority 0 only; it keeps a fair thread's nice, and brings a
/// real-time one back to the default (`current`: the thread's priority
/// now).
fn wanted(policy: c_int, param: *const SchedParam, current: i64) -> Result<i64, c_int> {
    if param.is_null() {
        return Err(EINVAL);
    }
    // SAFETY: not null; the rest is the caller's promise.
    let asked = i64::from(unsafe { (*param).sched_priority });
    // abi's rule, shared with posix_spawn's attributes (spawn-sched-1).
    abi::sched::for_policy(policy, asked, current).ok_or(EINVAL)
}

/// The policy and POSIX priority of a kernel priority and FIFO flag:
/// the real-time class is SCHED_FIFO with the flag, SCHED_RR without
/// (the module's note) - each as it was set.
fn policy_of(priority: i64, fifo: bool) -> (c_int, c_int) {
    (abi::sched::policy_of(priority, fifo), abi::sched::posix(priority).unwrap_or(0) as c_int)
}

/// The FIFO flag of (target, id): false if the kernel cannot say.
fn fifo_of(target: u64, id: u64) -> bool {
    taaj::sched_get(target, id, abi::sched::FIFO) == Ok(1)
}

/// Sets `policy` for (target, id): its priority read, the new one
/// worked out, and set - EPERM above the caller's ceiling - then its
/// FIFO flag, SCHED_FIFO's alone (k45-k253-1). A failure leaves the
/// policy as it was (abi::sched::set_policy_words, k45-2: until then a
/// refused flag left the new priority set).
fn set_policy(target: u64, id: u64, policy: c_int, param: *const SchedParam) -> c_int {
    let Ok(level) = taaj::sched_get(target, id, abi::sched::PRIORITY) else { return ESRCH };
    let priority = match wanted(policy, param, abi::sched::priority(level)) {
        Ok(priority) => priority,
        Err(error) => return error,
    };
    let set = |what, value| taaj::sched_set(target, id, what, value);
    match abi::sched::set_policy_words(level, abi::sched::level(priority), abi::sched::fifo_of(policy), set) {
        Ok(()) => {
            if target == abi::sched::THREAD {
                THREAD_SET.store(true, core::sync::atomic::Ordering::Relaxed);
            }
            0
        }
        Err(Error::AccessDenied) => EPERM,
        Err(_) => ESRCH,
    }
}

/// The policy and priority of (target, id); None if it is gone.
fn get_policy(target: u64, id: u64) -> Option<(c_int, c_int)> {
    let level = taaj::sched_get(target, id, abi::sched::PRIORITY).ok()?;
    Some(policy_of(abi::sched::priority(level), fifo_of(target, id)))
}

/// `sched_setscheduler(pid, policy, param)`: SCHED_OTHER (priority 0),
/// or SCHED_FIFO and SCHED_RR (1..99) in the kernel's real-time class -
/// EPERM above the caller's ceiling, which for a program the shell
/// started is the default: only a program its starter trusted gets a
/// real-time priority, as on Linux without CAP_SYS_NICE.
#[no_mangle]
pub extern "C" fn sched_setscheduler(pid: c_int, policy: c_int, param: *const SchedParam) -> c_int {
    let Some((target, id)) = policy_target(pid) else { return fail(ESRCH) };
    match set_policy(target, id, policy, param) {
        0 => 0,
        error => fail(error),
    }
}

/// `sched_getscheduler(pid)`: SCHED_FIFO or SCHED_RR for the real-time
/// class, as set; else SCHED_OTHER.
#[no_mangle]
pub extern "C" fn sched_getscheduler(pid: c_int) -> c_int {
    let Some((target, id)) = policy_target(pid) else { return fail(ESRCH) };
    match get_policy(target, id) {
        Some((policy, _)) => policy,
        None => fail(ESRCH),
    }
}

/// `sched_setparam(pid, param)`: a new priority in the policy it has
/// (its FIFO flag set again as it was).
#[no_mangle]
pub extern "C" fn sched_setparam(pid: c_int, param: *const SchedParam) -> c_int {
    let Some((target, id)) = policy_target(pid) else { return fail(ESRCH) };
    let Some((policy, _)) = get_policy(target, id) else { return fail(ESRCH) };
    match set_policy(target, id, policy, param) {
        0 => 0,
        error => fail(error),
    }
}

/// `sched_getparam(pid, param)`: 0 for SCHED_OTHER, 1..99 for the
/// real-time class (the least POSIX number for the kernel's priority).
///
/// # Safety
/// `param` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn sched_getparam(pid: c_int, param: *mut SchedParam) -> c_int {
    let Some((target, id)) = policy_target(pid) else { return fail(ESRCH) };
    if param.is_null() {
        return fail(EINVAL);
    }
    let Some((_, priority)) = get_policy(target, id) else { return fail(ESRCH) };
    // SAFETY: the caller's promise.
    unsafe { (*param).sched_priority = priority };
    0
}

/// `sched_get_priority_max(policy)` and `_min`: 0 for SCHED_OTHER (its
/// static priority; `nice` is the dynamic one), Linux's 1..99 for the
/// real-time policies - twenty kernel priorities underneath, so nearby
/// numbers may share one.
#[no_mangle]
pub extern "C" fn sched_get_priority_max(policy: c_int) -> c_int {
    match policy {
        SCHED_OTHER => 0,
        SCHED_FIFO | SCHED_RR => abi::sched::REALTIME_MAX as c_int,
        _ => fail(EINVAL),
    }
}

#[no_mangle]
pub extern "C" fn sched_get_priority_min(policy: c_int) -> c_int {
    match policy {
        SCHED_OTHER => 0,
        SCHED_FIFO | SCHED_RR => abi::sched::REALTIME_MIN as c_int,
        _ => fail(EINVAL),
    }
}

/// `sched_rr_get_interval(pid, interval)` (K253): the slice after which
/// a thread of `pid` gives the CPU to another of its priority waiting -
/// `abi::sched::SLICE_NS`, the kernel's own, for every policy (fair
/// threads take turns at the same slice). ESRCH for a `pid` this program
/// can't reach (`policy_target`'s rule), EINVAL for no `interval`.
///
/// # Safety
/// `interval` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn sched_rr_get_interval(pid: c_int, interval: *mut crate::system::Timespec) -> c_int {
    let Some((target, id)) = policy_target(pid) else { return fail(ESRCH) };
    if interval.is_null() {
        return fail(EINVAL);
    }
    if get_policy(target, id).is_none() {
        return fail(ESRCH);
    }
    let ns = abi::sched::SLICE_NS;
    // SAFETY: not null; the rest is the caller's promise.
    unsafe {
        (*interval).tv_sec = (ns / 1_000_000_000) as crate::system::TimeT;
        (*interval).tv_nsec = (ns % 1_000_000_000) as core::ffi::c_long;
    }
    0
}

/// A pthread's kernel thread: 0 for the caller.
fn thread_target(thread: usize) -> Option<u64> {
    if thread == crate::threads::pthread_self() { Some(0) } else { crate::threads::kernel_id(thread) }
}

/// `pthread_setschedparam(thread, policy, param)`: as sched_setscheduler,
/// for one thread; an error number, not errno.
#[no_mangle]
pub extern "C" fn pthread_setschedparam(thread: usize, policy: c_int, param: *const SchedParam) -> c_int {
    let Some(id) = thread_target(thread) else { return ESRCH };
    set_policy(abi::sched::THREAD, id, policy, param)
}

/// `pthread_setschedprio(thread, priority)` (K253): a new priority in the
/// policy the thread has - 0 alone for SCHED_OTHER, 1..99 for the
/// real-time class, within the ceiling; an error number, not errno.
#[no_mangle]
pub extern "C" fn pthread_setschedprio(thread: usize, priority: c_int) -> c_int {
    let Some(id) = thread_target(thread) else { return ESRCH };
    let Some((policy, _)) = get_policy(abi::sched::THREAD, id) else { return ESRCH };
    let param = SchedParam { sched_priority: priority };
    set_policy(abi::sched::THREAD, id, policy, &param)
}

/// `pthread_getschedparam(thread, policy, param)`.
///
/// # Safety
/// `policy` and `param` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn pthread_getschedparam(thread: usize, policy: *mut c_int, param: *mut SchedParam) -> c_int {
    let Some(id) = thread_target(thread) else { return ESRCH };
    if policy.is_null() || param.is_null() {
        return EINVAL;
    }
    let Some((which, priority)) = get_policy(abi::sched::THREAD, id) else { return ESRCH };
    // SAFETY: the caller's promise.
    unsafe {
        *policy = which;
        (*param).sched_priority = priority;
    }
    0
}

// ---- A new thread's policy (threads-sched-1) --------------------------
//
// pthread_attr_setinheritsched and friends (threads.rs) decide here what
// a thread pthread_create makes must be given before it runs. The
// kernel starts a program's new thread at its *process's* priority, not
// its creator's: so PTHREAD_INHERIT_SCHED (the default) needs a word
// only when the creator's own priority differs from the process's (it
// called pthread_setschedparam on itself), and PTHREAD_EXPLICIT_SCHED
// only when what it asks differs from that.

/// Whether this program has set a thread's own priority (set_policy on
/// a THREAD target, or `give` to a new thread): from then on a new
/// thread may need its creator's.
/// A priority set from outside (another program's sched_set on one of
/// this program's threads) is not seen - inheriting then gives the
/// process's, as before threads-sched-1.
static THREAD_SET: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// pthread.h's PTHREAD_INHERIT_SCHED and PTHREAD_EXPLICIT_SCHED (glibc's
/// values).
pub(crate) const INHERIT_SCHED: c_int = 0;
pub(crate) const EXPLICIT_SCHED: c_int = 1;

/// A policy pthread_attr_setschedpolicy takes.
pub(crate) fn policy_known(policy: c_int) -> bool {
    matches!(policy, SCHED_OTHER | SCHED_FIFO | SCHED_RR)
}

/// A policy to give a new thread or program before it runs: the
/// kernel's level, and the FIFO flag (k45-k253-1: SCHED_FIFO given as
/// SCHED_FIFO, not as the round robin).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Level {
    level: u64,
    fifo: bool,
}

/// The kernel's level (and FIFO flag) a new thread must be given before
/// it runs, or None when the kernel's own choice - its process's
/// priority and flag - is already it (no word, no wait: pthread_create
/// as before). EINVAL for a policy or priority that is no use; whether
/// the caller may give it (EPERM) only the kernel says, when it is
/// given (`give`).
pub(crate) fn start_level(inherit: c_int, policy: c_int, priority: c_int) -> Result<Option<Level>, c_int> {
    // A thread's priority differs from its process's only once one was
    // set alone (THREAD_SET): until then inheriting needs nothing, and
    // pthread_create asks the kernel nothing more than it did.
    if inherit != EXPLICIT_SCHED && !THREAD_SET.load(core::sync::atomic::Ordering::Relaxed) {
        return Ok(None);
    }
    let Ok(process_level) = taaj::sched_get(abi::sched::PROCESS, 0, abi::sched::PRIORITY) else { return Ok(None) };
    let process = Level { level: process_level, fifo: fifo_of(abi::sched::PROCESS, 0) };
    let wanted_level = if inherit == EXPLICIT_SCHED {
        let param = SchedParam { sched_priority: priority };
        let priority = wanted(policy, &param, abi::sched::priority(process_level))?;
        Level { level: abi::sched::level(priority), fifo: abi::sched::fifo_of(policy) }
    } else {
        // The creator's own, as POSIX's PTHREAD_INHERIT_SCHED says.
        let Ok(creator) = taaj::sched_get(abi::sched::THREAD, 0, abi::sched::PRIORITY) else { return Ok(None) };
        Level { level: creator, fifo: fifo_of(abi::sched::THREAD, 0) }
    };
    Ok((wanted_level != process).then_some(wanted_level))
}

/// Gives thread `id` (the kernel's number) `level`: 0, EPERM above the
/// caller's ceiling, EAGAIN if the kernel would not for another reason.
pub(crate) fn give(id: u64, level: Level) -> c_int {
    match give_to(abi::sched::THREAD, id, level) {
        0 => {
            // A thread now runs at a priority not its process's, so its
            // own children must look (PTHREAD_INHERIT_SCHED): without
            // this a thread started EXPLICIT gave its NULL-attribute
            // children the process's priority, not its own (the
            // independent review of threads-sched-1).
            THREAD_SET.store(true, core::sync::atomic::Ordering::Relaxed);
            0
        }
        error => error,
    }
}

/// SCHED_SET of `level` on (target, id), then its FIFO flag: 0, EPERM
/// above the caller's ceiling, EAGAIN if the kernel would not for
/// another reason. `give`'s, and posix_spawn's on a child it started
/// stopped (`give_child`). The flag is set either way: a thread made by
/// a SCHED_FIFO process starts with the flag, and one given SCHED_RR
/// must lose it.
fn give_to(target: u64, id: u64, level: Level) -> c_int {
    match taaj::sched_set(target, id, abi::sched::PRIORITY, level.level) {
        Ok(()) => match taaj::sched_set(target, id, abi::sched::FIFO, u64::from(level.fifo)) {
            Ok(()) => 0,
            Err(_) => EAGAIN,
        },
        Err(Error::AccessDenied) => EPERM,
        Err(_) => EAGAIN,
    }
}

// ---- A started program's policy (spawn-sched-1) ------------------------
//
// posix_spawnattr_setschedpolicy and -setschedparam (spawn.rs) with
// POSIX_SPAWN_SETSCHEDULER or POSIX_SPAWN_SETSCHEDPARAM: worked out here
// before anything is started (`spawn_level`: EINVAL, and EPERM above
// this program's ceiling, cost no child), given to the child while it
// waits before its first instruction (`give_child`).

/// The level (and FIFO flag) a program posix_spawn starts must be
/// given before it runs (abi::sched::spawned's rules), or None for none
/// - the start as the kernel makes it; EINVAL for a policy or priority
/// that is no use; EPERM if this program may not give it (its ceiling:
/// the kernel's own rule, asked first so that a refusal starts
/// nothing).
///
/// With neither flag (k45-k253-1) the child inherits this process's
/// policy and priority, as POSIX says: one SCHED_GET more for every
/// posix_spawn (two for a real-time caller, the FIFO flag too) - a
/// fair caller's nice the kernel gives the child by itself, so only a
/// real-time caller's start is a stopped one. Never EPERM for that: a
/// caller whose ceiling no longer allows its own priority (lowered by
/// whoever started it) starts its child as the kernel does, rather than
/// not at all.
pub(crate) fn spawn_level(scheduler: bool, param: bool, policy: c_int, priority: c_int) -> Result<Option<Level>, c_int> {
    let inherit = !scheduler && !param;
    // The caller's policy is needed for SETSCHEDPARAM alone and for
    // inheriting; POSIX says the calling process's (not the calling
    // thread's). Its priority too: a niced SCHED_OTHER caller's child
    // keeps the nice, as Linux's (abi::sched::spawned, spawn-sched-2).
    let (caller, caller_fifo) = if scheduler {
        (abi::sched::DEFAULT, false)
    } else {
        let Ok(level) = taaj::sched_get(abi::sched::PROCESS, 0, abi::sched::PRIORITY) else {
            return if inherit { Ok(None) } else { Err(EAGAIN) };
        };
        let caller = abi::sched::priority(level);
        // The flag means something only in the real-time class.
        (caller, abi::sched::posix(caller).is_some() && fifo_of(abi::sched::PROCESS, 0))
    };
    let Some(wanted) = abi::sched::spawned(scheduler, param, policy, i64::from(priority), caller, caller_fifo).map_err(|_| EINVAL)? else {
        return Ok(None);
    };
    // Inheriting, a ceiling the kernel will not say is the kernel's own
    // start, as for a priority it will not say (above) - never a failed
    // posix_spawn for a policy nobody asked for (k45-2, mail 449's nit).
    let Ok(ceiling) = taaj::sched_get(abi::sched::PROCESS, 0, abi::sched::CEILING) else {
        return if inherit { Ok(None) } else { Err(EAGAIN) };
    };
    if !abi::sched::within_ceiling(wanted.priority, abi::sched::priority(ceiling)) {
        return if inherit { Ok(None) } else { Err(EPERM) };
    }
    Ok(Some(Level { level: abi::sched::level(wanted.priority), fifo: wanted.fifo }))
}

/// Gives the child `process` (its handle, with KILL) `level` - every
/// thread of it and those it makes: 0, or EPERM/EAGAIN as `give_to`.
pub(crate) fn give_child(process: u64, level: Level) -> c_int {
    give_to(abi::sched::PROCESS, process, level)
}

// ---- Memory locking (threads-sched-1, POSIX's _POSIX_MEMLOCK) -----------
//
// These check their arguments as Linux does and succeed, but lock
// nothing. Reserved memory (what mmap gives for anonymous memory,
// __taaj_reserve) is never paged out. Since swap-default-1 the heap's
// pieces (swapd's paged objects) can be written to swap, and a mapped
// file's pages can be dropped and read again; mlock keeps neither in
// memory. A secret that must never reach swap belongs in reserved
// memory. Making these real needs the kernel told which ranges stay.

const MCL_CURRENT: c_int = 1;
const MCL_FUTURE: c_int = 2;
const MCL_ONFAULT: c_int = 4;

/// The range `[address, address + length)` does not wrap: EINVAL if it
/// does, as Linux's mlock. (Linux's ENOMEM for a range not mapped is not
/// checked: nothing is locked either way.)
fn range_ok(address: *const core::ffi::c_void, length: usize) -> bool {
    (address as usize).checked_add(length).is_some()
}

/// `mlock(address, length)`: 0 - every page already stays (above).
#[no_mangle]
pub extern "C" fn mlock(address: *const core::ffi::c_void, length: usize) -> c_int {
    if range_ok(address, length) { 0 } else { fail(EINVAL) }
}

/// `munlock(address, length)`.
#[no_mangle]
pub extern "C" fn munlock(address: *const core::ffi::c_void, length: usize) -> c_int {
    if range_ok(address, length) { 0 } else { fail(EINVAL) }
}

/// `mlockall(flags)`: MCL_CURRENT and/or MCL_FUTURE, MCL_ONFAULT only
/// with one of them (Linux's rule); anything else is EINVAL.
#[no_mangle]
pub extern "C" fn mlockall(flags: c_int) -> c_int {
    let known = MCL_CURRENT | MCL_FUTURE | MCL_ONFAULT;
    if flags & !known != 0 || flags & (MCL_CURRENT | MCL_FUTURE) == 0 {
        return fail(EINVAL);
    }
    0
}

/// `munlockall()`.
#[no_mangle]
pub extern "C" fn munlockall() -> c_int {
    0
}
