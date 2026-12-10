//! What a program may ask about its own loading: dl_iterate_phdr,
//! getauxval, and dlfcn.h's dlopen, dlsym and the rest.
//!
//! Every program here is one static file, loaded whole by the kernel
//! where its linker put it: there is no dynamic linker, no shared
//! object, nothing loaded later. So:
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
//!   image holds. Loading a library the image does not hold is not built
//!   yet. A program linked whole keeps no symbols: there dlsym finds
//!   nothing, and callers that look up a function "if it is there"
//!   (Rust's std does, for newer Linux calls) do without it, which is
//!   what they are written to do.

use alloc::boxed::Box;
use alloc::vec;
use core::ffi::{c_char, c_int, c_ulong, c_void};
use core::ptr;

use crate::errno::{ENOENT, errno};
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

/// One ELF program header's size, as the kernel copies them.
const PHENT: usize = 56;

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

/// One program header's word at byte `field`.
///
/// # Safety
/// `phdr` holds at least `n + 1` headers.
unsafe fn field(phdr: *const u8, n: usize, field: usize) -> u64 {
    // SAFETY: the caller's promise.
    unsafe { phdr.add(n * PHENT + field).cast::<u64>().read_unaligned() }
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
    if let Some(n) = (0..count).find(|&n| kind(n) == PT_TAAJ_OBJECTS) {
        // SAFETY: imaged's table, mapped read-only for the program's
        // life, at the header's (moved) address: its first word is
        // where it was linked, the second how many objects follow.
        unsafe {
            let table = field(phdr, n, 16) as *const u8;
            let bias = (table as usize).wrapping_sub(table.cast::<usize>().read());
            let objects = table.add(8).cast::<u64>().read() as usize;
            let mut answer = 0;
            for o in 0..objects {
                let entry = table.add(16 + 32 * o).cast::<u64>();
                // The image's one thread-local block is module 1, the
                // program's: the libraries' parts are in it (shlib-3).
                let first = o == 0;
                let has_tls = first && (0..count).any(|n| kind(n) == PT_TLS);
                let mut info = DlPhdrInfo {
                    dlpi_addr: bias.wrapping_add(entry.add(3).read() as usize),
                    // The program's name is "", as glibc gives it.
                    dlpi_name: if first { c"".as_ptr() } else { table.add(entry.read() as usize).cast() },
                    dlpi_phdr: table.add(entry.add(1).read() as usize).cast(),
                    dlpi_phnum: entry.add(2).read() as u16,
                    dlpi_adds: 1,
                    dlpi_subs: 0,
                    dlpi_tls_modid: usize::from(has_tls),
                    dlpi_tls_data: if has_tls { crate::threads::tls_block().cast() } else { ptr::null_mut() },
                };
                answer = callback(&mut info, core::mem::size_of::<DlPhdrInfo>(), data);
                if answer != 0 {
                    break;
                }
            }
            return answer;
        }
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
    let _ = taaj::random(&mut bytes[..]);
    let bytes = Box::leak(bytes).as_mut_ptr();
    match RANDOM.compare_exchange(ptr::null_mut(), bytes, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => bytes,
        Err(first) => first,
    }
}

/// `getauxval(type)`: what the auxiliary vector would say about `type`.
/// The program's headers, their size and number; the page size; the
/// clock's ticks per second; 16 random bytes; 0 for the ids, the flags,
/// the hardware capabilities (not looked at yet), the interpreter's
/// base (there is none) and AT_SECURE. Any other type: 0 and ENOENT.
#[no_mangle]
pub extern "C" fn getauxval(kind: c_ulong) -> c_ulong {
    match kind {
        AT_PHDR => headers().0 as c_ulong,
        AT_PHENT => PHENT as c_ulong,
        AT_PHNUM => headers().1 as c_ulong,
        AT_PAGESZ => crate::system::page_size() as c_ulong,
        AT_CLKTCK => abi::TICKS_PER_SECOND as c_ulong,
        AT_RANDOM => random_bytes() as c_ulong,
        AT_BASE | AT_FLAGS | AT_UID | AT_EUID | AT_GID | AT_EGID | AT_HWCAP | AT_HWCAP2 | AT_SECURE => 0,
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

/// The libraries loaded after the start (none until imaged's LOAD and
/// the kernel's map are built; the design's 32 image bases, the start
/// image's included).
static LATE: crate::loaded::Records<31> = crate::loaded::Records::new();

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

/// The most objects one image's handles name; one more is not given a
/// handle (dlopen fails, saying so).
const MOST: usize = 256;

/// dlopen's handle for the image's object `n` is the address of
/// `HANDLES[n]`: nothing is kept behind it, since nothing is ever
/// unloaded.
static HANDLES: [u8; MOST] = [0; MOST];

/// The image's objects (imaged's PT_TAAJ_OBJECTS, shlib-6), as
/// `symbols` reads them: (each object, its name), the program first.
/// None for a program linked whole, which has no such table.
struct Image {
    table: *const u8,
    bias: usize,
    count: usize,
}

impl Image {
    fn find() -> Option<Image> {
        let (phdr, count) = headers();
        // SAFETY: `count` headers of PHENT bytes each at `phdr`.
        let kind = |n: usize| unsafe { phdr.add(n * PHENT).cast::<u32>().read_unaligned() };
        let n = (0..count).find(|&n| kind(n) == PT_TAAJ_OBJECTS)?;
        // SAFETY: imaged's table, mapped read-only for the program's
        // life, at the header's (moved) address (`dl_iterate_phdr`).
        unsafe {
            let table = field(phdr, n, 16) as *const u8;
            let bias = (table as usize).wrapping_sub(table.cast::<usize>().read());
            let count = (table.add(8).cast::<u64>().read() as usize).min(MOST);
            Some(Image { table, bias, count })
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

    /// The object named `name` (by `symbols::same_object`).
    fn named(&self, name: &[u8]) -> Option<usize> {
        (0..self.count).find(|&o| crate::symbols::same_object(name, self.object(o).1))
    }

    /// The objects a handle for object `o` searches, in order: it, then
    /// what it needs, breadth first, each once - a dynamic linker's
    /// dependency order. `o` None: every object, in the image's order
    /// (the program, then its libraries breadth first).
    fn scope(&self, o: Option<usize>) -> ([usize; MOST], usize) {
        let mut order = [0usize; MOST];
        let Some(first) = o else {
            for (n, slot) in order.iter_mut().enumerate().take(self.count) {
                *slot = n;
            }
            return (order, self.count);
        };
        let mut seen = [false; MOST];
        let (mut length, mut next) = (1, 0);
        order[0] = first;
        seen[first] = true;
        while next < length {
            let (object, _) = self.object(order[next]);
            next += 1;
            // SAFETY: an object of the image, mapped whole.
            if let Some(tables) = unsafe { object.tables() } {
                // SAFETY: as above.
                unsafe {
                    tables.needed(|name| {
                        if let Some(n) = self.named(name) {
                            if !seen[n] && length < MOST {
                                seen[n] = true;
                                order[length] = n;
                                length += 1;
                            }
                        }
                    })
                };
            }
        }
        (order, length)
    }
}

/// Which object a handle names: Some(None) for the program's own
/// (every object), Some(Some(n)) for object n's, None for no handle.
fn handle_object(handle: *mut c_void) -> Option<Option<usize>> {
    let address = handle as usize;
    let first = HANDLES.as_ptr() as usize;
    if handle.is_null() || ptr::eq(handle.cast_const().cast(), ptr::addr_of!(SELF)) {
        Some(None)
    } else if (first..first + MOST).contains(&address) {
        Some(Some(address - first))
    } else {
        None
    }
}

/// `dlopen(name, flags)`: with a null name, a handle for the program and
/// everything linked with it. With a name, a handle for that library if
/// imaged linked it into this program's image (by its name or its last
/// part: "libm.so" and "/system/lib/libm.so" are the same). Loading a
/// library the image does not hold is not built yet (K216 step 5's
/// second half): that fails, and dlerror says so. RTLD_NOLOAD changes
/// nothing - nothing is loaded either way.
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
    let Some(image) = Image::find() else {
        failed(c"dlopen: this program is linked whole - it holds no shared objects, and loading one later is not built yet");
        return ptr::null_mut();
    };
    // SAFETY: the caller's string.
    let asked = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    // An object of the start image: there already, and in the global
    // scope already (RTLD_GLOBAL changes nothing for it).
    if let Some(o) = image.named(asked) {
        return ptr::addr_of!(HANDLES[o]).cast_mut().cast();
    }
    if mode.noload {
        failed(c"dlopen: not loaded (RTLD_NOLOAD)");
        return ptr::null_mut();
    }
    // A load, in the design's order: the record reserved, then the map,
    // then the record - or the record given back and nothing changed.
    // The map (imaged's LOAD, the kernel's PROCESS_MAP_IMAGE) waits for
    // TheJat-WSL's answer on the design (mailbox 130).
    // SAFETY: the dlopen lock is held.
    let loaded = unsafe {
        crate::loaded::load(&LATE, mode.global, || Err(c"dlopen: not linked into this program's image (loading a library later is not built yet)"))
    };
    match loaded {
        Ok(_) => unreachable!("nothing is mapped yet"),
        Err(why) => {
            failed(why);
            ptr::null_mut()
        }
    }
}

/// `dlsym(handle, name)`: the address of `name`, looked up as a dynamic
/// linker does in the objects imaged linked into this program
/// (`symbols`: each object's .dynsym through its hash table):
/// - RTLD_DEFAULT (null) or dlopen(NULL)'s handle: every object, the
///   program first, then its libraries breadth first;
/// - a library's handle: it, then what it needs, breadth first.
///
/// Null, with dlerror saying why, for a name no object defines, a
/// thread-local (its address differs by thread, and the image's one
/// block does not say where each library's part is), RTLD_NEXT (it
/// needs the caller's address: not yet), or a program linked whole
/// (no table of objects). An STT_GNU_IFUNC's resolver is called, and
/// its answer given, as a dynamic linker does.
///
/// # Safety
/// `name` a string; `handle` one dlopen gave, or RTLD_DEFAULT.
#[no_mangle]
pub unsafe extern "C" fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    if name.is_null() {
        failed(c"dlsym: no name");
        return ptr::null_mut();
    }
    if handle as isize == -1 {
        failed(c"dlsym: RTLD_NEXT is not supported yet");
        return ptr::null_mut();
    }
    let Some(which) = handle_object(handle) else {
        failed(c"dlsym: not a handle dlopen gave");
        return ptr::null_mut();
    };
    let Some(image) = Image::find() else {
        failed(c"dlsym: symbol not found (a program linked whole keeps no symbols to look up)");
        return ptr::null_mut();
    };
    if which.is_some_and(|o| o >= image.count) {
        failed(c"dlsym: not a handle dlopen gave");
        return ptr::null_mut();
    }
    // SAFETY: the caller's string.
    let wanted = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    let _locked = Locked::take();
    let (order, length) = image.scope(which);
    let mut thread_local = false;
    for &o in &order[..length] {
        let (object, _) = image.object(o);
        // SAFETY: an object of the image, mapped whole for the
        // program's life.
        let Some(tables) = (unsafe { object.tables() }) else { continue };
        // SAFETY: as above.
        match unsafe { tables.lookup(wanted) } {
            Ok(found) if found.ifunc => {
                // SAFETY: an IFUNC's address is its resolver, a function
                // of no arguments giving the implementation's address.
                let resolve: unsafe extern "C" fn() -> *mut c_void = unsafe { core::mem::transmute(found.address) };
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

/// `dlclose(handle)`: nothing is unloaded (the objects are the image's,
/// for the program's life). 0 for a handle dlopen gave; else non-zero,
/// and dlerror says so.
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

/// `dladdr(address, info)`: which object of the image holds `address`
/// (its name - the program's path for the program - and where it
/// starts), and the symbol it is in, or the nearest below it (null
/// both if none). 0 if no object holds it, or for a program linked
/// whole.
///
/// # Safety
/// `info` points at a Dl_info.
#[no_mangle]
pub unsafe extern "C" fn dladdr(address: *const c_void, info: *mut DlInfo) -> c_int {
    let Some(image) = Image::find() else { return 0 };
    let address = address as usize;
    let _locked = Locked::take();
    for o in 0..image.count {
        let (object, name) = image.object(o);
        // SAFETY: an object of the image, mapped whole.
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
/// thread's block. Module 1 is the only one (the image's one block);
/// another is a program's bug, and gets null.
///
/// # Safety
/// `index` points at two words.
#[no_mangle]
pub unsafe extern "C" fn __tls_get_addr(index: *const usize) -> *mut c_void {
    // SAFETY: the caller's two words.
    let (module, offset) = unsafe { (*index, *index.add(1)) };
    let block = crate::threads::tls_block();
    if module != 1 || block.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: an offset the linker placed inside the block.
    unsafe { block.add(offset).cast() }
}
