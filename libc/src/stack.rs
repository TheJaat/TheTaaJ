//! The stack protector's two names (K26): `__stack_chk_guard` and
//! `__stack_chk_fail`.
//!
//! C programs, and libc's own C, are compiled with
//! `-fstack-protector-strong` (the Makefile's TAAJ_CFLAGS). A function
//! with an array or a local whose address is taken copies
//! `__stack_chk_guard` into its frame, between its locals and its return
//! address, as it starts; as it returns it compares the copy with the
//! guard, and calls `__stack_chk_fail` if they differ. A buffer that
//! overflows towards the return address has to go through the copy, so
//! it is seen before the function returns to wherever the overflow says.
//!
//! On both CPUs, for a target that is no operating system clang knows,
//! the guard is this one global (not a word at the thread pointer, as on
//! Linux x86_64). Not on s390x, whose code always reads it at the thread
//! pointer plus 40: there each thread's TCB holds a copy (k172-4).
//! It is made at random by `_start` (lib.rs) before anything else runs, so a program cannot know it in advance, and with
//! its lowest byte 0: a string copied past its room stops at that byte,
//! and cannot write the guard back as it was.

use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicUsize, Ordering};

/// The guard: random from `_start` on. The value before that is never
/// compared: no function of C's is running yet. A word of the CPU's:
/// on i686 the fixed one's low 32 bits (its low byte 0 still).
#[no_mangle]
pub static __stack_chk_guard: AtomicUsize = AtomicUsize::new(0x595e_9fbd_94fd_a700_u64 as usize);

/// Makes the guard: called first by `_start`, before any C function runs
/// (one that started under the old guard would fail as it returned). If
/// the kernel cannot give random bytes, the process ends (exit status
/// 127): it never runs with the fixed, known guard.
pub(crate) fn init() {
    let mut bytes = [0u8; core::mem::size_of::<usize>()];
    crate::random::fill_at_start(&mut bytes);
    __stack_chk_guard.store(usize::from_ne_bytes(bytes) & !0xff, Ordering::Relaxed);
    // s390x (k172-4): the code reads the guard from the TCB (threads.rs's
    // STACK_GUARD_WORD), which threads::init has made with the guard as
    // it was: the main thread's copy made again. Threads made later copy
    // the new one.
    #[cfg(target_arch = "s390x")]
    {
        let tp = crate::threads::tp_register() as *mut usize;
        // SAFETY: threads::init ran first, so tp is the main thread's
        // TCB, STACK_GUARD_WORD + 1 words at least.
        unsafe { tp.add(crate::threads::STACK_GUARD_WORD).write(__stack_chk_guard.load(Ordering::Relaxed)) };
    }
}

extern "C" {
    fn abort() -> !;
    fn write(descriptor: c_int, bytes: *const c_void, count: usize) -> isize;
}

/// Called by a function whose copy of the guard was overwritten: its
/// frame is not what it was, and returning would go wherever the
/// overwrite says. The program ends here, saying so, by SIGABRT.
#[no_mangle]
pub extern "C" fn __stack_chk_fail() -> ! {
    const MESSAGE: &[u8] = b"stack protector: a function's stack frame was overwritten (stack smashing)\n";
    // SAFETY: MESSAGE's bytes; abort takes nothing and does not return.
    unsafe {
        write(2, MESSAGE.as_ptr().cast(), MESSAGE.len());
        abort()
    }
}
