//! J59's POSIX synchronisation (journal entry 253): unnamed semaphores
//! (`semaphore.h`), barriers and spin locks - all in user mode on the
//! futex calls, as the mutexes and conditions in threads.rs are.
//!
//! A semaphore always waits with the shared futex calls (K211): one in
//! a memory object two programs map (`sem_init`'s `pshared`) is woken
//! by either, and one in a program's own memory is its own, as before.
//!
//! Named semaphores (`sem_open`, semopen-1): the name's checks, the
//! flags, this process's table of open names and the creator's "ready"
//! handshake are named.rs's (host-tested); the memory a name stands for
//! comes from one seam, `shm_object` (named-sem-1): TheJat-WSL's `/shm`
//! (shm-idl-1 - the file service's SHM_OPEN, libc's shm_open and
//! mmap(MAP_SHARED) of one), so two programs that open one name share
//! one semaphore.

use core::ffi::{c_char, c_int, c_uint};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::descriptors::fail;
use crate::errno::{EAGAIN, EBUSY, EEXIST, EINTR, EINVAL, EMFILE, ENAMETOOLONG, ENOENT, EOVERFLOW, ETIMEDOUT};
use crate::named::{self, NameError, TableError};
use crate::threads::{ns_at_realtime, pthread_testcancel, Timespec};

/// The most a semaphore counts to: SEM_VALUE_MAX.
pub const SEM_VALUE_MAX: u32 = i32::MAX as u32;

/// sem_t: [the count][how many sleep waiting for it to rise].
#[repr(C)]
pub struct Semaphore {
    value: AtomicU32,
    sleepers: AtomicU32,
}

/// # Safety
/// `sem` must point to a writable sem_t.
#[no_mangle]
pub unsafe extern "C" fn sem_init(sem: *mut Semaphore, _shared: c_int, value: c_uint) -> c_int {
    if value > SEM_VALUE_MAX {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise.
    unsafe { sem.write(Semaphore { value: AtomicU32::new(value), sleepers: AtomicU32::new(0) }) };
    0
}

#[no_mangle]
pub extern "C" fn sem_destroy(_sem: *mut Semaphore) -> c_int {
    0
}

/// Takes one if the count is above 0.
fn try_take(sem: &Semaphore) -> bool {
    let mut value = sem.value.load(Ordering::Relaxed);
    while value > 0 {
        match sem.value.compare_exchange_weak(value, value - 1, Ordering::Acquire, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(now) => value = now,
        }
    }
    false
}

/// Waits for the count to be above 0 and takes one; `deadline` in the
/// monotonic clock's nanoseconds, 0 for none. -1 with EINTR if a
/// signal's handler ran on this thread meanwhile that ends the wait by
/// `rule` (eintr-1, interrupt.rs): sem_wait's restarts after a handler
/// with SA_RESTART, sem_timedwait's never does.
fn take(sem: &Semaphore, deadline: u64, rule: crate::interrupt::Rule) -> c_int {
    let unless = crate::interrupt::Unless::now(rule);
    pthread_testcancel();
    loop {
        if try_take(sem) {
            return 0;
        }
        // Counted before the sleep, so a post that comes in between sees
        // a sleeper and wakes it; the sleep itself does not begin if the
        // count is no longer 0.
        sem.sleepers.fetch_add(1, Ordering::SeqCst);
        let slept = taaj::futex_wait_shared_once(&sem.value, 0, deadline); // a cancel cuts it short (J59)
        sem.sleepers.fetch_sub(1, Ordering::SeqCst);
        pthread_testcancel(); // cancelled while waiting (J59)
        match slept {
            Err(taaj::Error::TimedOut) => return if try_take(sem) { 0 } else { fail(ETIMEDOUT) },
            Err(taaj::Error::Interrupted) if unless.ran() => return if try_take(sem) { 0 } else { fail(EINTR) },
            _ => {}
        }
    }
}

/// # Safety
/// `sem` must point to a semaphore from sem_init.
#[no_mangle]
pub unsafe extern "C" fn sem_wait(sem: *mut Semaphore) -> c_int {
    // SAFETY: the caller's promise.
    take(unsafe { &*sem }, 0, crate::interrupt::Rule::Restartable)
}

/// # Safety
/// As sem_wait; `deadline` must point to a timespec (CLOCK_REALTIME).
#[no_mangle]
pub unsafe extern "C" fn sem_timedwait(sem: *mut Semaphore, deadline: *const Timespec) -> c_int {
    // SAFETY: the caller's promise.
    let sem = unsafe { &*sem };
    if try_take(sem) {
        return 0; // POSIX: the deadline is not looked at if it can be had
    }
    // SAFETY: the caller's promise.
    let Some(at) = ns_at_realtime(unsafe { &*deadline }) else { return fail(EINVAL) };
    if at <= taaj::monotonic_ns() {
        return fail(ETIMEDOUT);
    }
    take(sem, at, crate::interrupt::Rule::Always)
}

/// # Safety
/// As sem_wait.
#[no_mangle]
pub unsafe extern "C" fn sem_trywait(sem: *mut Semaphore) -> c_int {
    // SAFETY: the caller's promise.
    if try_take(unsafe { &*sem }) { 0 } else { fail(EAGAIN) }
}

/// # Safety
/// As sem_wait.
#[no_mangle]
pub unsafe extern "C" fn sem_post(sem: *mut Semaphore) -> c_int {
    // SAFETY: the caller's promise.
    let sem = unsafe { &*sem };
    let mut value = sem.value.load(Ordering::Relaxed);
    loop {
        if value >= SEM_VALUE_MAX {
            return fail(EOVERFLOW);
        }
        match sem.value.compare_exchange_weak(value, value + 1, Ordering::Release, Ordering::Relaxed) {
            Ok(_) => break,
            Err(now) => value = now,
        }
    }
    if sem.sleepers.load(Ordering::SeqCst) > 0 {
        taaj::futex_wake_shared(&sem.value, 1);
    }
    0
}

/// # Safety
/// As sem_wait; `value` must point to a writable int.
#[no_mangle]
pub unsafe extern "C" fn sem_getvalue(sem: *mut Semaphore, value: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *value = (*sem).value.load(Ordering::Relaxed) as c_int };
    0
}

