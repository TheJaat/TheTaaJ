//! Numbers from text, the time, and the parts of a Unix process that
//! TheTaaJ does not have.
//!
//!   __taaj_parse_double, __taaj_parse_float
//!            the work of strtod and strtof (libc/c/stdlib.c)
//!   time, gettimeofday
//!   execvp
//!
//! Turning "0.1" into the nearest double is harder than it looks: the
//! decimal 0.1 has no exact binary value, and finding the closest one
//! takes care (and, for some inputs, arithmetic on numbers far longer
//! than 64 bits). Rust's `core` does it - correctly rounded, always -
//! and needs no operating system to do it. So the C library borrows it.
//!
//! How the answer gets back to C needs care too. This half of the
//! library is built for a target without floating-point registers, and
//! so returns an f64 the way that target does: in a general register.
//! A C caller, built with them, looks for it in XMM0 (or v0). The two
//! would never meet. So these functions return the number's bits as an
//! integer - that every target returns the same way - and C turns the
//! bits back into a double (memcpy, in stdlib.c).

use core::ffi::{c_char, c_int, c_long, CStr};
use core::ptr;
use core::sync::atomic::Ordering;

use crate::errno::{errno, ENOSYS, ERANGE};
use crate::number::{number_length, out_of_range};

/// Reads the number at `text` (after any white space): its value, and
/// where it ended - or None, if no number starts there.
///
/// # Safety
/// `text` must point to a string that ends in a zero byte.
unsafe fn parse<T: core::str::FromStr>(text: *const c_char) -> Option<(T, *const c_char)> {
    // SAFETY: the caller's promise.
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    let start = bytes.iter().take_while(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)).count();
    let length = number_length(&bytes[start..]);
    if length == 0 {
        return None;
    }
    // Only ASCII was matched, so this is text; and everything matched
    // is something Rust's parser reads too.
    let value = core::str::from_utf8(&bytes[start..start + length]).ok()?.parse().ok()?;
    // SAFETY: start + length is within the string.
    Some((value, unsafe { text.add(start + length) }))
}

/// Says where the number ended, if the caller asked.
///
/// # Safety
/// `end` must be null or valid for writing.
unsafe fn tell_end(end: *mut *mut c_char, at: *const c_char) {
    if !end.is_null() {
        // SAFETY: the caller's promise.
        unsafe { end.write(at.cast_mut()) };
    }
}

/// strtod's work: the double's bits.
///
/// # Safety
/// `text` must point to a string that ends in a zero byte; `end` null
/// or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn __taaj_parse_double(text: *const c_char, end: *mut *mut c_char) -> u64 {
    // SAFETY: the caller's promises.
    match unsafe { parse::<f64>(text) } {
        Some((value, at)) => {
            // SAFETY: both point into the same string, at before end.
            let read = unsafe { core::slice::from_raw_parts(text.cast::<u8>(), at.offset_from(text) as usize) };
            if out_of_range(value.is_infinite(), value == 0.0, read) {
                errno.store(ERANGE, Ordering::Relaxed);
            }
            // SAFETY: the caller's promise.
            unsafe { tell_end(end, at) };
            value.to_bits()
        }
        None => {
            // No number: 0, and the end is the start.
            // SAFETY: the caller's promise.
            unsafe { tell_end(end, text) };
            0
        }
    }
}

/// strtof's work: the float's bits. Read straight to a float, not via
/// a double: rounding twice can give a different, wrong, answer.
///
/// # Safety
/// As for `__taaj_parse_double`.
#[no_mangle]
pub unsafe extern "C" fn __taaj_parse_float(text: *const c_char, end: *mut *mut c_char) -> u32 {
    // SAFETY: the caller's promises.
    match unsafe { parse::<f32>(text) } {
        Some((value, at)) => {
            // SAFETY: both point into the same string, at before end.
            let read = unsafe { core::slice::from_raw_parts(text.cast::<u8>(), at.offset_from(text) as usize) };
            if out_of_range(value.is_infinite(), value == 0.0, read) {
                errno.store(ERANGE, Ordering::Relaxed);
            }
            // SAFETY: the caller's promise.
            unsafe { tell_end(end, at) };
            value.to_bits()
        }
        None => {
            // SAFETY: the caller's promise.
            unsafe { tell_end(end, text) };
            0
        }
    }
}

