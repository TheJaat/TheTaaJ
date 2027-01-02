//! Random bytes: `getrandom`, `getentropy` and BSD's `arc4random`
//! family, all from the kernel's generator (RANDOM; the kernel's
//! random.rs and chacha.rs say how it is made).
//!
//! None of these blocks or fails for want of entropy: the kernel seeds
//! its generator before the first program starts. RANDOM can still
//! fail: for memory that is not the program's (BadAddress), and for a
//! moment when the machine has no frame for the buffer's page
//! (OutOfMemory, after the kernel's own wait, which a signal can cut
//! short; OutOfMemory is also the answer at the program's own memory
//! limit). OutOfMemory is tried again a few times (Interrupted and
//! TimedOut too, should the kernel ever answer so). What still fails is an error for getrandom and getentropy,
//! which the caller sees, and the end of the program for arc4random,
//! which has no way to say it failed: it never gives bytes the kernel
//! did not fill (webkit-1, from the JavaScriptCore review).

use core::ffi::{c_int, c_uint, c_void};

use crate::errno::{EAGAIN, EFAULT, EINVAL, EIO};

/// getrandom's flags (sys/random.h). Both are accepted and change
/// nothing: there is one generator, and it never blocks.
const GRND_NONBLOCK: c_uint = 1;
const GRND_RANDOM: c_uint = 2;
const GRND_INSECURE: c_uint = 4;

/// How often one piece is asked for when the kernel's answer is one
/// that can pass. OutOfMemory comes after the kernel waited up to
/// abi::memory_manager::WAIT_TICKS for a frame, so a few tries are
/// many seconds.
const TRIES: usize = 8;

/// Why the bytes could not be had.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Failed {
    /// The buffer is not (all) writable memory of this program.
    Fault,
    /// The kernel kept answering with an error that can pass.
    Busy,
    /// Any other answer: never expected from RANDOM.
    Other,
}

impl Failed {
    fn errno(self, busy: c_int) -> c_int {
        match self {
            Failed::Fault => EFAULT,
            Failed::Busy => busy,
            Failed::Other => EIO,
        }
    }
}

/// Whether RANDOM's `error` can pass if asked again.
fn passing(error: abi::Error) -> bool {
    matches!(error, abi::Error::OutOfMemory | abi::Error::Interrupted | abi::Error::TimedOut)
}

/// Fills all of `bytes` from the kernel, a piece (abi::RANDOM_MAX) at a
/// time, each piece asked for again while the error can pass: all of
/// them filled, or an error. (taaj::random stops at a piece's first
/// error, leaving the rest as it was.)
fn fill_slice(bytes: &mut [u8]) -> Result<(), Failed> {
    for piece in bytes.chunks_mut(abi::RANDOM_MAX as usize) {
        let mut tries = 0;
        loop {
            match taaj::random(piece) {
                Ok(()) => break,
                Err(error) if passing(error) => {
                    tries += 1;
                    if tries == TRIES {
                        return Err(Failed::Busy);
                    }
                    taaj::sleep(1);
                }
                Err(abi::Error::BadAddress) => return Err(Failed::Fault),
                Err(_) => return Err(Failed::Other),
            }
        }
    }
    Ok(())
}

/// Fills `length` bytes at `buffer`, or says why not.
///
/// # Safety
/// `buffer` must be valid for writing `length` bytes.
unsafe fn fill(buffer: *mut c_void, length: usize) -> Result<(), Failed> {
    if length == 0 {
        return Ok(());
    }
    if buffer.is_null() {
        return Err(Failed::Fault);
    }
    // SAFETY: the caller's promise.
    let bytes = unsafe { core::slice::from_raw_parts_mut(buffer.cast::<u8>(), length) };
    fill_slice(bytes)
}

/// `getrandom(buffer, length, flags)`: `length` random bytes; returns
/// `length`, never fewer. -1 with EINVAL for an unknown flag, EFAULT for
/// memory that is not the program's, EAGAIN if the kernel could not
/// find the memory for it after several tries (or signals cut every try
/// short), EIO for anything else.
///
/// # Safety
/// `buffer` must be valid for writing `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn getrandom(buffer: *mut c_void, length: usize, flags: c_uint) -> isize {
    if flags & !(GRND_NONBLOCK | GRND_RANDOM | GRND_INSECURE) != 0 {
        return crate::descriptors::fail::<isize>(EINVAL);
    }
    // SAFETY: the caller's promise.
    match unsafe { fill(buffer, length) } {
        Ok(()) => length as isize,
        Err(failed) => crate::descriptors::fail::<isize>(failed.errno(EAGAIN)),
    }
}