// ---- named semaphores (semopen-1) --------------------------------------

// named.rs's Object begins as a sem_t: what sem_open returns is used by
// sem_wait and the rest as any other semaphore.
const _: () = assert!(core::mem::size_of::<Semaphore>() == 8 && named::OBJECT_SIZE >= 8);

/// The names this process has open (named::Table), under `NAMES_LOCK`.
struct Names(core::cell::UnsafeCell<named::Table<NAMES_MOST>>);
// SAFETY: reached only with NAMES_LOCK held (`with_names`).
unsafe impl Sync for Names {}
/// How many names one process may have open at once: Linux has no such
/// limit - EMFILE past it. As many as `/shm` keeps names (256), so a
/// process may use all of them: 32 was too few for CPython's
/// multiprocessing, five semaphores to a process pool, whose tests keep
/// the pools of failed set-ups alive (k264-4: 36 EMFILE in
/// test_concurrent_futures). The table is 68 KiB of zeroed data
/// (272 bytes a name).
const NAMES_MOST: usize = 256;
static NAMES: Names = Names(core::cell::UnsafeCell::new(named::Table::new()));

struct NamesLock(core::cell::UnsafeCell<crate::threads::PthreadMutex>);
// SAFETY: a mutex, made to be shared; reached only through lock/unlock.
unsafe impl Sync for NamesLock {}
static NAMES_LOCK: NamesLock = NamesLock(core::cell::UnsafeCell::new(crate::threads::PthreadMutex::new()));

/// How many sem_unlinks have taken a name out of the table (`forget`):
/// changed only with NAMES_LOCK held, which orders it, so Relaxed. A
/// sem_open that maps with the lock dropped reads it before and after:
/// if it moved, the name may have been unlinked meanwhile and the object
/// mapped may be the old one, so it is kept unnamed (semopen-2). Wraps
/// only after 2^32 unlinks inside one open's few instructions.
static UNLINKS: AtomicUsize = AtomicUsize::new(0);

/// `f` with the table, the lock held - only for the table's own steps,
/// never across a wait or a call to another program (semopen-2: it was
/// held across await_ready's up to 1 s, stopping every other sem_open,
/// sem_close and sem_unlink of the process).
fn with_names<R>(f: impl FnOnce(&mut named::Table<NAMES_MOST>) -> R) -> R {
    // SAFETY: a mutex made by PthreadMutex::new, never destroyed.
    unsafe { crate::threads::pthread_mutex_lock(NAMES_LOCK.0.get()) };
    // SAFETY: the lock is held, so this is the table's only reference.
    let result = f(unsafe { &mut *NAMES.0.get() });
    // SAFETY: held by this thread, just above.
    unsafe { crate::threads::pthread_mutex_unlock(NAMES_LOCK.0.get()) };
    result
}