/// time.h's `time_t`: 64 bits on every machine - `long` on the 64-bit
/// ones, `long long` on i686 (K175), so 2038 is no limit there either.
pub type TimeT = i64;

/// `struct timeval`, as sys/time.h declares it: a time_t and a long
/// (12 bytes on i686, the time_t 4-aligned as i386 aligns it).
#[repr(C)]
pub struct Timeval {
    pub(crate) tv_sec: TimeT,
    pub(crate) tv_usec: c_long,
}

/// Seconds and microseconds since 1 January 1970, UTC: the kernel's
/// clock, which the machine's real-time clock set at boot (on a machine
/// without one, 1970 is when the system started).
fn since_epoch() -> (u64, u64) {
    let nanoseconds = taaj::realtime_ns();
    (nanoseconds / 1_000_000_000, nanoseconds % 1_000_000_000 / 1000)
}

/// `time(t)`: seconds since the epoch (see `since_epoch`), also stored in
/// `*t` if `t` is not null.
///
/// # Safety
/// `t` must be null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn time(t: *mut TimeT) -> TimeT {
    let seconds = since_epoch().0 as TimeT;
    if !t.is_null() {
        // SAFETY: the caller's promise.
        unsafe { t.write(seconds) };
    }
    seconds
}

/// `gettimeofday(tv, tz)`: the time of day, as seconds and
/// microseconds since 1970. The time zone, an argument that POSIX itself says to
/// pass as null, is ignored.
///
/// # Safety
/// `tv` must be null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn gettimeofday(tv: *mut Timeval, _tz: *mut u8) -> c_int {
    let (seconds, microseconds) = since_epoch();
    if !tv.is_null() {
        // SAFETY: the caller's promise.
        unsafe { tv.write(Timeval { tv_sec: seconds as TimeT, tv_usec: microseconds as c_long }) };
    }
    0
}

/// `struct timespec`, as time.h declares it: a time_t and a long - 16
/// bytes on the 64-bit machines, 12 on i686.
#[repr(C)]
pub struct Timespec {
    pub(crate) tv_sec: TimeT,
    pub(crate) tv_nsec: c_long,
}

/// The two clocks time.h names: the time of day, and the time since
/// boot.
const CLOCK_REALTIME: c_int = 0;
const CLOCK_MONOTONIC: c_int = 1;
const CLOCK_PROCESS_CPUTIME_ID: c_int = 2;
/// timespec_get's one time base.
const TIME_UTC: c_int = 1;

/// Nanoseconds as a timespec.
pub(crate) fn timespec(nanoseconds: u64) -> Timespec {
    Timespec { tv_sec: (nanoseconds / 1_000_000_000) as TimeT, tv_nsec: (nanoseconds % 1_000_000_000) as c_long }
}

/// `clock_gettime(clock, t)`: the time on CLOCK_REALTIME (since 1970),
/// CLOCK_MONOTONIC (since boot) or CLOCK_PROCESS_CPUTIME_ID (the CPU
/// time this program has used), to the nanosecond. 0, or -1 with
/// errno EINVAL for any other clock.
///
/// # Safety
/// `t` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn clock_gettime(clock: c_int, t: *mut Timespec) -> c_int {
    let nanoseconds = match clock {
        CLOCK_REALTIME => taaj::realtime_ns(),
        CLOCK_MONOTONIC => taaj::monotonic_ns(),
        CLOCK_PROCESS_CPUTIME_ID => taaj::process_cpu_ns(),
        _ => {
            crate::errno::errno.store(crate::errno::EINVAL, core::sync::atomic::Ordering::Relaxed);
            return -1;
        }
    };
    // SAFETY: the caller's promise.
    unsafe { t.write(timespec(nanoseconds)) };
    0
}

