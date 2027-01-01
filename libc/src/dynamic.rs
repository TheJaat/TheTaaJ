//! What a program may ask about its own loading: dl_iterate_phdr,
//! getauxval, and dlfcn.h's dlopen, dlsym and the rest.
//!
//! Every program here is one static file, loaded whole by the kernel
//! where its linker put it (or an image imaged linked ahead of time):
//! there is no dynamic linker in the process. So:
//!
//! - **dl_iterate_phdr** calls back once, for the program itself: its
//!   program headers (a copy, from the kernel's PROGRAM_HEADERS - the
//!   kernel keeps what the ELF file said), at load bias 0, its
//!   thread-local block. That is what an unwinder (Rust's backtraces,
//!   C++'s libunwind) and Rust's std use it for: finding
//!   PT_GNU_EH_FRAME and PT_TLS. A program imaged linked with its
//!   libraries (shlib-6) is several objects in one image: then it calls
//!   back once for each - the program first, then each library - with
//!   that object's own headers, as in its file, and its load bias, as a
//!   dynamic linker does (imaged's PT_TAAJ_OBJECTS table).
//! - **getauxval** answers what Linux's auxiliary vector would have:
//!   the headers, the page size, 16 random bytes; 0 and ENOENT for the
//!   rest. The kernel passes no auxiliary vector; libc makes these up
//!   from what it can ask.
//! - **dlsym** and **dladdr** read the objects' own dynamic symbol
//!   tables in place, in a program imaged linked with its libraries
//!   (shlib-7, `symbols`); **dlopen** gives a handle for any object that
//!   image holds, and since shlib-8 loads one it does not: imaged links
//!   the library against the process's images (Load), the kernel maps
//!   the late image (PROCESS_MAP_IMAGE, only an image imaged marked),
//!   and its constructors run under the dlopen lock. A program linked
//!   whole keeps no symbols and loads nothing: there dlsym finds
//!   nothing, and callers that look up a function "if it is there"
//!   (Rust's std does, for newer Linux calls) do without it, which is
//!   what they are written to do.

use alloc::boxed::Box;
use alloc::vec;
use core::ffi::{c_char, c_int, c_ulong, c_void};
use core::ptr;

use crate::errno::{ENOENT, errno};
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

/// One ELF program header's size, as the kernel copies them: ELF64's
/// 56, or ELF32's 32 on i686 (K175, k175-5b-2: the kernel copies the
/// file's own headers, as threads.rs's PHENT says).
const PHENT: usize = if cfg!(target_pointer_width = "32") { 32 } else { 56 };

/// The program's headers, copied once: (address, count).
static HEADERS: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());
static HEADER_COUNT: AtomicUsize = AtomicUsize::new(0);

/// The copy of the program headers, made at the first call. Two
/// threads asking at once may both make one; one is kept (the other
/// leaks: a few hundred bytes, once).
fn headers() -> (*const u8, usize) {
    let made = HEADERS.load(Ordering::Acquire);
    if !made.is_null() {
        return (made, HEADER_COUNT.load(Ordering::Relaxed));
    }
    let total = taaj::program_headers(&mut []).unwrap_or(0);
    let mut copy = vec![0u8; total.max(PHENT)];
    let total = taaj::program_headers(&mut copy).unwrap_or(0).min(copy.len());
    let count = total / PHENT;
    let copy = Box::leak(copy.into_boxed_slice()).as_mut_ptr();
    HEADER_COUNT.store(count, Ordering::Relaxed);
    match HEADERS.compare_exchange(ptr::null_mut(), copy, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => (copy, count),
        Err(first) => (first, count),
    }
}

/// link.h's struct dl_phdr_info, as glibc lays it out.
#[repr(C)]
pub struct DlPhdrInfo {
    dlpi_addr: usize,
    dlpi_name: *const c_char,
    dlpi_phdr: *const c_void,
    dlpi_phnum: u16,
    dlpi_adds: u64,
    dlpi_subs: u64,
    dlpi_tls_modid: usize,
    dlpi_tls_data: *mut c_void,
}

type Callback = unsafe extern "C" fn(*mut DlPhdrInfo, usize, *mut c_void) -> c_int;

const PT_TLS: u32 = 7;
/// imaged's table of the image's objects (imaged/link.rs, shlib-6).
const PT_TAAJ_OBJECTS: u32 = 0x6000_7a03;

/// Program header `n`'s p_vaddr: ELF64's 8 bytes at 16, or ELF32's 4
/// at 8.
///
/// # Safety
/// `phdr` holds at least `n + 1` headers.
unsafe fn address(phdr: *const u8, n: usize) -> u64 {
    // SAFETY: the caller's promise.
    unsafe {
        if PHENT == 32 {
            u64::from(phdr.add(n * PHENT + 8).cast::<u32>().read_unaligned())
        } else {
            phdr.add(n * PHENT + 16).cast::<u64>().read_unaligned()
        }
    }
}

