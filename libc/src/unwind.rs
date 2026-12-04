//! The unwinder's two calls a backtrace makes (`_Unwind_Backtrace`,
//! `_Unwind_GetIP`), until there is an unwinder for TheTaaJ (J16).
//!
//! Rust's std (J15) prints a backtrace when a program panics, by walking
//! its stack with them. With no unwinder there are no frames to walk:
//! `_Unwind_Backtrace` says at once that the stack has ended, and the
//! backtrace is empty - nothing is made up. J16 replaces both with a
//! real unwinder (`.eh_frame_hdr`, which every program already has).

use core::ffi::{c_int, c_void};

/// `_URC_END_OF_STACK`: the walk is over.
const END_OF_STACK: c_int = 5;

/// `_Unwind_Backtrace(trace, argument)`: calls `trace` for each frame -
/// here none: the end of the stack, at once.
#[no_mangle]
pub extern "C" fn _Unwind_Backtrace(_trace: *const c_void, _argument: *mut c_void) -> c_int {
    END_OF_STACK
}

/// `_Unwind_GetIP(context)`: a frame's instruction address. Never called
/// with a frame (`_Unwind_Backtrace` gives none): 0.
#[no_mangle]
pub extern "C" fn _Unwind_GetIP(_context: *const c_void) -> usize {
    0
}