/// `clock_getres(clock, t)`: the step of each of clock_gettime's three
/// clocks, a nanosecond: each is counted in nanoseconds from the CPU's
/// counter. `t` may be null (only the clock is checked). 0, or -1 with
/// errno EINVAL for any other clock.
///
/// # Safety
/// `t` must be null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn clock_getres(clock: c_int, t: *mut Timespec) -> c_int {
    if !matches!(clock, CLOCK_REALTIME | CLOCK_MONOTONIC | CLOCK_PROCESS_CPUTIME_ID) {
        crate::errno::errno.store(crate::errno::EINVAL, core::sync::atomic::Ordering::Relaxed);
        return -1;
    }
    if !t.is_null() {
        // SAFETY: the caller's promise.
        unsafe { t.write(timespec(1)) };
    }
    0
}

/// sys/times.h's `struct tms`: processor times in clock ticks.
#[repr(C)]
pub struct Tms {
    tms_utime: c_long,
    tms_stime: c_long,
    tms_cutime: c_long,
    tms_cstime: c_long,
}

/// Nanoseconds as clock ticks (sysconf's _SC_CLK_TCK a second).
fn ticks(nanoseconds: u64) -> c_long {
    (nanoseconds / (1_000_000_000 / abi::TICKS_PER_SECOND as u64)) as c_long
}

/// `times(buffer)`: the processor time this program has used, all its
/// threads together, as tms_utime - the kernel keeps no separate system
/// time, so tms_stime is 0 - and its children's that it waited for as
/// tms_cutime (J122: read from each as it was waited for, spawn.rs;
/// their own, not their children's), tms_cstime 0. Returns the
/// ticks since the system started, which only mean anything as a
/// difference.
///
/// # Safety
/// `buffer` must be null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn times(buffer: *mut Tms) -> c_long {
    if !buffer.is_null() {
        let used = Tms { tms_utime: ticks(taaj::process_cpu_ns()), tms_stime: 0, tms_cutime: ticks(crate::mask::children_ns()), tms_cstime: 0 };
        // SAFETY: the caller's promise.
        unsafe { buffer.write(used) };
    }
    ticks(taaj::monotonic_ns())
}

/// sys/resource.h's struct rusage, as Linux lays it out: two timevals,
/// then fourteen counts.
#[repr(C)]
pub struct Rusage {
    ru_utime: Timeval,
    ru_stime: Timeval,
    counts: [c_long; 14],
}

impl Rusage {
    /// `nanoseconds` of processor time as ru_utime; everything else 0.
    pub(crate) fn of(nanoseconds: u64) -> Rusage {
        // Timevals since k175-6b (a 64-bit time_t and a long, the sizes
        // asserted below); j122-rest-1's `of` built them as arrays -
        // joined in stack-night-1.
        let micros = nanoseconds / 1000;
        let utime = Timeval { tv_sec: (micros / 1_000_000) as TimeT, tv_usec: (micros % 1_000_000) as c_long };
        Rusage { ru_utime: utime, ru_stime: Timeval { tv_sec: 0, tv_usec: 0 }, counts: [0; 14] }
    }
}

// The sizes time.h, sys/time.h and sys/resource.h give (clang's for
// each target, k175-6b): a timespec and a timeval are a 64-bit time_t
// and a long - 16 bytes on the 64-bit machines, 12 on i686, where the
// time_t is 4-aligned; struct rusage is two of them and 14 longs. On
// ARMv7 and RV32 (k175-armv7-2, k175-rv32-2) the time_t is 8-aligned:
// 16 each, rusage 88.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    core::mem::size_of::<Timespec>() == 16
        && core::mem::size_of::<Timeval>() == 16
        && core::mem::size_of::<Rusage>() == 144
);
#[cfg(target_arch = "x86")]
const _: () = assert!(
    core::mem::size_of::<Timespec>() == 12
        && core::mem::offset_of!(Timespec, tv_nsec) == 8
        && core::mem::size_of::<Timeval>() == 12
        && core::mem::size_of::<Rusage>() == 80
);
// RV32 and ARMv7 (k175-rv32-2): the time_t 8-aligned, so a timespec is
// 16 there too, and struct rusage 2 x 16 + 14 x 4 = 88 (clang's).
#[cfg(all(target_pointer_width = "32", not(target_arch = "x86")))]
const _: () = assert!(
    core::mem::size_of::<Timespec>() == 16
        && core::mem::offset_of!(Timespec, tv_nsec) == 8
        && core::mem::size_of::<Timeval>() == 16
        && core::mem::size_of::<Rusage>() == 88
);