/// `dl_iterate_phdr(callback, data)`: calls `callback` for each loaded
/// object - the program, and each library imaged linked with it - with
/// its headers; stops early if
/// it returns non-zero, and returns what it last returned.
///
/// # Safety
/// `callback` must be a function of that type.
#[no_mangle]
pub unsafe extern "C" fn dl_iterate_phdr(callback: Option<Callback>, data: *mut c_void) -> c_int {
    let Some(callback) = callback else { return 0 };
    let (phdr, count) = headers();
    // SAFETY: `count` headers of PHENT bytes each at `phdr`.
    let kind = |n: usize| unsafe { phdr.add(n * PHENT).cast::<u32>().read_unaligned() };
    if (0..count).any(|n| kind(n) == PT_TAAJ_OBJECTS) {
        // Every image's objects: the start image's (the program first),
        // then each library loaded later (shlib-8), in load order - so
        // an unwinder finds the frames of code in a late library too.
        // Under the dlopen lock, which a callback may take again.
        let _locked = Locked::take();
        // SAFETY: the dlopen lock is held.
        let (all, images) = unsafe { images() };
        let mut answer = 0;
        for (k, (image, _)) in all[..images].iter().enumerate().filter_map(|(k, image)| Some((k, image.as_ref()?))) {
            for o in 0..image.count {
                // SAFETY: imaged's table, mapped read-only for the
                // program's life (Image::object's promise).
                unsafe {
                    let entry = image.table.add(16 + 32 * o).cast::<u64>();
                    // The start image's one thread-local block is module
                    // 1, the program's: the libraries' parts are in it
                    // (shlib-3). A late image has none (refused).
                    let first = k == 0 && o == 0;
                    let has_tls = first && (0..count).any(|n| kind(n) == PT_TLS);
                    let mut info = DlPhdrInfo {
                        dlpi_addr: image.bias.wrapping_add(entry.add(3).read() as usize),
                        // The program's name is "", as glibc gives it.
                        dlpi_name: if first { c"".as_ptr() } else { image.table.add(entry.read() as usize).cast() },
                        dlpi_phdr: image.table.add(entry.add(1).read() as usize).cast(),
                        dlpi_phnum: entry.add(2).read() as u16,
                        dlpi_adds: images as u64,
                        dlpi_subs: 0,
                        dlpi_tls_modid: usize::from(has_tls),
                        dlpi_tls_data: if has_tls { crate::threads::tls_block().cast() } else { ptr::null_mut() },
                    };
                    answer = callback(&mut info, core::mem::size_of::<DlPhdrInfo>(), data);
                }
                if answer != 0 {
                    return answer;
                }
            }
        }
        return answer;
    }
    // SAFETY: `count` headers of PHENT bytes each at `phdr`.
    let has_tls = (0..count).any(|n| unsafe { phdr.add(n * PHENT).cast::<u32>().read_unaligned() } == PT_TLS);
    let mut info = DlPhdrInfo {
        dlpi_addr: 0,
        dlpi_name: c"".as_ptr(),
        dlpi_phdr: phdr.cast(),
        dlpi_phnum: count as u16,
        dlpi_adds: 1,
        dlpi_subs: 0,
        dlpi_tls_modid: usize::from(has_tls),
        dlpi_tls_data: if has_tls { crate::threads::tls_block().cast() } else { ptr::null_mut() },
    };
    // SAFETY: the caller's promise; `info` lives through the call.
    unsafe { callback(&mut info, core::mem::size_of::<DlPhdrInfo>(), data) }
}

// sys/auxv.h's names, Linux's numbers.
const AT_PHDR: c_ulong = 3;
const AT_PHENT: c_ulong = 4;
const AT_PHNUM: c_ulong = 5;
const AT_PAGESZ: c_ulong = 6;
const AT_BASE: c_ulong = 7;
const AT_FLAGS: c_ulong = 8;
const AT_UID: c_ulong = 11;
const AT_EUID: c_ulong = 12;
const AT_GID: c_ulong = 13;
const AT_EGID: c_ulong = 14;
const AT_HWCAP: c_ulong = 16;
const AT_CLKTCK: c_ulong = 17;
const AT_SECURE: c_ulong = 23;
const AT_RANDOM: c_ulong = 25;
const AT_HWCAP2: c_ulong = 26;

/// AT_RANDOM's 16 bytes: made once, at the first ask.
static RANDOM: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());

fn random_bytes() -> *mut u8 {
    let made = RANDOM.load(Ordering::Acquire);
    if !made.is_null() {
        return made;
    }
    let mut bytes = Box::new([0u8; 16]);
    // Never zeros (what some libraries seed from): the program ends
    // instead if the kernel cannot give them.
    crate::random::fill_or_end(&mut bytes[..]);
    let bytes = Box::leak(bytes).as_mut_ptr();
    match RANDOM.compare_exchange(ptr::null_mut(), bytes, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => bytes,
        Err(first) => first,
    }
}

/// `getauxval(type)`: what the auxiliary vector would say about `type`.
/// The program's headers, their size and number; the page size; the
/// clock's ticks per second; 16 random bytes; the hardware capabilities,
/// in Linux's bits for the CPU (the kernel's CPU_FEATURES, hwcap-1); 0
/// for the ids, the flags, the interpreter's base (there is none) and
/// AT_SECURE. Any other type: 0 and ENOENT.
#[no_mangle]
pub extern "C" fn getauxval(kind: c_ulong) -> c_ulong {
    match kind {
        AT_PHDR => headers().0 as c_ulong,
        AT_PHENT => PHENT as c_ulong,
        AT_PHNUM => headers().1 as c_ulong,
        AT_PAGESZ => crate::system::page_size() as c_ulong,
        AT_CLKTCK => abi::TICKS_PER_SECOND as c_ulong,
        AT_RANDOM => random_bytes() as c_ulong,
        // An older kernel without the call: none known, as before.
        AT_HWCAP => taaj::cpu_features(abi::cpu_features::HWCAP).unwrap_or(0) as c_ulong,
        AT_HWCAP2 => taaj::cpu_features(abi::cpu_features::HWCAP2).unwrap_or(0) as c_ulong,
        AT_BASE | AT_FLAGS | AT_UID | AT_EUID | AT_GID | AT_EGID | AT_SECURE => 0,
        _ => {
            errno.store(ENOENT, Ordering::Relaxed);
            0
        }
    }
}

/// What dlerror says next: set by a failed dlopen, dlsym or dlclose,
/// cleared by reading it.
static LAST: AtomicPtr<c_char> = AtomicPtr::new(ptr::null_mut());

fn failed(why: &'static core::ffi::CStr) {
    LAST.store(why.as_ptr().cast_mut(), Ordering::Relaxed);
}

/// libc's mutex as the dlopen lock's plain lock.
struct DlMutex(core::cell::UnsafeCell<crate::threads::PthreadMutex>);

// SAFETY: the mutex is made for sharing between threads; it is reached
// only through pthread_mutex_lock and _unlock.
unsafe impl Sync for DlMutex {}

impl crate::loaded::Raw for DlMutex {
    fn lock(&self) {
        // SAFETY: a mutex made by PthreadMutex::new, never destroyed.
        unsafe { crate::threads::pthread_mutex_lock(self.0.get()) };
    }
    fn unlock(&self) {
        // SAFETY: as above, held by this thread (`Recursive`'s promise).
        unsafe { crate::threads::pthread_mutex_unlock(self.0.get()) };
    }
}

/// The dlopen lock (shlib-8): everything dlopen does, and dlsym's and
/// dladdr's reading of the records, under it.
static DL_LOCK: crate::loaded::Recursive<DlMutex> = crate::loaded::Recursive::new(DlMutex(core::cell::UnsafeCell::new(crate::threads::PthreadMutex::new())));

/// The libraries loaded after the start (shlib-8), in load order: slot n
/// is the kernel's image n + 1 (the start image is 0), since slots fill
/// in order and nothing is unloaded.
static LATE: crate::loaded::Records<{ abi::image::IMAGES_MAX - 1 }> = crate::loaded::Records::new();