/// Where a semaphore's name is kept in `/shm`: "sem." before it, as
/// Linux keeps it in /dev/shm - so a semaphore and a shared memory
/// object (shm_open) of the same name are two things, and the longest
/// name (named::NAME_LONGEST) is still a name /shm takes (255 bytes).
const SHM_PREFIX: &[u8] = b"/sem.";

/// "/sem.NAME" and its NUL, for shm_open and shm_unlink.
type ShmPath = [u8; SHM_PREFIX.len() + named::NAME_LONGEST + 1];

/// `name` (named::check_name's: no '/', not too long) as its path in
/// `/shm`.
fn shm_path(name: &[u8]) -> ShmPath {
    let mut path = [0; SHM_PREFIX.len() + named::NAME_LONGEST + 1];
    path[..SHM_PREFIX.len()].copy_from_slice(SHM_PREFIX);
    path[SHM_PREFIX.len()..SHM_PREFIX.len() + name.len()].copy_from_slice(name);
    path
}

// mmap.c's (libc/c): shm_open's objects are mapped there (map_shm).
extern "C" {
    fn mmap(address: *mut core::ffi::c_void, length: usize, protection: c_int, flags: c_int, fd: c_int, offset: i64) -> *mut core::ffi::c_void;
    fn munmap(address: *mut core::ffi::c_void, length: usize) -> c_int;
}

/// sys/mman.h's and fcntl.h's values.
const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const MAP_SHARED: c_int = 1;
const O_RDWR: c_int = 2;
const O_CREAT: c_int = 0o100;
const O_EXCL: c_int = 0o200;

/// How many times shm_object opens again when a name goes and comes
/// back between its steps (another program's sem_unlink and sem_open):
/// each round is a few requests to the file service, so a name that
/// does that this often is being fought over - EAGAIN, try later.
const SHM_ROUNDS: u32 = 16;

/// The one place a name becomes memory (named-sem-1): `name`'s object
/// in `/shm` (`shm_path`), made if `create` - and only if it isn't there
/// when `exclusive` (EEXIST) - with `mode`, `size` bytes, mapped shared,
/// read and write. Ok((address, made here)). ENOENT for a name not there
/// without `create`.
///
/// "Made here" is an O_CREAT|O_EXCL open's success, so exactly one
/// program is the creator and sets the count (named::publish); a
/// plain O_CREAT tries that first, and on EEXIST opens what is there.
///
/// Creator and opener both size the object: /shm sizes an object once
/// and the same size again is that object (fileserver::shm), and mmap
/// refuses an object with no size (ENXIO). So an opener that comes
/// between the creator's shm_open and its ftruncate sizes it itself and
/// maps it at once - zeros, `ready` 0 - and named::await_ready waits for
/// the creator's count; nobody ever sees a count not yet set.
fn shm_object(name: &[u8], create: bool, exclusive: bool, mode: c_uint, size: usize) -> Result<(*mut u8, bool), c_int> {
    let path = shm_path(name);
    let path = path.as_ptr().cast::<c_char>();
    let last = || crate::errno::errno.load(Ordering::Relaxed);
    for _ in 0..SHM_ROUNDS {
        let mut made = false;
        let mut fd = -1;
        if create {
            // SAFETY: `path` ends in a zero byte (shm_path).
            fd = unsafe { crate::shm::shm_open(path, O_RDWR | O_CREAT | O_EXCL, mode) };
            made = fd >= 0;
            if !made && (exclusive || last() != EEXIST) {
                return Err(last());
            }
        }
        if !made {
            // SAFETY: as above.
            fd = unsafe { crate::shm::shm_open(path, O_RDWR, 0) };
            if fd < 0 {
                match last() {
                    // Unlinked since the O_EXCL open found it: make it again.
                    ENOENT if create => continue,
                    error => return Err(error),
                }
            }
        }
        let mapped = size_and_map(fd, size);
        crate::descriptors::close(fd); // the mapping keeps the object (mmap.c)
        match mapped {
            Ok(memory) => return Ok((memory, made)),
            // Ours, never published: the name is taken out again, or
            // every later opener of it would wait for a count that never
            // comes (EAGAIN) until someone unlinked it.
            Err(error) if made => {
                // SAFETY: as above.
                unsafe { crate::shm::shm_unlink(path) };
                return Err(error);
            }
            // Its maker gave it up (unlinked before anyone sized it):
            // make it ourselves, or say it is not there.
            Err(EINVAL) if create => continue,
            Err(EINVAL) => return Err(ENOENT),
            Err(error) => return Err(error),
        }
    }
    Err(EAGAIN)
}

