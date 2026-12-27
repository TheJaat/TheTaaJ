//! Threads for Rust programs: `spawn` a closure, `join` it.
//!
//! A thread is the kernel's (THREAD_CREATE); everything else is here.
//! Its stack is memory reserved for it, a page taken when touched,
//! with an unmapped page below to catch an overflow. It starts in
//! `trampoline`, which runs the closure and ends the thread with
//! THREAD_EXIT, naming a word the kernel sets to 0 and wakes once the
//! thread runs no more: `join` sleeps on that word, then unmaps the
//! stack - which nothing uses any more.
//!
//! (C programs have pthreads, in the C library, built the same way.)

use alloc::boxed::Box;
use core::sync::atomic::{AtomicU32, Ordering};

use abi::Error;

/// The stack a thread gets unless asked otherwise: 2 MiB, as Rust's
/// std gives - of address space; it costs what is touched.
pub const STACK_DEFAULT: usize = 2 * 1024 * 1024;

struct Start {
    /// 1 while the thread runs; the kernel sets it to 0 at its end.
    running: AtomicU32,
    work: Option<Box<dyn FnOnce() + Send>>,
}

/// A thread started by `spawn`. Dropping it without `join` leaves the
/// thread running, and its stack and record in memory for good.
pub struct JoinHandle {
    start: *mut Start,
    stack: *mut u8,
}

/// Runs `work` on a new thread with a stack of `stack_size` bytes.
pub fn spawn_with(stack_size: usize, work: impl FnOnce() + Send + 'static) -> Result<JoinHandle, Error> {
    let size = (stack_size.max(16 * 1024) as u64).next_multiple_of(crate::page_size());
    let stack = crate::memory_reserve(size, true)?;
    let start = Box::into_raw(Box::new(Start { running: AtomicU32::new(1), work: Some(Box::new(work)) }));
    let top = stack as u64 + size; // a whole number of pages: 16-byte aligned
    let (top, pointer) = thread_block(top);
    match crate::thread_create(trampoline as *const () as u64, top, start as u64, pointer) {
        Ok(_) => Ok(JoinHandle { start, stack }),
        Err(error) => {
            // SAFETY: never handed to a thread.
            drop(unsafe { Box::from_raw(start) });
            let _ = crate::memory_unmap(stack);
            Err(error)
        }
    }
}

/// Bytes at the stack's top kept as the thread's thread-pointer block
/// (x86 and x86-64): all zero.
const THREAD_BLOCK: u64 = 64;

/// The stack's top and the thread pointer a thread starts with. On x86
/// and x86-64 a zeroed block at the top of its stack (signal-safe-1):
/// the C library reads its thread's record through FS (GS on x86) - in
/// the heap's hooks too, which every allocation of a thread of this
/// crate's runs in a C program - and with a base of 0 that read faults.
/// A zeroed block says "no record": not a thread of the C library's.
/// Elsewhere 0, which the C library reads the same way (a thread
/// pointer of 0 is never read through).
fn thread_block(top: u64) -> (u64, u64) {
    if cfg!(any(target_arch = "x86_64", target_arch = "x86")) {
        let block = top - THREAD_BLOCK;
        // The middle: the record's word is just above the pointer on
        // x86 (fs:8, gs:4); the stack's room is below the block. A new
        // reservation is zero already.
        (block, block + THREAD_BLOCK / 2)
    } else {
        (top, 0)
    }
}

/// Runs `work` on a new thread, with the default stack.
pub fn spawn(work: impl FnOnce() + Send + 'static) -> Result<JoinHandle, Error> {
    spawn_with(STACK_DEFAULT, work)
}

extern "C" fn trampoline(start: *mut Start) -> ! {
    // SAFETY: `spawn` made it and keeps it until `join` has seen
    // `running` cleared, which happens only after this thread is done
    // with it.
    let start = unsafe { &mut *start };
    if let Some(work) = start.work.take() {
        work();
    }
    crate::thread_exit(&start.running)
}

impl JoinHandle {
    /// Whether the thread has ended: `join` would not wait.
    pub fn is_finished(&self) -> bool {
        // SAFETY: as in `trampoline`.
        unsafe { (*self.start).running.load(Ordering::Acquire) == 0 }
    }

    /// Waits for the thread to end, then frees its stack.
    pub fn join(self) {
        // SAFETY: as in `trampoline`.
        let running = unsafe { &(*self.start).running };
        while running.load(Ordering::Acquire) != 0 {
            let _ = crate::futex_wait(running, 1, 0);
        }
        // SAFETY: the thread has ended: nothing uses either any more.
        drop(unsafe { Box::from_raw(self.start) });
        let _ = crate::memory_unmap(self.stack);
    }
}