/// Holds the dlopen lock while it lives.
struct Locked(u64);

impl Locked {
    fn take() -> Locked {
        let me = crate::threads::pthread_self() as u64;
        DL_LOCK.enter(me);
        Locked(me)
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        DL_LOCK.leave(self.0);
    }
}

/// The handle dlopen(NULL) gives: the program and everything linked
/// with it, in the order a dynamic linker searches them.
static SELF: u8 = 0;

/// The most images a process has (the kernel's: the start image and 31
/// late ones), and the most objects one image's handles name; one more
/// is not given a handle (dlopen fails, saying so).
const IMAGES: usize = abi::image::IMAGES_MAX;
const MOST: usize = 128;

/// dlopen's handle for object `o` of image `k` is the address of
/// `HANDLES[k * MOST + o]`: nothing is kept behind it, since nothing is
/// ever unloaded.
static HANDLES: [u8; IMAGES * MOST] = [0; IMAGES * MOST];

/// One object: its image (k: 0 the start image, then the late ones in
/// load order, as the kernel numbers them) and its place in that
/// image's table.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Id {
    k: usize,
    o: usize,
}

/// One image's objects (imaged's PT_TAAJ_OBJECTS, shlib-6), as
/// `symbols` reads them: (each object, its name), its first object
/// first - the program, in the start image.
#[derive(Clone, Copy)]
struct Image {
    table: *const u8,
    bias: usize,
    count: usize,
}

impl Image {
    /// The start image's. None for a program linked whole, which has no
    /// such table.
    fn find() -> Option<Image> {
        let (phdr, count) = headers();
        // SAFETY: `count` headers of PHENT bytes each at `phdr`.
        let kind = |n: usize| unsafe { phdr.add(n * PHENT).cast::<u32>().read_unaligned() };
        let n = (0..count).find(|&n| kind(n) == PT_TAAJ_OBJECTS)?;
        // SAFETY: the header's (moved) address.
        Some(unsafe { Image::at(address(phdr, n) as *const u8) })
    }

    /// The image whose table is at `table`.
    ///
    /// # Safety
    /// imaged's table, mapped read-only for the program's life: its first
    /// word is where it was linked, the second how many objects follow.
    unsafe fn at(table: *const u8) -> Image {
        // SAFETY: the caller's promise.
        unsafe {
            let bias = (table as usize).wrapping_sub(table.cast::<usize>().read());
            let count = (table.add(8).cast::<u64>().read() as usize).min(MOST);
            Image { table, bias, count }
        }
    }

    /// Object `o` (below `count`), and its name.
    fn object(&self, o: usize) -> (crate::symbols::Object, &'static [u8]) {
        // SAFETY: entry `o` of the table: 32 bytes, its name and headers
        // inside the table.
        unsafe {
            let entry = self.table.add(16 + 32 * o).cast::<u64>();
            let name = core::ffi::CStr::from_ptr(self.table.add(entry.read() as usize).cast()).to_bytes();
            let object = crate::symbols::Object {
                bias: self.bias.wrapping_add(entry.add(3).read() as usize),
                phdr: self.table.add(entry.add(1).read() as usize),
                phnum: entry.add(2).read() as usize,
            };
            (object, name)
        }
    }
}

/// Every image of the process: the start image, then the late ones in
/// load order, each with its number and whether it is in the global
/// scope (the start image always is). Empty for a program linked whole.
///
/// # Safety
/// The dlopen lock is held while the answer is used.
unsafe fn images() -> ([Option<(Image, bool)>; IMAGES], usize) {
    let mut all = [None; IMAGES];
    let Some(start) = Image::find() else { return (all, 0) };
    all[0] = Some((start, true));
    let mut count = 1;
    for n in 0..IMAGES - 1 {
        // SAFETY: the caller holds the lock; a mapped late image's table
        // stays for the program's life.
        if let Some(late) = unsafe { LATE.get(n) } {
            // SAFETY: as above: `late.table` is a mapped image's table.
            let image = unsafe { Image::at(late.table as *const u8) };
            all[n + 1] = Some((image, late.global));
            count = n + 2;
        }
    }
    (all, count)
}

/// The object named `name` (by `symbols::same_object`), in any image,
/// the start image's first.
///
/// # Safety
/// The dlopen lock is held.
unsafe fn named(name: &[u8]) -> Option<Id> {
    // SAFETY: the caller's promise.
    let (all, count) = unsafe { images() };
    all[..count].iter().enumerate().find_map(|(k, image)| {
        let (image, _) = image.as_ref()?;
        (0..image.count).find(|&o| crate::symbols::same_object(name, image.object(o).1)).map(|o| Id { k, o })
    })
}

/// The objects a handle searches, in order. `which` None (RTLD_DEFAULT,
/// dlopen(NULL)): the global scope - the start image's objects, then
/// those of the late images loaded RTLD_GLOBAL, in load order. Some
/// object: it, then what it needs, breadth first, each once, wherever
/// each is - a dynamic linker's dependency order.
///
/// # Safety
/// The dlopen lock is held.
unsafe fn scope(which: Option<Id>) -> ([Id; MOST], usize) {
    let mut order = [Id { k: 0, o: 0 }; MOST];
    // SAFETY: the caller's promise.
    let (all, count) = unsafe { images() };
    let Some(first) = which else {
        let mut length = 0;
        for (k, image) in all[..count].iter().enumerate() {
            let Some((image, global)) = image else { continue };
            if !global {
                continue;
            }
            for o in 0..image.count {
                if length < MOST {
                    order[length] = Id { k, o };
                    length += 1;
                }
            }
        }
        return (order, length);
    };
    let (mut length, mut next) = (1, 0);
    order[0] = first;
    while next < length {
        let Id { k, o } = order[next];
        next += 1;
        let Some((image, _)) = all[k] else { continue };
        let (object, _) = image.object(o);
        // SAFETY: an object of the image, mapped whole.
        if let Some(tables) = unsafe { object.tables() } {
            // SAFETY: as above, and the caller's promise.
            unsafe {
                tables.needed(|name| {
                    if let Some(id) = named(name) {
                        if !order[..length].contains(&id) && length < MOST {
                            order[length] = id;
                            length += 1;
                        }
                    }
                })
            };
        }
    }
    (order, length)
}

