//! latea - the first of two Rust libraries rustlate loads later
//! (k261-macros-1): the shape of a proc-macro in rustc. Built
//! `--crate-type dylib -C prefer-dynamic` against Rust's shared std
//! (libstd-HASH.so), so its late image brings the library in with it,
//! beside the program's own static std - as a proc-macro brings its std
//! into a rustc that has std inside (rustc_driver links std statically).
//!
//! What it does with std, from whichever thread calls it: a thread-local
//! of its own; std's (the current thread, the panic count) through
//! `catch_unwind` of a panic thrown and caught inside the library
//! (libunwind.so finds its tables); a String handed back in a buffer the
//! caller owns, as the proc-macro bridge hands buffers over; and a raw
//! `#[thread_local]` static latb reaches straight into from another late
//! image.
#![feature(thread_local)]

use std::cell::Cell;
use std::panic;
use std::sync::atomic::{AtomicUsize, Ordering};

thread_local! {
    static CALLS: Cell<u32> = const { Cell::new(0) };
}

/// Reached from lateb.so's code directly: a thread-local of this image,
/// named by a library in a later one.
#[thread_local]
#[no_mangle]
pub static mut LATEA_SHARED: u64 = 0x5eed;

static HOOKED: AtomicUsize = AtomicUsize::new(0);

/// Writes what this thread sees into `out` (at most `room` bytes) and
/// gives the length: "calls=N thread=ID caught=yes shared=V".
#[no_mangle]
pub extern "C" fn latea_look(out: *mut u8, room: usize) -> usize {
    let calls = CALLS.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    // A panic thrown and caught here: the library's own unwinding tables,
    // std's panic count (a thread-local) up and down again.
    if HOOKED.swap(1, Ordering::SeqCst) == 0 {
        panic::set_hook(Box::new(|_| {}));
    }
    let caught = panic::catch_unwind(|| {
        if calls > 0 {
            panic!("latea's own panic");
        }
    })
    .is_err();
    let id = format!("{:?}", std::thread::current().id());
    // SAFETY: this thread's own copy.
    let shared = unsafe { LATEA_SHARED };
    let text = format!("calls={calls} thread={id} caught={} shared={shared:x}", if caught { "yes" } else { "no" });
    let n = text.len().min(room);
    // SAFETY: the caller gives `room` bytes at `out`.
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, n) };
    n
}

/// Sets this thread's LATEA_SHARED.
#[no_mangle]
pub extern "C" fn latea_set_shared(value: u64) {
    // SAFETY: this thread's own copy.
    unsafe { LATEA_SHARED = value };
}
