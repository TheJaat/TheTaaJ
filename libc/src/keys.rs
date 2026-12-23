//! taaj/keys.h (kernel-keyring-1, M4): the kernel's signing key, kept by
//! keyd, for C programs - kernel-sign's `--keyring` form. The header
//! says what each call does; this file says how.
//!
//! taaj_kernel_sign puts the bytes in a memory object made for them
//! alone and asks keyd's SignMemory; keyd copies the object before it
//! signs (keyd.rs `copied` says why), and the object is closed here
//! after the answer.

use crate::errno::{errno, EACCES, EAGAIN, EINVAL, EIO, ENOENT, ENOMEM};
use core::ffi::{c_char, c_int, c_void, CStr};
use core::sync::atomic::Ordering;
use taaj::keyring::{Key, KeyError, Keyring, Kind, LENGTH, LOCKED, NO_SUCH, SIGN_MEMORY_MAX};

fn fail(code: c_int) -> c_int {
    errno.store(code, Ordering::Relaxed);
    -1
}

/// keyd's answer as errno (the header's list).
fn reason(error: KeyError) -> c_int {
    match error {
        KeyError::Refused(NO_SUCH, _) => ENOENT,
        KeyError::Refused(LOCKED, _) => EAGAIN,
        KeyError::Refused(LENGTH, _) => EINVAL,
        KeyError::Refused(_, _) => EACCES,
        KeyError::Unreachable(_) => EIO,
    }
}

/// The kernel signing key `name` - a name starting "kernel." - opened on
/// keyring.admin, or made there if `make` and there is none.
///
/// # Safety
/// `name` must be NULL or a string ending in a zero byte.
unsafe fn kernel_key(name: *const c_char, make: bool) -> Result<Key, c_int> {
    if name.is_null() {
        return Err(EINVAL);
    }
    // SAFETY: a string ending in a zero byte, as the caller says.
    let name = unsafe { CStr::from_ptr(name) }.to_str().map_err(|_| EINVAL)?;
    if !name.starts_with("kernel.") || name.len() == "kernel.".len() {
        return Err(EINVAL);
    }
    let admin = Keyring::admin().ok_or(ENOENT)?;
    match admin.open(name) {
        Err(KeyError::Refused(NO_SUCH, _)) if make => admin.make_kept(Kind::Sign, name).map_err(reason),
        opened => opened.map_err(reason),
    }
}

/// taaj_kernel_key: the header's.
///
/// # Safety
/// `name` must be NULL or a string ending in a zero byte; `public_key`
/// NULL or 32 writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_kernel_key(name: *const c_char, make: c_int, public_key: *mut u8) -> c_int {
    if public_key.is_null() {
        return fail(EINVAL);
    }
    // SAFETY: as this function's.
    let key = match unsafe { kernel_key(name, make != 0) } {
        Ok(key) => key,
        Err(code) => return fail(code),
    };
    match key.public() {
        Ok(public) => {
            // SAFETY: 32 writable bytes, as the caller says.
            unsafe { public_key.copy_from_nonoverlapping(public.as_ptr(), public.len()) };
            0
        }
        Err(error) => fail(reason(error)),
    }
}

/// taaj_kernel_sign: the header's.
///
/// # Safety
/// `name` must be NULL or a string ending in a zero byte; `data` NULL or
/// `size` readable bytes; `signature` NULL or 64 writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_kernel_sign(name: *const c_char, data: *const c_void, size: usize, signature: *mut u8) -> c_int {
    if data.is_null() || signature.is_null() || size == 0 || size as u64 > SIGN_MEMORY_MAX {
        return fail(EINVAL);
    }
    // SAFETY: as this function's.
    let key = match unsafe { kernel_key(name, false) } {
        Ok(key) => key,
        Err(code) => return fail(code),
    };
    let Ok(memory) = taaj::memory_create(size as u64) else { return fail(ENOMEM) };
    // SAFETY: `size` readable bytes, as the caller says.
    let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size) };
    let step = abi::MEMORY_COPY_MAX as usize;
    let written = bytes.chunks(step).enumerate().try_for_each(|(n, piece)| taaj::memory_write_or_map(memory, (n * step) as u64, piece).map_err(|_| EIO));
    let signed = written.and_then(|()| key.sign_memory(memory, size as u64).map_err(reason));
    // Closed, not zeroed: it holds only the bytes to sign, which are not
    // secret (MaK-WSL's question, mail 494). keyd closed its handle after
    // copying, so this was the last one and the kernel frees the object.
    let _ = taaj::close(memory);
    match signed {
        Ok(made) => {
            // SAFETY: 64 writable bytes, as the caller says.
            unsafe { signature.copy_from_nonoverlapping(made.as_ptr(), made.len()) };
            0
        }
        Err(code) => fail(code),
    }
}