/// Which object a handle names: Some(None) for the program's own
/// (the global scope), Some(Some(id)) for an object's, None for no
/// handle.
fn handle_object(handle: *mut c_void) -> Option<Option<Id>> {
    let address = handle as usize;
    let first = HANDLES.as_ptr() as usize;
    if handle.is_null() || ptr::eq(handle.cast_const().cast(), ptr::addr_of!(SELF)) {
        Some(None)
    } else if (first..first + IMAGES * MOST).contains(&address) {
        let n = address - first;
        Some(Some(Id { k: n / MOST, o: n % MOST }))
    } else {
        None
    }
}

fn handle_of(id: Id) -> *mut c_void {
    ptr::addr_of!(HANDLES[id.k * MOST + id.o]).cast_mut().cast()
}

/// imaged's reason for the last refusal, for dlerror: written under the
/// dlopen lock, read by dlerror (which C lets a later dlopen overwrite).
struct Reason(core::cell::UnsafeCell<[u8; 320]>);

// SAFETY: written only under the dlopen lock.
unsafe impl Sync for Reason {}

static REASON: Reason = Reason(core::cell::UnsafeCell::new([0; 320]));

/// dlerror's text: "dlopen: " and imaged's reason.
///
/// # Safety
/// The dlopen lock is held.
unsafe fn failed_because(why: &str) {
    // SAFETY: the caller holds the lock: nobody else writes it.
    let buffer = unsafe { &mut *REASON.0.get() };
    let prefix = b"dlopen: ";
    let length = why.len().min(buffer.len() - prefix.len() - 1);
    buffer[..prefix.len()].copy_from_slice(prefix);
    buffer[prefix.len()..prefix.len() + length].copy_from_slice(&why.as_bytes()[..length]);
    buffer[prefix.len() + length] = 0;
    LAST.store(buffer.as_mut_ptr().cast(), Ordering::Relaxed);
}

/// Each late image's destructors, (first, past the last), for exit.
struct Finis(core::cell::UnsafeCell<[(usize, usize); IMAGES]>);

// SAFETY: written only under the dlopen lock, before the handler that
// reads the slot is registered.
unsafe impl Sync for Finis {}

static FINIS: Finis = Finis(core::cell::UnsafeCell::new([(0, 0); IMAGES]));

extern "C" {
    fn __cxa_atexit(function: unsafe extern "C" fn(*mut c_void), argument: *mut c_void, dso: *mut c_void) -> c_int;
}

/// At exit: late image `n`'s destructors, last first (as libc runs a
/// fini array). Registered when the image was loaded, so exit runs the
/// late images' before the program's, the latest first.
unsafe extern "C" fn run_finis(n: *mut c_void) {
    // SAFETY: written before this was registered, never after.
    let (first, past) = unsafe { (*FINIS.0.get())[n as usize] };
    let mut at = past;
    while at > first {
        at -= 8;
        // SAFETY: a slot of the image's fini array, which the kernel
        // relocated: a function's address, or 0 or -1 (none).
        let function = unsafe { (at as *const usize).read() };
        if function != 0 && function != usize::MAX {
            // SAFETY: a destructor of the image.
            let function: extern "C" fn() = unsafe { core::mem::transmute(function) };
            function();
        }
    }
}

/// What a late image's headers say, read before it is mapped.
struct Headers {
    /// Its objects' table, and its two arrays (address, bytes) - as
    /// linked: the kernel's bias moves each.
    table: u64,
    init: (u64, u64),
    fini: (u64, u64),
    /// Its libraries' thread-locals (shlib-9): each (the place from the
    /// thread pointer, the template's address as linked, the template's
    /// bytes, the part's bytes).
    tls: [(i64, u64, u64, u64); crate::threads::LATE_PARTS_MAX],
    tls_count: usize,
}

const PT_TAAJ_INIT_ARRAY: u32 = 0x6000_7a01;
const PT_TAAJ_FINI_ARRAY: u32 = 0x6000_7a02;
/// A late library's thread-locals (shlib-9, imaged's link.rs).
const PT_TAAJ_LATE_TLS: u32 = 0x6000_7a04;
/// `__tls_get_addr`'s module for them: the offset is from the thread
/// pointer.
const TLS_MODULE_FROM_THREAD: usize = 2;

/// The headers of the image in the sealed object `image`: mapped
/// read-only, read, unmapped. None if it is not an image imaged made.
fn late_headers(image: taaj::Handle) -> Option<Headers> {
    let size = usize::try_from(taaj::memory_size(image).ok()?).ok()?;
    let at = taaj::memory_map(image, false).ok()?;
    // SAFETY: `size` bytes, read-only, unmapped below.
    let bytes = unsafe { core::slice::from_raw_parts(at, size) };
    let word = |at: usize| -> Option<u64> { Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?)) };
    let read = || -> Option<Headers> {
        let first = usize::try_from(word(32)?).ok()?;
        let count = usize::from(u16::from_le_bytes(bytes.get(56..58)?.try_into().ok()?));
        let mut headers = Headers { table: 0, init: (0, 0), fini: (0, 0), tls: [(0, 0, 0, 0); crate::threads::LATE_PARTS_MAX], tls_count: 0 };
        for n in 0..count {
            let h = first.checked_add(n * PHENT)?;
            let kind = u32::from_le_bytes(bytes.get(h..h + 4)?.try_into().ok()?);
            let (address, size) = (word(h + 16)?, word(h + 40)?);
            match kind {
                PT_TAAJ_OBJECTS => headers.table = address,
                PT_TAAJ_INIT_ARRAY => headers.init = (address, size),
                PT_TAAJ_FINI_ARRAY => headers.fini = (address, size),
                PT_TAAJ_LATE_TLS => {
                    // More than can be recorded: not mapped at all.
                    let n = headers.tls_count;
                    let part = headers.tls.get_mut(n)?;
                    *part = (word(h + 24)? as i64, address, word(h + 32)?, size);
                    headers.tls_count += 1;
                }
                _ => {}
            }
        }
        (headers.table != 0).then_some(headers)
    };
    let headers = read();
    let _ = taaj::memory_unmap(at);
    headers
}