/// `getentropy(buffer, length)`: at most 256 random bytes (EIO for more,
/// as OpenBSD and glibc say). 0, or -1: EFAULT for memory that is not
/// the program's, EIO if the kernel did not give them.
///
/// # Safety
/// `buffer` must be valid for writing `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn getentropy(buffer: *mut c_void, length: usize) -> c_int {
    if length > 256 {
        return crate::descriptors::fail(EIO);
    }
    // SAFETY: the caller's promise.
    match unsafe { fill(buffer, length) } {
        Ok(()) => 0,
        Err(failed) => crate::descriptors::fail(failed.errno(EIO)),
    }
}

extern "C" {
    fn abort() -> !;
    fn write(descriptor: c_int, bytes: *const c_void, count: usize) -> isize;
}

/// The end of a program whose arc4random could not have its bytes:
/// arc4random cannot say it failed, and giving bytes the kernel did not
/// fill (zeros, or whatever the buffer held) would hand a caller a
/// predictable key or nonce. So, as OpenBSD's does, it ends the program
/// by SIGABRT, saying why on standard error.
fn unfilled(failed: Failed) -> ! {
    let message: &[u8] = match failed {
        Failed::Fault => b"arc4random: the buffer is not this program's writable memory\n",
        Failed::Busy => b"arc4random: the kernel's random generator kept failing (no memory)\n",
        Failed::Other => b"arc4random: the kernel's random generator failed\n",
    };
    // SAFETY: the message's bytes; abort takes nothing and does not
    // return.
    unsafe {
        write(2, message.as_ptr().cast(), message.len());
        abort()
    }
}

/// Fills `bytes` from the kernel, or ends the program as `unfilled`
/// says: for the library's own secrets (AT_RANDOM's bytes, the key
/// descriptors.rs mixes lock owners with), which must never be zeros
/// or a fixed value.
pub(crate) fn fill_or_end(bytes: &mut [u8]) {
    if let Err(failed) = fill_slice(bytes) {
        unfilled(failed);
    }
}

/// Fills `bytes` from the kernel before the program has started (the
/// stack guard, first thing in `_start`): the C library is not set up,
/// so a failure ends the process at once with exit status 127, without
/// a word - never a guard the kernel did not make.
pub(crate) fn fill_at_start(bytes: &mut [u8]) {
    if fill_slice(bytes).is_err() {
        taaj::exit(127);
    }
}

/// `arc4random_buf(buffer, length)`: `length` random bytes. It returns
/// only when all of them were filled by the kernel; otherwise the
/// program ends (SIGABRT), as `unfilled` says.
///
/// # Safety
/// `buffer` must be valid for writing `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn arc4random_buf(buffer: *mut c_void, length: usize) {
    // SAFETY: the caller's promise.
    if let Err(failed) = unsafe { fill(buffer, length) } {
        unfilled(failed);
    }
}

/// `arc4random()`: a random 32-bit number (or the program's end, as
/// arc4random_buf's).
#[no_mangle]
pub extern "C" fn arc4random() -> u32 {
    let mut bytes = [0u8; 4];
    if let Err(failed) = fill_slice(&mut bytes) {
        unfilled(failed);
    }
    u32::from_le_bytes(bytes)
}

/// `arc4random_uniform(bound)`: a random number below `bound`, every one
/// equally likely (0 for a bound below 2). Plain `arc4random() % bound`
/// would favour the small numbers whenever 2^32 is not a multiple of
/// `bound`; the numbers below 2^32 mod bound are thrown away instead.
#[no_mangle]
pub extern "C" fn arc4random_uniform(bound: u32) -> u32 {
    if bound < 2 {
        return 0;
    }
    let skip = bound.wrapping_neg() % bound; // 2^32 mod bound
    loop {
        let value = arc4random();
        if value >= skip {
            return value % bound;
        }
    }
}