/// An open /shm descriptor's object sized `size` (or found that size
/// already) and mapped shared, read and write. EINVAL: the object was
/// removed before anyone sized it (shm.rs's ftruncate). Another size:
/// a shared memory object some program made under this name with
/// shm_open, not a semaphore - EINVAL too.
fn size_and_map(fd: c_int, size: usize) -> Result<*mut u8, c_int> {
    if crate::status::ftruncate(fd, size as i64) != 0 {
        return Err(match crate::errno::errno.load(Ordering::Relaxed) {
            crate::errno::ENOTSUP => EINVAL,
            error => error,
        });
    }
    // SAFETY: a fresh mapping, at no fixed place: nothing of ours moved.
    let memory = unsafe { mmap(core::ptr::null_mut(), size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) };
    if memory as isize == -1 {
        return Err(crate::errno::errno.load(Ordering::Relaxed));
    }
    Ok(memory.cast())
}

/// A named semaphore's memory given back.
fn shm_unmap(address: *mut u8, size: usize) {
    // SAFETY: an address shm_object mapped with `size`, mapped still:
    // the table hands each out once to be unmapped.
    unsafe { munmap(address.cast(), size) };
}

/// The name taken out of `/shm`: those that have it open keep it.
fn shm_unlink(name: &[u8]) -> Result<(), c_int> {
    let path = shm_path(name);
    // SAFETY: `path` ends in a zero byte (shm_path).
    if unsafe { crate::shm::shm_unlink(path.as_ptr().cast()) } == 0 {
        Ok(())
    } else {
        Err(crate::errno::errno.load(Ordering::Relaxed))
    }
}