/// A library loaded later (shlib-8): imaged links `name` against this
/// process's images (Load, protocol version 2); its headers are read;
/// the kernel maps it (PROCESS_MAP_IMAGE, all or nothing). Its load bias
/// and its headers - or why not, with nothing mapped. Under the dlopen
/// lock, its record reserved.
///
/// `unsigned` (k261-macros-2): an unsigned library file's image and the
/// build-code channel - then LoadFile is asked on that channel, with the
/// image, instead of Load on "imaged". The image is let go of here,
/// whatever happens; the channel is the caller's.
///
/// # Safety
/// The dlopen lock is held.
unsafe fn load_late(name: &[u8], global: bool, unsigned: Option<(taaj::Handle, taaj::Handle)>) -> Result<(usize, Headers), &'static str> {
    // A second handle to an unsigned library's image, for a second ask:
    // the first one's goes to imaged.
    let spare = unsigned.and_then(|(library, code)| Some((taaj::duplicate(library, taaj::rights::READ | taaj::rights::TRANSFER).ok()?, code)));
    // SAFETY: the caller holds the lock.
    match unsafe { load_late_as(name, global, unsigned, None) } {
        // An imaged from before version 5 (loader-safe-1's second
        // review): asked once more, as Load 3 or LoadFile 4.
        Err(OLD_IMAGED) if unsigned.is_none() || spare.is_some() => {
            let version = if unsigned.is_some() { crate::imaged::LOAD_FILE_OLD_VERSION } else { crate::imaged::LOAD_OLD_VERSION };
            // SAFETY: as above.
            unsafe { load_late_as(name, global, spare, Some(version)) }
        }
        done => {
            if let Some((library, _)) = spare {
                let _ = taaj::close(library);
            }
            done
        }
    }
}

/// What `load_late_as` says for an imaged from before version 5 - the
/// request not known - instead of setting dlerror: asked again then.
const OLD_IMAGED: &str = "imaged does not know version 5";

/// `load_late`'s one ask, of `version` if given (else the version libc
/// speaks). OLD_IMAGED for an imaged that does not know the version.
///
/// # Safety
/// The dlopen lock is held.
unsafe fn load_late_as(name: &[u8], global: bool, unsigned: Option<(taaj::Handle, taaj::Handle)>, version: Option<u16>) -> Result<(usize, Headers), &'static str> {
    use crate::imaged::{image as image_message, load as load_message, prepared, IMAGE, LOAD_PATIENCE_TICKS, REASON_MAX};
    let library = unsigned.map(|(library, _)| library);
    // Every handle let go of on a failure, the library's image with them
    // until it is sent.
    let library_held = core::cell::Cell::new(library);
    let close = |handles: &[taaj::Handle]| {
        for &handle in handles {
            let _ = taaj::close(handle);
        }
        if let Some(library) = library_held.take() {
            let _ = taaj::close(library);
        }
    };
    // The images, read-only, each as an Image message on a channel of
    // its own: the start image, and each late one.
    let (images_in, images_out) = taaj::channel_create().map_err(|_| "no channel for the images now")?;
    // SAFETY: the caller holds the lock.
    let (all, count) = unsafe { images() };
    for (k, image) in all[..count].iter().enumerate() {
        let Some((_, global)) = image else { continue };
        let Ok(handle) = taaj::process_image(k as u64) else {
            close(&[images_in, images_out]);
            return Err("an image of this program cannot be handed to imaged (it was not started from a sealed file)");
        };
        if taaj::send(images_in, &image_message(k as u8, *global), &[handle]).is_err() {
            close(&[images_in, images_out, handle]);
            return Err("its images could not be handed to imaged");
        }
    }
    // The reserve's free part, for a library with thread-locals
    // (version 3, shlib-9).
    let (low, high) = crate::threads::reserve_free().unwrap_or((0, 0));
    if taaj::send(images_in, &crate::imaged::reserve(low, high), &[]).is_err() {
        close(&[images_in, images_out]);
        return Err("its images could not be handed to imaged");
    }
    // Not `close`: that lets the library's image go too.
    let _ = taaj::close(images_in);
    let mut request = [0u8; 16 + crate::imaged::NAME_MAX];
    let written = match unsigned {
        Some(_) => crate::imaged::load_file(name, global, count as u8, &mut request),
        None => load_message(name, global, count as u8, &mut request),
    };
    let Some(length) = written else {
        close(&[images_out]);
        return Err("a library name too long");
    };
    if let Some(version) = version {
        crate::imaged::set_version(&mut request[..length], version);
    }
    // build-code's channel is kept by the caller; "imaged" is looked up
    // for this request and let go of after it.
    let (service, kept) = match unsigned {
        Some((_, code)) => (code, true),
        None => match taaj::services().and_then(|services| services.lookup("imaged").ok()) {
            Some(service) => (service, false),
            None => {
                close(&[images_out]);
                return Err("imaged is not there to link it");
            }
        },
    };
    let Ok((ours, theirs)) = taaj::channel_create() else {
        if !kept {
            close(&[service]);
        }
        close(&[images_out]);
        return Err("no channel for the answer now");
    };
    let sent = match library {
        Some(library) => taaj::send(service, &request[..length], &[theirs, images_out, library]),
        None => taaj::send(service, &request[..length], &[theirs, images_out]),
    };
    if !kept {
        let _ = taaj::close(service);
    }
    if sent.is_err() {
        close(&[ours, theirs, images_out]);
        return Err("imaged could not be asked");
    }
    // Sent: the library's image is imaged's now.
    library_held.set(None);
    let mut message = [0u8; 4 + REASON_MAX];
    let mut handles = [0 as taaj::Handle; 1];
    // Its patience from the last word, within ten minutes of the ask: WORKING
    // (loader-safe-1) says imaged has got on with this load - an image or a
    // library read from a slow disk - and the answer is still to come.
    let mut waiting = crate::imaged::Waiting::new(taaj::ticks());
    let got = loop {
        let got = match taaj::object_wait_until(&[ours], waiting.until(taaj::ticks(), LOAD_PATIENCE_TICKS)) {
            Ok(Some(_)) => taaj::receive(ours, &mut message, &mut handles).ok(),
            _ => None,
        };
        match got {
            Some((n, count)) if waiting.working(&message[..n], count, taaj::ticks()) => continue,
            got => break got,
        }
    };
    close(&[ours]);
    let (n, given) = got.ok_or("imaged did not answer")?;
    let image = (given > 0).then_some(handles[0]);
    match (prepared(&message[..n]), image) {
        (Some((IMAGE, _)), Some(image)) => {
            // Its headers first: after the map, nothing may fail.
            let Some(headers) = late_headers(image) else {
                close(&[image]);
                return Err("imaged's image could not be read");
            };
            if headers.tls_count > crate::threads::late_parts_left() {
                close(&[image]);
                return Err("too many libraries with thread-locals loaded later");
            }
            let mapped = taaj::process_map_image(image);
            close(&[image]);
            match mapped {
                Ok(bias) => Ok((bias as usize, headers)),
                Err(_) => Err("the kernel would not map the library"),
            }
        }
        (Some((status, why)), image) => {
            if let Some(image) = image {
                close(&[image]);
            }
            if image.is_none() && crate::imaged::older_version(&request[..length], status, why).is_some() {
                return Err(OLD_IMAGED);
            }
            // SAFETY: the caller holds the lock.
            unsafe { failed_because(why) };
            Err("")
        }
        (None, image) => {
            if let Some(image) = image {
                close(&[image]);
            }
            Err("imaged's answer could not be read")
        }
    }
}

