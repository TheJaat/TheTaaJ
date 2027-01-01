//! libtaajui (K275, k275-capi-1): TheTaaJ's window toolkit for C
//! programs - `gui::ui`'s C names (libc/include/taaj/ui.h), as a static
//! library linked before libc.a.
//!
//! This crate is only the library's shell: the toolkit and its checks
//! are in `gui::ui` (tested on the host: cd gui && cargo test --features
//! c). What is here is what a Rust static library needs and libc already
//! has - memory and a panic handler - taken from libc by C names, so
//! that the program has one heap and one way to end:
//!
//! - memory: `malloc`, `free`, `realloc`, `aligned_alloc` - the C
//!   library's own, so a block libtaajui makes and one the program makes
//!   come from the same heap (and the same limits).
//! - a panic: never meant to happen (gui::ui checks everything before
//!   it acts), but if one does it must not unwind into C, which cannot
//!   catch it: the profile is panic = "abort", and the handler says
//!   where on standard error, "[taajui] panic: FILE:LINE", and in the
//!   system log, "[PROGRAM] error: libtaajui panic: FILE:LINE" (a program
//!   started from the panel menu has its standard error in a terminal's
//!   pane, which the AArch64 boot tests do not see), and calls `abort` -
//!   the program ends as a C program's failed assert does.
//!
//! The Rust runtime this crate brings (core, alloc, compiler_builtins)
//! is a second copy beside libc.a's: the Makefile links the archive into
//! one object and makes every name in it local but taaj_ui_*
//! (TAAJUI_PRIVATE), so the two copies never meet at the link.

#![no_std]

extern crate alloc;

// The C names: kept by the link (#[no_mangle] in gui::ui::c).
pub use gui::ui::c;

use core::alloc::{GlobalAlloc, Layout};
use core::ffi::c_void;

extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn free(pointer: *mut c_void);
    fn realloc(pointer: *mut c_void, size: usize) -> *mut c_void;
    fn aligned_alloc(alignment: usize, size: usize) -> *mut c_void;
    fn write(fd: i32, bytes: *const c_void, count: usize) -> isize;
    fn syslog(priority: i32, format: *const core::ffi::c_char, ...);
    fn abort() -> !;
}

/// What malloc's blocks are aligned to (libc/src/memory.rs: 16).
const MALLOC_ALIGN: usize = 16;

struct LibcHeap;

unsafe impl GlobalAlloc for LibcHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // Safety: C's allocators, asked for what Rust asks; a NULL back
        // is Rust's own "no memory" (handle_alloc_error, then the panic
        // handler below).
        unsafe {
            if layout.align() <= MALLOC_ALIGN {
                malloc(layout.size()).cast()
            } else {
                aligned_alloc(layout.align(), layout.size()).cast()
            }
        }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, _layout: Layout) {
        // Safety: a block from alloc above; libc's free takes both kinds.
        unsafe { free(pointer.cast()) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if layout.align() <= MALLOC_ALIGN {
            // Safety: a block from malloc, kept at malloc's alignment.
            return unsafe { realloc(pointer.cast(), size).cast() };
        }
        // An over-aligned block: realloc would lose its alignment.
        // Safety: a new block, the old one's bytes copied, the old freed.
        unsafe {
            let new = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            if !new.is_null() {
                core::ptr::copy_nonoverlapping(pointer, new, layout.size().min(size));
                self.dealloc(pointer, layout);
            }
            new
        }
    }
}

#[global_allocator]
static HEAP: LibcHeap = LibcHeap;

/// Bytes to standard error, as many as go.
fn say(bytes: &[u8]) {
    // Safety: a buffer and its length.
    unsafe {
        write(2, bytes.as_ptr().cast(), bytes.len());
    }
}

/// A number in decimal, into `out`: the digits' slice.
fn decimal(mut n: u32, out: &mut [u8; 10]) -> &[u8] {
    let mut at = out.len();
    loop {
        at -= 1;
        out[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 || at == 0 {
            return &out[at..];
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    say(b"[taajui] panic: ");
    if let Some(place) = info.location() {
        let mut digits = [0u8; 10];
        say(place.file().as_bytes());
        say(b":");
        say(decimal(place.line(), &mut digits));
    }
    say(b"\n");
    // The same in the system log (LOG_ERR, 3). The file name is kept to
    // 200 bytes of a stack buffer with its 0: no allocation here.
    let mut file = [0u8; 201];
    let (name, line) = info.location().map_or((&b"?"[..], 0), |place| (place.file().as_bytes(), place.line()));
    let length = name.len().min(200);
    file[..length].copy_from_slice(&name[..length]);
    // Safety: a format of %s and %u with a 0-ended string and a number.
    unsafe { syslog(3, c"libtaajui panic: %s:%u".as_ptr(), file.as_ptr(), line) };
    // Safety: libc's abort ends the program.
    unsafe { abort() }
}
