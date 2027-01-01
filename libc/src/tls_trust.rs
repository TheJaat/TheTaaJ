//! taaj/tls.h (k235-web-1): a TLS client for C programs. The calls
//! that need nothing of the machine are the tls crate's C names
//! (tls/src/c.rs, host-tested there, linked in by lib.rs); these two
//! are libc's, because they need the machine:
//!
//! - `taaj_tls_trust_load`: every `*.der` file in a directory (the
//!   system's is /etc/tls, TAAJ_TLS_TRUST_DIR) added to a trust, through
//!   the same open, read and readdir a C program has - so its namespace's
//!   /etc/tls, as `browse`'s `common/connect.rs` reads it;
//! - `taaj_tls_client` and `taaj_tls_client_options` (tls12-1): a client
//!   whose time is the clock's (CLOCK_REALTIME) and whose random bytes
//!   are the kernel's.

use core::ffi::{c_char, c_int, c_void};

use alloc::vec::Vec;

use tls::c::{taaj_tls_client_options_with, taaj_tls_trust_add, TaajTls, TaajTlsOptions, TaajTlsTrust};

use crate::descriptors::{__taaj_open, close, read};
use crate::status::{closedir, opendir, readdir, DT_REG};

/// The longest file read as a certificate: a public root is 1 to 2 KiB,
/// an RSA-4096 one under 2 KiB; 64 KiB is far past any.
const CERTIFICATE_MAX: usize = 64 << 10;

/// The whole of file `path` (a string ending in a zero byte), if it is
/// no longer than CERTIFICATE_MAX.
///
/// # Safety
/// `path` must end in a zero byte.
unsafe fn whole(path: &[u8]) -> Option<Vec<u8>> {
    // SAFETY: ends in a zero byte, as the caller says.
    let fd = unsafe { __taaj_open(path.as_ptr().cast(), 0) };
    if fd < 0 {
        return None;
    }
    let mut bytes = Vec::new();
    let mut piece = [0u8; 4096];
    let result = loop {
        // SAFETY: `piece` is writable for its length.
        let n = unsafe { read(fd, piece.as_mut_ptr().cast::<c_void>(), piece.len()) };
        if n < 0 {
            break None;
        }
        if n == 0 {
            break Some(bytes);
        }
        bytes.extend_from_slice(&piece[..n as usize]);
        if bytes.len() > CERTIFICATE_MAX {
            break None;
        }
    };
    close(fd);
    result
}

/// taaj_tls_trust_load: the header's.
///
/// # Safety
/// `trust` must be NULL or a live trust; `directory` NULL or a string
/// ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_trust_load(trust: *mut TaajTlsTrust, directory: *const c_char) -> c_int {
    if trust.is_null() || directory.is_null() {
        return -1;
    }
    // SAFETY: a string ending in a zero byte, as the caller says.
    let dir = unsafe { opendir(directory) };
    if dir.is_null() {
        return -1;
    }
    // SAFETY: as above.
    let prefix = unsafe { core::ffi::CStr::from_ptr(directory) }.to_bytes();
    let mut names: Vec<Vec<u8>> = Vec::new();
    loop {
        // SAFETY: an open directory.
        let entry = unsafe { readdir(dir) };
        // SAFETY: NULL at the end, else readdir's entry, live until the
        // next call.
        let Some(entry) = (unsafe { entry.as_ref() }) else { break };
        let name: Vec<u8> = entry.d_name.iter().take_while(|&&b| b != 0).map(|&b| b as u8).collect();
        if entry.d_type == DT_REG && name.ends_with(b".der") {
            names.push(name);
        }
    }
    // SAFETY: opened above, closed once.
    unsafe { closedir(dir) };
    // In byte order, whatever order the directory gave.
    names.sort();
    let mut added = 0;
    for name in names {
        let mut path = Vec::with_capacity(prefix.len() + name.len() + 2);
        path.extend_from_slice(prefix);
        if !prefix.ends_with(b"/") {
            path.push(b'/');
        }
        path.extend_from_slice(&name);
        path.push(0);
        // SAFETY: ends in a zero byte.
        if let Some(der) = unsafe { whole(&path) } {
            // SAFETY: a live trust; `der`'s bytes.
            if unsafe { taaj_tls_trust_add(trust, der.as_ptr(), der.len()) } == 0 {
                added += 1;
            }
        }
    }
    added
}

/// taaj_tls_client: the header's.
///
/// # Safety
/// `host` must be NULL or a string ending in a zero byte; `trust` NULL or
/// a live trust.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_client(host: *const c_char, trust: *const TaajTlsTrust) -> *mut TaajTls {
    // SAFETY: the caller's promises; no options.
    unsafe { taaj_tls_client_options(host, trust, core::ptr::null()) }
}

/// taaj_tls_client_options: the header's.
///
/// # Safety
/// As `taaj_tls_client`; `options` NULL or a `struct taaj_tls_options`
/// of `size` bytes, as tls::c's `taaj_tls_client_options_with` says.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_client_options(host: *const c_char, trust: *const TaajTlsTrust, options: *const TaajTlsOptions) -> *mut TaajTls {
    let mut random = [0u8; tls::CLIENT_RANDOM];
    if taaj::random(&mut random).is_err() {
        return core::ptr::null_mut();
    }
    let now = (taaj::realtime_ns() / 1_000_000_000) as i64;
    // SAFETY: the caller's promises, and TAAJ_TLS_RANDOM bytes.
    let tls = unsafe { taaj_tls_client_options_with(host, trust, options, now, random.as_ptr()) };
    random.fill(0);
    tls
}

// The numbers include/taaj/tls.h and taaj/image.h say, checked at every
// build against the crates': a header that drifted would have C read past
// a buffer, or a limit it does not have.
const _: () = {
    assert!(tls::CLIENT_RANDOM == 192); // TAAJ_TLS_RANDOM
    assert!(tls::c::TLS_1_2 == 0x0303 && tls::c::TLS_1_3 == 0x0304); // TAAJ_TLS_1_2, TAAJ_TLS_1_3
    assert!(image::c::SIDE_MAX == 8192); // TAAJ_IMAGE_SIDE_MAX
    assert!(image::c::PIXELS_MAX == 16 << 20); // TAAJ_IMAGE_PIXELS_MAX
    assert!(image::c::KIND_NONE == 0 && image::c::KIND_PNG == 1 && image::c::KIND_JPEG == 2);
};