/// What an unsigned library file's image is read through: nothing is
/// kept in it after a load (rustc loads each proc-macro once).
static UNSIGNED_IMAGES: taaj::sync::Mutex<taaj::images::Images> = taaj::sync::Mutex::new(taaj::images::Images::new());

/// An unsigned library file, for dlopen of a path outside /system
/// (k261-macros-2, the user's option A for Rust proc-macros): its name
/// (the path's last part, what it is known by after), its image (read
/// as posix_spawn reads a program) and build-code's channel - or why
/// not, with errno set: EPERM if this program was not given build-code,
/// as every program but rustc; nothing else is asked then.
///
/// build-code is a startup handle (abi::startup::CODE, k261-cargo-2's
/// second review): init hands it to the signed, dynamic /bin/rustc
/// alone, started by the shell or by cargo on `carried.build-code`'s
/// channel. It is never a registry name: without the handle there is no
/// build-code, and nothing is looked up.
///
/// # Safety
/// The dlopen lock is held.
unsafe fn unsigned_library(asked: &[u8]) -> Result<(&[u8], taaj::Handle, taaj::Handle), &'static core::ffi::CStr> {
    let refused = |code: c_int, why: &'static core::ffi::CStr| {
        errno.store(code, Ordering::Relaxed);
        Err(why)
    };
    let Some(name) = crate::imaged::unsigned_name(asked) else {
        return refused(ENOENT, c"dlopen: only libraries in /system/lib are loaded, by name - or a library file by its path, with build-code");
    };
    let Some(code) = taaj::build_code() else {
        return refused(
            crate::errno::EPERM,
            c"dlopen: only libraries in /system/lib are loaded, by name - a library file elsewhere only by a program given build-code: init hands it to the signed, dynamic /bin/rustc alone, started by the shell or by cargo (init's log says why it did not)",
        );
    };
    let Ok(path) = core::str::from_utf8(asked) else {
        return refused(ENOENT, c"dlopen: a library file's path that is not UTF-8");
    };
    let Some(files) = crate::descriptors::with(|state| state.files().cloned()) else {
        return refused(ENOENT, c"dlopen: this program has no files to read the library from");
    };
    let from_root = alloc::format!("/{}", files.resolve(path));
    let image = {
        let mut images = UNSIGNED_IMAGES.lock();
        images.serve(&files);
        drop(images);
        let image = taaj::images::image_with(&UNSIGNED_IMAGES, &files, &from_root, true);
        UNSIGNED_IMAGES.lock().clear();
        image
    };
    match image {
        Ok((image, _)) => Ok((name, image, code)),
        Err(taaj::images::ImageError::Stat(_) | taaj::images::ImageError::NotFile) => refused(ENOENT, c"dlopen: no such library file"),
        Err(taaj::images::ImageError::Size(_)) => refused(crate::errno::ENOEXEC, c"dlopen: the library file is empty, or too big"),
        Err(taaj::images::ImageError::Memory) => refused(crate::errno::ENOMEM, c"dlopen: no memory for the library file now"),
        Err(taaj::images::ImageError::Read(_)) => refused(crate::errno::EIO, c"dlopen: the library file could not be read"),
    }
}

/// `dlopen(name, flags)`: with a null name, a handle for the program and
/// everything linked with it. With a name, a handle for that library:
/// one the process holds already (by its name or its last part:
/// "libm.so" and "/system/lib/libm.so" are the same), or else one
/// loaded now (shlib-8) - imaged links it, and what it needs that the
/// process lacks, from /system/lib only; the kernel maps it; its
/// constructors run, once, under the dlopen lock. A path outside
/// /system is an unsigned library file (k261-macros-2): loaded the same
/// way, through build-code, only by a program given it (rustc, for its
/// proc-macros) - for any other program it fails, errno EPERM, with
/// nothing asked. RTLD_GLOBAL puts its
/// objects in the global scope (and promotes one loaded local before);
/// RTLD_NOLOAD gives a handle only for what is there. On any failure
/// nothing changes, and dlerror says why.
///
/// # Safety
/// `name` null or a string.
#[no_mangle]
pub unsafe extern "C" fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void {
    let mode = match crate::loaded::mode(flags) {
        Ok(mode) => mode,
        Err(why) => {
            failed(why);
            return ptr::null_mut();
        }
    };
    if name.is_null() {
        return ptr::addr_of!(SELF).cast_mut().cast();
    }
    let _locked = Locked::take();
    if Image::find().is_none() {
        failed(c"dlopen: this program is linked whole - it holds no shared objects, and cannot load one");
        return ptr::null_mut();
    }
    // SAFETY: the caller's string.
    let asked = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    // There already. RTLD_GLOBAL promotes a late image loaded local (the
    // start image's objects are global already).
    // SAFETY: the dlopen lock is held.
    if let Some(id) = unsafe { named(asked) } {
        if mode.global && id.k > 0 {
            // SAFETY: as above.
            unsafe { LATE.promote(id.k - 1) };
        }
        return handle_of(id);
    }
    if mode.noload {
        failed(c"dlopen: not loaded (RTLD_NOLOAD)");
        return ptr::null_mut();
    }
    // A library in /system/lib, by name; or an unsigned file by its
    // path (k261-macros-2), only with build-code.
    let (library, unsigned) = match crate::imaged::library_name(asked) {
        Some(library) => (library, None),
        None => match unsigned_library(asked) {
            Ok((library, image, code)) => (library, Some((image, code))),
            Err(why) => {
                failed(why);
                return ptr::null_mut();
            }
        },
    };
    // The design's order: the record reserved, then imaged and the map,
    // then the record - or the record given back and nothing changed.
    let mut arrays = None;
    let mut parts = [(0i64, 0usize, 0usize, 0usize); crate::threads::LATE_PARTS_MAX];
    let mut parts_count = 0;
    // SAFETY: the dlopen lock is held.
    let loaded = unsafe {
        crate::loaded::load(&LATE, mode.global, || match load_late(library, mode.global, unsigned) {
            Ok((bias, headers)) => {
                let moved = |(address, bytes): (u64, u64)| (bias.wrapping_add(address as usize), bytes as usize);
                arrays = Some((moved(headers.init), moved(headers.fini)));
                parts_count = headers.tls_count;
                for (part, &(at, template, bytes, size)) in parts.iter_mut().zip(&headers.tls[..headers.tls_count]) {
                    *part = (at, bias.wrapping_add(template as usize), bytes as usize, size as usize);
                }
                Ok((bias, bias.wrapping_add(headers.table as usize)))
            }
            // imaged's reason is dlerror's already.
            Err("") => Err(c""),
            // Why, said (k261-macros-2: "could not be loaded" alone told
            // nobody which step failed).
            Err(why) => {
                failed_because(why);
                Err(c"")
            }
        })
    };
    let n = match loaded {
        Ok(n) => n,
        Err(why) => {
            if !why.is_empty() {
                failed(why);
            }
            return ptr::null_mut();
        }
    };
    // Its thread-locals (shlib-9), in every thread's reserve before any
    // of its code runs.
    if parts_count > 0 {
        crate::threads::add_late_parts(&parts[..parts_count]);
    }
    // Recorded: a constructor's dlopen of it finds it. Its destructors
    // are registered for exit before its constructors run, as glibc's
    // order; then the constructors, each library before those that need
    // it (imaged's array).
    if let Some(((init, init_bytes), (fini, fini_bytes))) = arrays {
        if fini_bytes > 0 {
            // SAFETY: the lock is held; the slot is this image's, written
            // once, before its handler exists.
            unsafe {
                (*FINIS.0.get())[n] = (fini, fini + fini_bytes);
                __cxa_atexit(run_finis, n as *mut c_void, ptr::null_mut());
            }
        }
        for at in (init..init + init_bytes).step_by(8) {
            // SAFETY: a slot of the image's init array, relocated by the
            // kernel: a constructor's address, or 0 or -1 (none).
            let function = unsafe { (at as *const usize).read() };
            if function != 0 && function != usize::MAX {
                // SAFETY: a constructor of the image.
                let function: extern "C" fn() = unsafe { core::mem::transmute(function) };
                function();
            }
        }
    }
    // Its first object is the library asked for.
    handle_of(Id { k: n + 1, o: 0 })
}