const RUSAGE_SELF: c_int = 0;
const RUSAGE_CHILDREN: c_int = -1;
const RUSAGE_THREAD: c_int = 1;

/// `getrusage(who, usage)`: what a program has used. For RUSAGE_SELF,
/// the processor time of all its threads as ru_utime (the kernel's
/// CPU-time clock, as `times` and `clock`), the kernel keeping no
/// separate system time (ru_stime 0); RUSAGE_THREAD says the same - the
/// kernel counts a process's time, not a thread's. RUSAGE_CHILDREN: the
/// processor time of the children waited for (J122, as `times`' tms_
/// cutime). The counts after the times
/// (memory, faults, switches) are not kept either: 0. 0, or -1 with
/// EINVAL for any other `who`.
///
/// # Safety
/// `usage` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn getrusage(who: c_int, usage: *mut Rusage) -> c_int {
    let used = match who {
        RUSAGE_SELF | RUSAGE_THREAD => taaj::process_cpu_ns(),
        RUSAGE_CHILDREN => crate::mask::children_ns(),
        _ => {
            errno.store(crate::errno::EINVAL, Ordering::Relaxed);
            return -1;
        }
    };
    // SAFETY: the caller's promise.
    unsafe { usage.write(Rusage::of(used)) };
    0
}

/// `timespec_get(t, base)`: C11's clock_gettime(CLOCK_REALTIME, t).
/// Returns `base` if it is TIME_UTC, the only one; else 0.
///
/// # Safety
/// `t` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn timespec_get(t: *mut Timespec, base: c_int) -> c_int {
    if base != TIME_UTC {
        return 0;
    }
    // SAFETY: the caller's promise.
    unsafe { t.write(timespec(taaj::realtime_ns())) };
    base
}

/// `clock()`: the processor time this program has used, all its
/// threads together, in microseconds (CLOCKS_PER_SEC): the kernel's
/// CPU-time clock (journal entry 114). Until then it was the time since
/// boot, which counted every other program's time too.
#[no_mangle]
pub extern "C" fn clock() -> c_long {
    (taaj::process_cpu_ns() / 1000) as c_long
}

/// `nanosleep(wanted, left)`: sleeps for at least `*wanted` - unless a
/// signal handler runs meanwhile: then -1 with EINTR, and the time not
/// slept in `*left`. 0, or -1 with EINVAL if the time is negative or its
/// nanoseconds are not below a second.
///
/// The end is now plus `wanted`, on the monotonic clock, and the kernel
/// sleeps until then (SLEEP_UNTIL): to the nanosecond its one-shot timer
/// gives, not to the next 10 ms tick, as before journal entry 128.
///
/// # Safety
/// `wanted` must be valid for reading, `left` null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn nanosleep(wanted: *const Timespec, left: *mut Timespec) -> c_int {
    // SAFETY: the caller's promise.
    let wanted = unsafe { wanted.read() };
    if wanted.tv_sec < 0 || !(0..1_000_000_000).contains(&wanted.tv_nsec) {
        return crate::descriptors::fail(crate::errno::EINVAL);
    }
    let length = (wanted.tv_sec as u64).saturating_mul(1_000_000_000).saturating_add(wanted.tv_nsec as u64);
    let end = taaj::monotonic_ns().saturating_add(length);
    let whole = sleep_until(end);
    if !left.is_null() {
        let rest = end.saturating_sub(taaj::monotonic_ns());
        let rest = if whole { 0 } else { rest };
        // SAFETY: the caller's promise, and it is not null.
        unsafe { left.write(timespec(rest)) };
    }
    if whole { 0 } else { crate::descriptors::fail(crate::errno::EINTR) }
}

/// Sleeps until the time since boot is at least `end` nanoseconds.
/// False if a signal's handler ran first, and the sleep was cut short.
/// The kernel sleeps to that nanosecond (SLEEP_UNTIL, journal entry
/// 128), as far as its timer can; it used to be to the tick after.
pub(crate) fn sleep_until(end: u64) -> bool {
    taaj::sleep_until_ns(end)
}