/// A C string's bytes, without its NUL, read no further than a name may
/// be (with its '/' and one more, to tell "too long"). None for null.
///
/// # Safety
/// `name` is null or a NUL-terminated string.
unsafe fn name_bytes<'a>(name: *const c_char) -> Option<&'a [u8]> {
    if name.is_null() {
        return None;
    }
    let most = named::NAME_LONGEST + 2;
    let mut length = 0;
    // SAFETY: the caller's promise: readable up to and with its NUL, and
    // the loop stops at the NUL or `most`, whichever comes first.
    while length < most && unsafe { *name.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: as above: `length` bytes were just read.
    Some(unsafe { core::slice::from_raw_parts(name.cast::<u8>(), length) })
}

fn name_errno(error: NameError) -> c_int {
    match error {
        NameError::Invalid => EINVAL,
        NameError::TooLong => ENAMETOOLONG,
    }
}

fn table_errno(error: TableError) -> c_int {
    match error {
        TableError::Full | TableError::TooManyOpens => EMFILE,
        TableError::NotOurs => EINVAL,
    }
}

/// The futex calls the handshake uses: the shared ones (K211), since
/// the creator and its openers are different programs.
struct SharedWaits;

impl named::Waits for SharedWaits {
    fn wait(&self, word: &AtomicU32, expected: u32, deadline: u64) {
        let _ = taaj::futex_wait_shared_once(word, expected, deadline);
    }
    fn wake_all(&self, word: &AtomicU32) {
        taaj::futex_wake_shared(word, u32::MAX);
    }
    fn now(&self) -> u64 {
        taaj::monotonic_ns()
    }
}

/// sem_open(name, flags) or sem_open(name, flags, mode, value) - C's is
/// variadic. Taken here as four fixed arguments: on every ABI TheTaaJ
/// builds for (System V x86-64, AAPCS64, RISC-V and LoongArch LP64) an
/// integer passed through `...` is in the same register a named one
/// would be, and `mode` and `value` are read only with O_CREAT, when
/// the caller passed them. `mode` is the `/shm` object's (shm_open's;
/// kept, not checked there: the program's file service channel is the
/// permission).
///
/// # Safety
/// `name` is null or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn sem_open(name: *const c_char, flags: c_int, mode: c_uint, value: c_uint) -> *mut Semaphore {
    let failed = |error: c_int| {
        crate::errno::errno.store(error, Ordering::Relaxed);
        core::ptr::null_mut() // SEM_FAILED
    };
    // SAFETY: the caller's promise.
    let Some(bytes) = (unsafe { name_bytes(name) }) else { return failed(EINVAL) };
    let name = match named::check_name(bytes) {
        Ok(name) => name,
        Err(error) => return failed(name_errno(error)),
    };
    let Ok(asked) = named::asked(flags, value) else { return failed(EINVAL) };
    // 1. The table alone: a name open here already is its address
    //    again; a full table is EMFILE before anything is mapped.
    let looked = with_names(|names| -> Result<Result<*mut Semaphore, usize>, c_int> {
        if asked.exclusive && names.has(name) {
            return Err(EEXIST);
        }
        if let Some(address) = names.open_again(name).map_err(table_errno)? {
            return Ok(Ok(address as *mut Semaphore));
        }
        if !names.has_room() {
            return Err(EMFILE);
        }
        Ok(Err(UNLINKS.load(Ordering::Relaxed)))
    });
    let unlinks = match looked {
        Ok(Ok(address)) => return address,
        Ok(Err(unlinks)) => unlinks,
        Err(error) => return failed(error),
    };
    // 2. The object mapped, and waited for if another program made it -
    //    with the lock dropped (semopen-2): this is a call to /shm and up
    //    to 1 s of waiting.
    let (memory, made) = match shm_object(name, asked.create, asked.exclusive, if asked.create { mode } else { 0 }, named::OBJECT_SIZE) {
        Ok(mapped) => mapped,
        Err(error) => return failed(error),
    };
    // SAFETY: shm_object mapped OBJECT_SIZE bytes, shared, writable,
    // aligned to a page.
    let object = unsafe { &*memory.cast::<named::Object>() };
    if made {
        named::publish(object, asked.value, &SharedWaits);
    } else if named::await_ready(object, &SharedWaits, named::READY_PATIENCE_NS).is_err() {
        shm_unmap(memory, named::OBJECT_SIZE);
        return failed(EAGAIN);
    }
    // 3. The table again: what changed while it was not held decides.
    let kept = with_names(|names| -> Result<*mut Semaphore, c_int> {
        if UNLINKS.load(Ordering::Relaxed) != unlinks {
            // A sem_unlink of ours meanwhile (of this name or another):
            // the object may be the one unlinked, even one made here
            // just before it. Kept under no name, so a later sem_open
            // maps again rather than find it; sem_close finds it by its
            // address.
            return names.insert_unnamed(memory as usize).map(|()| memory.cast()).map_err(table_errno);
        }
        // No unlink of ours: another thread of ours may have opened the
        // name meanwhile - then both mapped the one object the name has
        // (even when this one made it: the other opened what this one
        // had just made), and the name keeps one address, the first's,
        // with one more open; this mapping is given back. One entry per
        // name. (An unlink by another program meanwhile is not seen
        // here: a race between programs, theirs to order - as it would
        // be with the lock held, since /shm is not under it.)
        if let Some(address) = names.open_again(name).map_err(table_errno)? {
            return Ok(address as *mut Semaphore);
        }
        names.insert(name, memory as usize).map(|()| memory.cast()).map_err(table_errno)
    });
    match kept {
        Ok(sem) if sem.cast::<u8>() == memory => Ok(sem),
        Ok(sem) => {
            shm_unmap(memory, named::OBJECT_SIZE);
            Ok(sem)
        }
        Err(error) => {
            shm_unmap(memory, named::OBJECT_SIZE);
            Err(error)
        }
    }
    .unwrap_or_else(failed)
}

/// One close of a semaphore sem_open gave: unmapped at its last.
#[no_mangle]
pub extern "C" fn sem_close(sem: *mut Semaphore) -> c_int {
    match with_names(|names| names.close(sem as usize)) {
        Ok(Some(address)) => {
            shm_unmap(address as *mut u8, named::OBJECT_SIZE);
            0
        }
        Ok(None) => 0,
        Err(error) => fail(table_errno(error)),
    }
}

/// The name removed: programs that have it open keep it - this one
/// too, under the address sem_open gave, until sem_close; but the name
/// leaves this process's table (semopen-2), so a later sem_open of it
/// maps again and gets the object made under it since, not the old one.
///
/// # Safety
/// `name` is null or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn sem_unlink(name: *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    let Some(bytes) = (unsafe { name_bytes(name) }) else { return fail(EINVAL) };
    match named::check_name(bytes) {
        Ok(name) => {
            let unlinked = shm_unlink(name);
            // ENOENT: someone else unlinked it first, so an entry here
            // under the name is just as stale - forgotten too.
            if matches!(unlinked, Ok(()) | Err(ENOENT)) {
                with_names(|names| {
                    names.forget(name);
                    // Counted even with no entry here: a sem_open of this
                    // process mapping right now may have the old object.
                    UNLINKS.fetch_add(1, Ordering::Relaxed);
                });
            }
            unlinked.map_or_else(fail, |()| 0)
        }
        Err(error) => fail(name_errno(error)),
    }
}

