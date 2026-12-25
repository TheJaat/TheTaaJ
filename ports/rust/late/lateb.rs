//! lateb - the second Rust library rustlate loads later (k261-macros-1),
//! as rustc loads a second proc-macro crate: Rust's shared std is already
//! in the process then, in latea's late image, so this library's image
//! names std's thread-locals, and latea's LATEA_SHARED, in an image
//! loaded before it - each a constant place from the thread pointer,
//! which imaged reads from that image's objects' table.
#![feature(thread_local)]

use std::cell::RefCell;
use std::panic;

extern "C" {
    #[thread_local]
    static mut LATEA_SHARED: u64;
}

thread_local! {
    static SEEN: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// Adds `value` to this thread's list, reads latea's thread-local
/// straight from its image, panics and catches it, and writes
/// "seen=N sum=S shared=V caught=yes thread=ID" into `out`.
#[no_mangle]
pub extern "C" fn lateb_look(value: u64, out: *mut u8, room: usize) -> usize {
    let (n, sum) = SEEN.with(|s| {
        let mut s = s.borrow_mut();
        s.push(value);
        (s.len(), s.iter().sum::<u64>())
    });
    // SAFETY: this thread's own copy of latea's.
    let shared = unsafe { LATEA_SHARED };
    let caught = panic::catch_unwind(|| {
        if n > 0 {
            panic!("lateb's own panic");
        }
    })
    .is_err();
    let id = format!("{:?}", std::thread::current().id());
    let text = format!("seen={n} sum={sum} shared={shared:x} caught={} thread={id}", if caught { "yes" } else { "no" });
    let k = text.len().min(room);
    // SAFETY: the caller gives `room` bytes at `out`.
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, k) };
    k
}

/// Sets this thread's LATEA_SHARED from here: latea reads it back.
#[no_mangle]
pub extern "C" fn lateb_set_shared(value: u64) {
    // SAFETY: this thread's own copy of latea's.
    unsafe { LATEA_SHARED = value };
}