/// `sched_yield()`: lets the kernel run something else now.
#[no_mangle]
pub extern "C" fn sched_yield() -> c_int {
    taaj::yield_now();
    0
}

/// `getpid()`: the kernel's number for this process.
#[no_mangle]
pub extern "C" fn getpid() -> c_int {
    taaj::process_id() as c_int
}

// sysconf's questions, with Linux's numbers (unistd.h says the same).
const SC_ARG_MAX: c_int = 0;
const SC_CLK_TCK: c_int = 2;
const SC_OPEN_MAX: c_int = 4;
const SC_PAGESIZE: c_int = 30;
const SC_NPROCESSORS_CONF: c_int = 83;
const SC_NPROCESSORS_ONLN: c_int = 84;
const SC_GETPW_R_SIZE_MAX: c_int = 70;
const SC_HOST_NAME_MAX: c_int = 180;
const SC_TTY_NAME_MAX: c_int = 72;
const SC_IOV_MAX: c_int = 60;
const SC_SYMLOOP_MAX: c_int = 173;

/// The longest name gethostname gives, without its zero (utsname's 65
/// bytes, less it).
const HOST_NAME_MAX: c_long = 64;

/// `sysconf(name)`: a few facts about the system. The page size is the
/// kernel's (K161). The processors are those the calling thread may run
/// on - every CPU there is, unless it was told fewer (sched_setaffinity):
/// what a program can use, as Rust's std asks (J15). (It said 1 while a
/// program had one thread.) -1 with EINVAL for a question not answered
/// here.
#[no_mangle]
pub extern "C" fn sysconf(name: c_int) -> c_long {
    match name {
        SC_PAGESIZE => page_size() as c_long,
        // POSIX's least: a C program cannot start another yet anyway.
        SC_ARG_MAX => 4096,
        SC_CLK_TCK => abi::TICKS_PER_SECOND as c_long,
        SC_OPEN_MAX => crate::descriptors::OPEN_MAX as c_long,
        SC_NPROCESSORS_CONF | SC_NPROCESSORS_ONLN => match taaj::sched_get(abi::sched::THREAD, 0, abi::sched::AFFINITY) {
            Ok(mask) => mask.count_ones().max(1) as c_long,
            Err(_) => 1,
        },
        SC_HOST_NAME_MAX => HOST_NAME_MAX,
        // The room ttyname_r needs, with its zero: glibc's 32, more
        // than "/dev/tty", the one name it gives (unix.c). CPython's
        // os.ttyname asks it whenever there is a ttyname_r (cmake-2
        // gave one), and did not build without it (python-tty-1).
        SC_TTY_NAME_MAX => 32,
        // readv's and writev's most buffers (sys/uio.h's IOV_MAX).
        // CPython's asyncio asks it as it is imported: without it
        // `import asyncio` - and so unittest.mock, doctest and pdb -
        // failed (k264-1).
        SC_IOV_MAX => crate::descriptors::IOV_MAX as c_long,
        // Symbolic links followed in one path, as the file service
        // follows them (sys/param.h's MAXSYMLINKS, limits.h's
        // SYMLOOP_MAX): Qt's time zones ask it (qt-1).
        SC_SYMLOOP_MAX => 40,
        // There is no user entry to need room (pwd.h): no limit, which
        // sysconf says by -1 with errno left as it was.
        SC_GETPW_R_SIZE_MAX => -1,
        _ => crate::descriptors::fail(crate::errno::EINVAL),
    }
}

// pathconf's questions, with Linux's numbers (unistd.h says the same).
const PC_LINK_MAX: c_int = 0;
const PC_MAX_CANON: c_int = 1;
const PC_MAX_INPUT: c_int = 2;
const PC_NAME_MAX: c_int = 3;
const PC_PATH_MAX: c_int = 4;
const PC_PIPE_BUF: c_int = 5;
const PC_CHOWN_RESTRICTED: c_int = 6;
const PC_NO_TRUNC: c_int = 7;
const PC_VDISABLE: c_int = 8;