// ---- barriers -------------------------------------------------------

/// pthread_barrier_t: [how many it waits for][how many are here][the
/// round]. The last to arrive empties it and moves the round on; the
/// others sleep while the round is the one they arrived in.
#[repr(C)]
pub struct Barrier {
    count: u32,
    here: AtomicU32,
    round: AtomicU32,
}

/// What pthread_barrier_wait returns to one of each round's threads.
pub const PTHREAD_BARRIER_SERIAL_THREAD: c_int = -1;

/// # Safety
/// `barrier` must point to a writable pthread_barrier_t.
#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_init(barrier: *mut Barrier, _attr: *const c_int, count: c_uint) -> c_int {
    if count == 0 {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { barrier.write(Barrier { count, here: AtomicU32::new(0), round: AtomicU32::new(0) }) };
    0
}

/// # Safety
/// `barrier` must point to a barrier from pthread_barrier_init.
#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_destroy(barrier: *mut Barrier) -> c_int {
    // SAFETY: the caller's promise.
    if unsafe { (*barrier).here.load(Ordering::Relaxed) } != 0 { EBUSY } else { 0 }
}

/// # Safety
/// As pthread_barrier_destroy.
#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_wait(barrier: *mut Barrier) -> c_int {
    // SAFETY: the caller's promise.
    let barrier = unsafe { &*barrier };
    // The round is read before arriving: the round cannot move on
    // without this thread, so it is still this one's.
    let round = barrier.round.load(Ordering::Acquire);
    if barrier.here.fetch_add(1, Ordering::AcqRel) + 1 == barrier.count {
        barrier.here.store(0, Ordering::Relaxed);
        barrier.round.store(round.wrapping_add(1), Ordering::Release);
        taaj::futex_wake(&barrier.round, u32::MAX);
        return PTHREAD_BARRIER_SERIAL_THREAD;
    }
    while barrier.round.load(Ordering::Acquire) == round {
        let _ = taaj::futex_wait(&barrier.round, round, 0);
    }
    0
}

#[no_mangle]
pub extern "C" fn pthread_barrierattr_init(_attr: *mut c_int) -> c_int {
    0
}

#[no_mangle]
pub extern "C" fn pthread_barrierattr_destroy(_attr: *mut c_int) -> c_int {
    0
}

// ---- spin locks ------------------------------------------------------

/// pthread_spinlock_t: an int, 0 free, 1 held. Spins: for locks held a
/// few instructions, where sleeping would cost more than waiting.
#[no_mangle]
pub extern "C" fn pthread_spin_init(lock: *mut AtomicU32, _shared: c_int) -> c_int {
    // SAFETY: the caller gives a pthread_spinlock_t.
    unsafe { lock.write(AtomicU32::new(0)) };
    0
}

#[no_mangle]
pub extern "C" fn pthread_spin_destroy(_lock: *mut AtomicU32) -> c_int {
    0
}

/// # Safety
/// `lock` must point to a lock from pthread_spin_init.
#[no_mangle]
pub unsafe extern "C" fn pthread_spin_lock(lock: *mut AtomicU32) -> c_int {
    // SAFETY: the caller's promise.
    let lock = unsafe { &*lock };
    while lock.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
        while lock.load(Ordering::Relaxed) != 0 {
            core::hint::spin_loop();
        }
    }
    0
}

/// # Safety
/// As pthread_spin_lock.
#[no_mangle]
pub unsafe extern "C" fn pthread_spin_trylock(lock: *mut AtomicU32) -> c_int {
    // SAFETY: the caller's promise.
    if unsafe { &*lock }.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() { 0 } else { EBUSY }
}

/// # Safety
/// As pthread_spin_lock.
#[no_mangle]
pub unsafe extern "C" fn pthread_spin_unlock(lock: *mut AtomicU32) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { &*lock }.store(0, Ordering::Release);
    0
}

#[allow(dead_code)]
fn _sizes() {
    // The sizes semaphore.h and pthread.h give these types.
    const _: () = assert!(core::mem::size_of::<Semaphore>() == 8);
    const _: () = assert!(core::mem::size_of::<Barrier>() == 12);
}