/// `dlsym(handle, name)`: the address of `name`, looked up as a dynamic
/// linker does in the objects of the process's images (`symbols`: each
/// object's .dynsym through its hash table):
/// - RTLD_DEFAULT (null) or dlopen(NULL)'s handle: the global scope -
///   the program, its libraries breadth first, then the libraries loaded
///   later with RTLD_GLOBAL, in load order;
/// - a library's handle: it, then what it needs, breadth first;
/// - RTLD_NEXT (shlib-10): the objects after the caller's - in the
///   global scope if the caller's object is in it, else in the caller's
///   own scope - so a wrapper finds what it wraps. `caller` is the
///   caller's return address, from dlsym's C front (libc/c/dlfcn.c).
///
/// Null, with dlerror saying why, for a name no object defines, a
/// thread-local (its address differs by thread, and the image's one
/// block does not say where each library's part is), RTLD_NEXT from an
/// address no object holds, or a program linked whole (no table of
/// objects). An STT_GNU_IFUNC's resolver is called, and its answer
/// given, as a dynamic linker does.
///
/// # Safety
/// `name` a string; `handle` one dlopen gave, RTLD_DEFAULT or RTLD_NEXT.
#[no_mangle]
pub unsafe extern "C" fn __taaj_dlsym(handle: *mut c_void, name: *const c_char, caller: *const c_void) -> *mut c_void {
    if name.is_null() {
        failed(c"dlsym: no name");
        return ptr::null_mut();
    }
    if handle as isize == -1 {
        // SAFETY: the caller's string.
        return unsafe { next(name, caller as usize) };
    }
    let Some(which) = handle_object(handle) else {
        failed(c"dlsym: not a handle dlopen gave");
        return ptr::null_mut();
    };
    if Image::find().is_none() {
        failed(c"dlsym: symbol not found (a program linked whole keeps no symbols to look up)");
        return ptr::null_mut();
    }
    // SAFETY: the caller's string.
    let wanted = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    let _locked = Locked::take();
    // SAFETY: the dlopen lock is held.
    let (all, count) = unsafe { images() };
    if which.is_some_and(|id| id.k >= count || all[id.k].is_none_or(|(image, _)| id.o >= image.count)) {
        failed(c"dlsym: not a handle dlopen gave");
        return ptr::null_mut();
    }
    // SAFETY: as above.
    let (order, length) = unsafe { scope(which) };
    // SAFETY: the lock is held; `wanted` the caller's name.
    unsafe { search(&all, &order[..length], wanted) }
}

/// The object of any image that holds `address`.
///
/// # Safety
/// The dlopen lock is held.
unsafe fn holding(address: usize) -> Option<Id> {
    // SAFETY: the caller's promise.
    let (all, count) = unsafe { images() };
    all[..count].iter().enumerate().find_map(|(k, image)| {
        let (image, _) = image.as_ref()?;
        // SAFETY: an object of an image, mapped whole.
        (0..image.count).find(|&o| unsafe { image.object(o).0.contains(address) }).map(|o| Id { k, o })
    })
}

/// dlsym(RTLD_NEXT, name), called from `caller`.
///
/// # Safety
/// `name` a string.
unsafe fn next(name: *const c_char, caller: usize) -> *mut c_void {
    if Image::find().is_none() {
        failed(c"dlsym: RTLD_NEXT in a program linked whole (it holds one object)");
        return ptr::null_mut();
    }
    // SAFETY: the caller's string.
    let wanted = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    let _locked = Locked::take();
    // SAFETY: the dlopen lock is held.
    let Some(from) = (unsafe { holding(caller) }) else {
        failed(c"dlsym: RTLD_NEXT from code no object holds");
        return ptr::null_mut();
    };
    // SAFETY: as above.
    let (all, _) = unsafe { images() };
    // SAFETY: as above.
    let (global, length) = unsafe { scope(None) };
    let after = match global[..length].iter().position(|&id| id == from) {
        Some(at) => (global, at + 1, length),
        // Not global (a library loaded RTLD_LOCAL): what follows it in
        // its own scope.
        None => {
            // SAFETY: as above.
            let (own, length) = unsafe { scope(Some(from)) };
            (own, 1, length)
        }
    };
    let (order, first, past) = after;
    // SAFETY: as above.
    unsafe { search(&all, &order[first..past], wanted) }
}