/// What every file system TheTaaJ has allows (J40: libc++'s filesystem
/// asks PATH_MAX). The same for any path: limits.h's. No links, so a
/// file has one name. A name too long is refused, not cut (NO_TRUNC). A
/// pipe's writes are whole up to a message's data.
fn path_limit(name: c_int) -> c_long {
    match name {
        PC_LINK_MAX => 1,
        PC_MAX_CANON | PC_MAX_INPUT => 255,
        PC_NAME_MAX => crate::descriptors::NAME_MAX as c_long,
        PC_PATH_MAX => crate::descriptors::PATH_MAX as c_long,
        // A write of up to one stream message's data is one message,
        // so it is never split (POSIX's least is 512).
        PC_PIPE_BUF => abi::stream::DATA_MAX as c_long,
        PC_CHOWN_RESTRICTED | PC_NO_TRUNC => 1,
        PC_VDISABLE => 0,
        _ => crate::descriptors::fail(crate::errno::EINVAL),
    }
}

/// `pathconf(path, name)`: a limit of the file system `path` is on.
/// Every one TheTaaJ has gives the same answers (`path_limit`); the path
/// itself is not looked at.
#[no_mangle]
pub extern "C" fn pathconf(_path: *const c_char, name: c_int) -> c_long {
    path_limit(name)
}

/// `fpathconf(fd, name)`: the same, for an open file.
#[no_mangle]
pub extern "C" fn fpathconf(_fd: c_int, name: c_int) -> c_long {
    path_limit(name)
}

/// `getpagesize()`: sysconf(_SC_PAGESIZE), the old way of asking.
#[no_mangle]
pub extern "C" fn getpagesize() -> c_int {
    page_size() as c_int
}

/// The page size, asked of the kernel (K161): 4096 on both CPUs today,
/// more on an AArch64 kernel with bigger pages.
pub fn page_size() -> usize {
    taaj::page_size() as usize
}

/// `fork()`: copying a running program is not how TheTaaJ starts
/// programs: a new one is started from its file, as a new process
/// (posix_spawn, in spawn.rs). -1, ENOSYS.
#[no_mangle]
pub extern "C" fn fork() -> c_int {
    crate::descriptors::fail(ENOSYS)
}

/// `setsid()`: a new session, with the caller its leader. Each process
/// is taken to be its own session already (getsid): its number, as
/// POSIX's setsid returns the new one's.
#[no_mangle]
pub extern "C" fn setsid() -> c_int {
    getpid()
}

/// `setpgid(process, group)`: a process's group. Each process is its own
/// group here: making a process (0, or its own number) the leader of its
/// own (0, or the same number) succeeds, as does a child of posix_spawn
/// put in the group it is in; anything else is EPERM (the kernel moves
/// no process between groups).
#[no_mangle]
pub extern "C" fn setpgid(process: c_int, group: c_int) -> c_int {
    let me = getpid();
    let process = if process == 0 { me } else { process };
    let group = if group == 0 { process } else { group };
    // A child of posix_spawn put where it already is (k45-tty-1's review:
    // a job-control shell's setpgid(child, group) after SETPGROUP).
    if (process == me && group == me) || crate::spawn::group_of(process) == Some(group) {
        0
    } else {
        crate::descriptors::fail(crate::errno::EPERM)
    }
}

/// `setuid(uid)`, `setgid(gid)`: there are no users or groups yet (K108):
/// every program is 0, and becoming 0 succeeds; any other is EPERM.
#[no_mangle]
pub extern "C" fn setuid(uid: u32) -> c_int {
    if uid == 0 {
        0
    } else {
        crate::descriptors::fail(crate::errno::EPERM)
    }
}

#[no_mangle]
pub extern "C" fn setgid(gid: u32) -> c_int {
    if gid == 0 {
        0
    } else {
        crate::descriptors::fail(crate::errno::EPERM)
    }
}

/// `chroot(path)`: TheTaaJ gives a program the files it may see by its
/// namespace (namespace.rs), not by a new root: -1, ENOSYS.
#[no_mangle]
pub extern "C" fn chroot(_path: *const c_char) -> c_int {
    crate::descriptors::fail(ENOSYS)
}