/// The first definition of `wanted` in `order`'s objects - or null, and
/// dlerror says why.
///
/// # Safety
/// The dlopen lock is held; `all` is `images()`'s answer under it.
unsafe fn search(all: &[Option<(Image, bool)>; IMAGES], order: &[Id], wanted: &[u8]) -> *mut c_void {
    let mut thread_local = false;
    for &Id { k, o } in order {
        let Some((image, _)) = all[k] else { continue };
        let (object, _) = image.object(o);
        // SAFETY: an object of an image, mapped whole for the program's
        // life.
        let Some(tables) = (unsafe { object.tables() }) else { continue };
        // SAFETY: as above.
        match unsafe { tables.lookup(wanted) } {
            Ok(found) if found.ifunc => {
                // SAFETY: an IFUNC's address is its resolver, a function
                // of no arguments giving the implementation's address.
                let resolve: unsafe extern "C" fn() -> *mut c_void = unsafe { core::mem::transmute(found.address) };
                // SAFETY: as above, and its object stays mapped.
                return unsafe { resolve() };
            }
            Ok(found) => return found.address as *mut c_void,
            Err(crate::symbols::Missing::ThreadLocal) => thread_local = true,
            Err(crate::symbols::Missing::NotFound) => {}
        }
    }
    if thread_local {
        failed(c"dlsym: a thread-local (its address is not looked up at run time yet)");
    } else {
        failed(c"dlsym: symbol not found");
    }
    ptr::null_mut()
}

/// `dlclose(handle)`: nothing is unloaded (RTLD_NODELETE always: code
/// other code points into stays). 0 for a handle dlopen gave; else
/// non-zero, and dlerror says so.
#[no_mangle]
pub extern "C" fn dlclose(handle: *mut c_void) -> c_int {
    match handle_object(handle) {
        Some(_) if !handle.is_null() => 0,
        _ => {
            failed(c"dlclose: not a handle dlopen gave");
            -1
        }
    }
}

/// `dlerror()`: what the last failed call said, once; null if nothing
/// failed since the last ask.
#[no_mangle]
pub extern "C" fn dlerror() -> *mut c_char {
    LAST.swap(ptr::null_mut(), Ordering::Relaxed)
}

/// dlfcn.h's Dl_info.
#[repr(C)]
pub struct DlInfo {
    dli_fname: *const c_char,
    dli_fbase: *mut c_void,
    dli_sname: *const c_char,
    dli_saddr: *mut c_void,
}

/// `dladdr(address, info)`: which object of the process's images holds
/// `address` (its name - the program's path for the program - and where
/// it starts), and the symbol it is in, or the nearest below it (null
/// both if none). 0 if no object holds it, or for a program linked
/// whole.
///
/// # Safety
/// `info` points at a Dl_info.
#[no_mangle]
pub unsafe extern "C" fn dladdr(address: *const c_void, info: *mut DlInfo) -> c_int {
    let address = address as usize;
    let _locked = Locked::take();
    // SAFETY: the dlopen lock is held.
    let (all, count) = unsafe { images() };
    for (image, _) in all[..count].iter().flatten() {
        for o in 0..image.count {
            let (object, name) = image.object(o);
            // SAFETY: an object of an image, mapped whole.
            if !unsafe { object.contains(address) } {
                continue;
            }
            // SAFETY: as above.
            let near = unsafe { object.tables() }.and_then(|tables| unsafe { tables.nearest(address) });
            // SAFETY: the caller's Dl_info.
            unsafe {
                *info = DlInfo {
                    dli_fname: name.as_ptr().cast(),
                    dli_fbase: object.start() as *mut c_void,
                    dli_sname: near.map_or(ptr::null(), |found| found.name.cast()),
                    dli_saddr: near.map_or(ptr::null_mut(), |found| found.address as *mut c_void),
                };
            }
            return 1;
        }
    }
    0
}

// ---- Thread-locals of libraries linked ahead of time (shlib-3) --------
//
// imaged links a program and its libraries into one image with one
// thread-local block (user/src/bin/imaged/link.rs, `combined_template`),
// laid out as libc lays out a static program's (threads.rs). Code built
// position-independent reaches its thread-locals in one of three ways;
// imaged writes the fixed answer for two of them in the image, and these
// two functions are what the code then calls:
// - a TLS descriptor (AArch64's default): the code calls the descriptor's
//   first word with the descriptor's address (x0; x86_64's rax), and
//   adds what comes back to the thread pointer. imaged makes the first
//   word `__taaj_tlsdesc_static` and the second the offset from the
//   thread pointer, fixed since the block is made at the start: this
//   gives the second word back, touching no other register (the
//   descriptor ABI's promise to the caller);
// - the general dynamic model (x86_64's default): the code calls
//   `__tls_get_addr` with a (module, offset) pair; imaged wrote module 1
//   - the one block - and the offset in it.

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl __taaj_tlsdesc_static",
    ".type __taaj_tlsdesc_static, @function",
    "__taaj_tlsdesc_static:",
    "mov rax, [rax + 8]",
    "ret",
    ".size __taaj_tlsdesc_static, . - __taaj_tlsdesc_static",
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl __taaj_tlsdesc_static",
    ".type __taaj_tlsdesc_static, %function",
    "__taaj_tlsdesc_static:",
    "ldr x0, [x0, #8]",
    "ret",
    ".size __taaj_tlsdesc_static, . - __taaj_tlsdesc_static",
);

/// `__tls_get_addr(&{module, offset})`: the address of `offset` in this
/// thread's block - module 1, the start image's one block - or, module 2
/// (shlib-9), `offset` from this thread's thread pointer: a library
/// loaded later, its part in the reserve. Another is a program's bug,
/// and gets null.
///
/// # Safety
/// `index` points at two words.
#[no_mangle]
pub unsafe extern "C" fn __tls_get_addr(index: *const usize) -> *mut c_void {
    // SAFETY: the caller's two words.
    let (module, offset) = unsafe { (*index, *index.add(1)) };
    if module == TLS_MODULE_FROM_THREAD {
        return crate::threads::thread_pointer().wrapping_add(offset) as *mut c_void;
    }
    let block = crate::threads::tls_block();
    if module != 1 || block.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: an offset the linker placed inside the block.
    unsafe { block.add(offset).cast() }
}