/// `getsid(process)`: the session a process is in. TheTaaJ has no
/// sessions (or process groups): each process is taken to be its own,
/// so the answer is its number.
#[no_mangle]
pub extern "C" fn getsid(process: c_int) -> c_int {
    if process == 0 {
        getpid()
    } else {
        process
    }
}

/// `getpgid(process)`: the process group a process is in - its own, as
/// for getsid; for a child of posix_spawn its group (k45-tty-1): the one
/// POSIX_SPAWN_SETPGROUP started it in, else this program's (getpgrp).
#[no_mangle]
pub extern "C" fn getpgid(process: c_int) -> c_int {
    crate::spawn::group_of(process).unwrap_or_else(|| getsid(process))
}

/// `getpgrp()`: the caller's process group: itself.
#[no_mangle]
pub extern "C" fn getpgrp() -> c_int {
    getpid()
}

/// `getppid()`: TheTaaJ does not tell a process which program started
/// it: 0, as Linux says of a parent outside the caller's view.
#[no_mangle]
pub extern "C" fn getppid() -> c_int {
    0
}

/// `setgroups(count, groups)`: the supplementary groups. TheTaaJ has no
/// groups (users and their groups come with K108): none is what every
/// program has, so asking for none succeeds, and any is refused (EPERM).
#[no_mangle]
pub extern "C" fn setgroups(count: usize, _groups: *const u32) -> c_int {
    if count == 0 {
        0
    } else {
        crate::descriptors::fail(crate::errno::EPERM)
    }
}

/// `gethostname(name, size)`: the machine's name, which is "taaj" -
/// there is no way to name it anything else yet. 0; or -1 with
/// ENAMETOOLONG if it does not fit with its zero.
///
/// # Safety
/// `name` must be valid for writing `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn gethostname(name: *mut c_char, size: usize) -> c_int {
    let host = b"taaj\0";
    if size < host.len() {
        return crate::descriptors::fail(crate::errno::ENAMETOOLONG);
    }
    // SAFETY: the caller's promise: `size` writable bytes, and it fits.
    unsafe { ptr::copy_nonoverlapping(host.as_ptr().cast::<c_char>(), name, host.len()) };
    0
}

/// sys/utsname.h's `struct utsname`: five strings of 65 bytes.
#[repr(C)]
pub struct Utsname {
    sysname: [c_char; 65],
    nodename: [c_char; 65],
    release: [c_char; 65],
    version: [c_char; 65],
    machine: [c_char; 65],
}

/// The CPU's name, as `uname -m` says it elsewhere.
#[cfg(target_arch = "aarch64")]
const MACHINE: &[u8] = b"aarch64";
#[cfg(target_arch = "riscv64")]
const MACHINE: &[u8] = b"riscv64";
#[cfg(target_arch = "x86")]
const MACHINE: &[u8] = b"i686";
#[cfg(target_arch = "s390x")]
const MACHINE: &[u8] = b"s390x";
#[cfg(target_arch = "mips64")]
const MACHINE: &[u8] = b"mips64";
#[cfg(target_arch = "sparc64")]
const MACHINE: &[u8] = b"sparc64";
#[cfg(target_arch = "powerpc64")]
const MACHINE: &[u8] = b"ppc64le";
#[cfg(target_arch = "arm")]
const MACHINE: &[u8] = b"armv7l";
#[cfg(target_arch = "riscv32")]
const MACHINE: &[u8] = b"riscv32";
/// Linux's name for it, as `uname -m` there says (K170, k170-loong-1).
#[cfg(target_arch = "loongarch64")]
const MACHINE: &[u8] = b"loongarch64";
#[cfg(not(any(target_arch = "aarch64", target_arch = "riscv64", target_arch = "x86", target_arch = "s390x", target_arch = "mips64", target_arch = "sparc64", target_arch = "powerpc64", target_arch = "arm", target_arch = "riscv32", target_arch = "loongarch64")))]
const MACHINE: &[u8] = b"x86_64";

/// `uname(out)`: what system this is (see sys/utsname.h). LLVM asks it
/// for the version of the system it runs on.
///
/// # Safety
/// `out` must be null or point to a writable `struct utsname`.
#[no_mangle]
pub unsafe extern "C" fn uname(out: *mut Utsname) -> c_int {
    if out.is_null() {
        return crate::descriptors::fail(crate::errno::EFAULT);
    }
    fn field(text: &[u8]) -> [c_char; 65] {
        let mut field = [0; 65];
        for (to, &from) in field.iter_mut().zip(text) {
            *to = from as c_char;
        }
        field
    }
    let name = Utsname {
        sysname: field(b"TheTaaJ"),
        nodename: field(b"taaj"),
        release: field(b"0.6"),
        version: field(b"TheTaaJ"),
        machine: field(MACHINE),
    };
    // SAFETY: the caller's promise: `out` points to a writable utsname.
    unsafe { out.write(name) };
    0
}

/// sys/resource.h's `struct rlimit`.
#[repr(C)]
pub struct Rlimit {
    pub(crate) current: u64,
    pub(crate) maximum: u64,
}

const RLIM_INFINITY: u64 = u64::MAX;
const RLIMIT_DATA: c_int = 2;
const RLIMIT_NOFILE: c_int = 7;
const RLIMIT_AS: c_int = 9;

/// `getrlimit(resource, limit)`: how much of something this program may
/// use. Descriptors: the library's table of 256. Memory (RLIMIT_AS and
/// RLIMIT_DATA, the same thing here): the kernel's memory limit for this
/// process (MEMORY_LIMIT). Nothing else has a limit: the stack is the
/// size the program asked for when it was linked (the kernel reads it
/// from the ELF file). Those are "infinite" here, as Linux says of a
/// limit nobody set.
///
/// # Safety
/// `limit` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn getrlimit(resource: c_int, limit: *mut Rlimit) -> c_int {
    let (current, maximum) = match resource {
        RLIMIT_NOFILE => (crate::descriptors::OPEN_MAX as u64, crate::descriptors::OPEN_MAX as u64),
        RLIMIT_AS | RLIMIT_DATA => {
            let bytes = taaj::memory_limit(0);
            (bytes, bytes)
        }
        0..=15 => (RLIM_INFINITY, RLIM_INFINITY),
        _ => return crate::descriptors::fail(crate::errno::EINVAL),
    };
    // SAFETY: the caller's promise.
    unsafe { limit.write(Rlimit { current, maximum }) };
    0
}

/// `setrlimit(resource, limit)`: memory's limit can be lowered (and
/// then programs this one starts get it too), never raised - EPERM.
/// The other limits cannot be changed: asking for what they already are
/// succeeds, anything else is EPERM.
///
/// # Safety
/// `limit` must be valid for reading.
#[no_mangle]
pub unsafe extern "C" fn setrlimit(resource: c_int, limit: *const Rlimit) -> c_int {
    let mut now = Rlimit { current: 0, maximum: 0 };
    // SAFETY: `now` is writable.
    if unsafe { getrlimit(resource, &mut now) } != 0 {
        return -1;
    }
    // SAFETY: the caller's promise.
    let wanted = unsafe { limit.read() };
    if resource == RLIMIT_AS || resource == RLIMIT_DATA {
        if wanted.current > wanted.maximum {
            return crate::descriptors::fail(crate::errno::EINVAL);
        }
        if wanted.current > now.current {
            return crate::descriptors::fail(crate::errno::EPERM);
        }
        // Rounded down to whole pages by the kernel, at least one: a page
        // of this machine's (K161) - with 16 KiB pages a floor of 4096
        // was rounded down to no page at all, and nothing more could be
        // touched.
        taaj::memory_limit(wanted.current.max(page_size() as u64));
        return 0;
    }
    if wanted.current == now.current && wanted.maximum == now.maximum {
        0
    } else {
        crate::descriptors::fail(crate::errno::EPERM)
    }
}

/// `usleep(microseconds)`: nanosleep, in microseconds.
#[no_mangle]
pub extern "C" fn usleep(microseconds: u32) -> c_int {
    let wanted = Timespec {
        tv_sec: (microseconds / 1_000_000) as TimeT,
        tv_nsec: ((microseconds % 1_000_000) * 1000) as c_long,
    };
    // SAFETY: `wanted` is readable, and no time is left to be told.
    unsafe { nanosleep(&wanted, ptr::null_mut()) }
}
