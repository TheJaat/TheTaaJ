//! The C names (the `c` feature, k235-web-1): libc links this crate in,
//! so a C program has a TLS 1.3 client with `#include <taaj/tls.h>`
//! (libc/include/taaj/tls.h says what each call does). NetSurf's http
//! and https fetcher is the first to use it.
//!
//! As the crate is, bytes in and bytes out: the program moves them over
//! its own socket. Two objects, each from its `_new` or `_client` call
//! and given back with its `_free`:
//!
//! - `taaj_tls_trust`: the certificates a client trusts, DER, each
//!   checked as it is added (one this crate cannot read is refused, and
//!   the others are kept: one P-521 root must not take every other's
//!   trust away, as `common/connect.rs` says);
//! - `taaj_tls`: one client connection, for one host name.
//!
//! The server's chain is always checked up to the trust's certificates,
//! for the host name asked for, at the time given: there is no call that
//! turns that off (`Trust::Anyone` is the crate's own tests' alone). The
//! suite is `crypto::Chosen`, the one for real secrets (K180).

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, CStr};
use core::slice;

use crate::x509::{Anchors, Certificate};
use crate::{Alert, ClientConfig, Connection, Error, Trust, CLIENT_RANDOM};

/// The suite: the one for real secrets.
type Suite = crypto::Chosen;

/// The certificates a client trusts (`struct taaj_tls_trust`).
pub struct TaajTlsTrust {
    roots: Vec<Vec<u8>>,
}

/// A client connection (`struct taaj_tls`): the crate's, and what it has
/// to send that the program has not taken yet, and why it ended.
pub struct TaajTls {
    connection: Connection<Suite>,
    output: Vec<u8>,
    sent: usize,
    /// Why it ended, ending in a zero byte; empty while it has not.
    message: Vec<u8>,
}

/// `length` bytes at `data`, or none if `length` is 0.
///
/// # Safety
/// Unless `length` is 0 or `data` is NULL, `data` must point to `length`
/// readable bytes.
unsafe fn input<'a>(data: *const u8, length: usize) -> &'a [u8] {
    if length == 0 || data.is_null() {
        &[]
    } else {
        // SAFETY: the caller's promise.
        unsafe { slice::from_raw_parts(data, length) }
    }
}

/// `length` bytes at `data` to write, or none.
///
/// # Safety
/// Unless `length` is 0 or `data` is NULL, `data` must point to `length`
/// writable bytes.
unsafe fn output<'a>(data: *mut u8, length: usize) -> &'a mut [u8] {
    if length == 0 || data.is_null() {
        &mut []
    } else {
        // SAFETY: the caller's promise.
        unsafe { slice::from_raw_parts_mut(data, length) }
    }
}

/// Whether an alert this side sent says the server's certificate was
/// the fault: not good, not for this name, not valid now, or signed by
/// no one trusted.
pub fn certificate_alert(alert: Alert) -> bool {
    matches!(alert, Alert::BadCertificate | Alert::UnsupportedCertificate | Alert::CertificateExpired | Alert::CertificateUnknown | Alert::UnknownCa)
}

/// What `error` says, for a person: the words taaj_tls_error gives.
pub fn describe(error: Error) -> String {
    match error {
        Error::Sent(alert) if certificate_alert(alert) => format!("the server's certificate was refused: {}", alert.describe()),
        Error::Sent(alert) => format!("the connection was refused: {}", alert.describe()),
        Error::Received(alert) => format!("the server ended the connection (alert {alert})"),
        Error::NotReady => String::from("not connected yet"),
        Error::Closed => String::from("closed"),
        Error::Unsupported => String::from("not on this connection"),
    }
}

impl TaajTls {
    /// Takes what the connection has to send, and notes why it ended.
    fn settle(&mut self) {
        let more = self.connection.take_output();
        if !more.is_empty() {
            if self.sent == self.output.len() {
                self.output.clear();
                self.sent = 0;
            }
            self.output.extend_from_slice(&more);
        }
        if self.message.is_empty() {
            if let Some(error) = self.connection.error() {
                self.message = describe(error).into_bytes();
                self.message.push(0);
            }
        }
    }
}

/// taaj_tls_trust_new: the header's.
#[no_mangle]
pub extern "C" fn taaj_tls_trust_new() -> *mut TaajTlsTrust {
    Box::into_raw(Box::new(TaajTlsTrust { roots: Vec::new() }))
}

/// taaj_tls_trust_add: the header's.
///
/// # Safety
/// `trust` must be NULL or from taaj_tls_trust_new and not freed;
/// `der` must point to `length` readable bytes unless `length` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_trust_add(trust: *mut TaajTlsTrust, der: *const u8, length: usize) -> c_int {
    // SAFETY: NULL or a live trust, as the caller says.
    let Some(trust) = (unsafe { trust.as_mut() }) else { return -1 };
    // SAFETY: the caller's promise.
    let der = unsafe { input(der, length) };
    if der.is_empty() || Certificate::parse(der).is_err() {
        return -1;
    }
    trust.roots.push(der.to_vec());
    0
}

/// taaj_tls_trust_count: the header's.
///
/// # Safety
/// `trust` must be NULL or a live trust.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_trust_count(trust: *const TaajTlsTrust) -> usize {
    // SAFETY: NULL or a live trust.
    unsafe { trust.as_ref() }.map_or(0, |trust| trust.roots.len())
}

/// taaj_tls_trust_free: the header's.
///
/// # Safety
/// `trust` must be NULL or a live trust, not used again.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_trust_free(trust: *mut TaajTlsTrust) {
    if !trust.is_null() {
        // SAFETY: from Box::into_raw, given back once.
        drop(unsafe { Box::from_raw(trust) });
    }
}

/// taaj_tls_client_with: the header's.
///
/// # Safety
/// `host` must be NULL or a string ending in a zero byte; `trust` NULL or
/// a live trust; `random` NULL or TAAJ_TLS_RANDOM readable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_client_with(host: *const c_char, trust: *const TaajTlsTrust, now: i64, random: *const u8) -> *mut TaajTls {
    if host.is_null() || random.is_null() {
        return core::ptr::null_mut();
    }
    // SAFETY: NULL or a live trust.
    let Some(trust) = (unsafe { trust.as_ref() }) else { return core::ptr::null_mut() };
    // SAFETY: a string ending in a zero byte, as the caller says.
    let Ok(host) = unsafe { CStr::from_ptr(host) }.to_str() else { return core::ptr::null_mut() };
    // Each root was read when it was added; read again here only because
    // `Anchors` keeps its own.
    let Ok(anchors) = Anchors::new(trust.roots.clone()) else { return core::ptr::null_mut() };
    let mut bytes = [0u8; CLIENT_RANDOM];
    // SAFETY: TAAJ_TLS_RANDOM readable bytes, as the caller says.
    bytes.copy_from_slice(unsafe { slice::from_raw_parts(random, CLIENT_RANDOM) });
    let config = ClientConfig { name: String::from(host), trust: Trust::Anchors(anchors), now, random: bytes };
    crate::keys::wipe(&mut bytes);
    let Some(connection) = Connection::<Suite>::client(config) else { return core::ptr::null_mut() };
    let mut tls = Box::new(TaajTls { connection, output: Vec::new(), sent: 0, message: Vec::new() });
    tls.settle();
    Box::into_raw(tls)
}

/// taaj_tls_receive: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection; `bytes` `length` readable
/// bytes unless `length` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_receive(tls: *mut TaajTls, bytes: *const u8, length: usize) -> c_int {
    // SAFETY: NULL or a live connection.
    let Some(tls) = (unsafe { tls.as_mut() }) else { return -1 };
    // SAFETY: the caller's promise.
    let result = tls.connection.receive(unsafe { input(bytes, length) });
    tls.settle();
    if result.is_ok() {
        0
    } else {
        -1
    }
}

/// taaj_tls_output: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection; `buffer` `capacity` writable
/// bytes unless `capacity` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_output(tls: *mut TaajTls, buffer: *mut u8, capacity: usize) -> usize {
    // SAFETY: NULL or a live connection.
    let Some(tls) = (unsafe { tls.as_mut() }) else { return 0 };
    tls.settle();
    // SAFETY: the caller's promise.
    let out = unsafe { output(buffer, capacity) };
    let there = &tls.output[tls.sent..];
    let n = there.len().min(out.len());
    out[..n].copy_from_slice(&there[..n]);
    tls.sent += n;
    if tls.sent == tls.output.len() {
        tls.output.clear();
        tls.sent = 0;
    }
    n
}

/// taaj_tls_output_pending: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_output_pending(tls: *mut TaajTls) -> usize {
    // SAFETY: NULL or a live connection.
    let Some(tls) = (unsafe { tls.as_mut() }) else { return 0 };
    tls.settle();
    tls.output.len() - tls.sent
}

/// taaj_tls_connected: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_connected(tls: *const TaajTls) -> c_int {
    // SAFETY: NULL or a live connection.
    unsafe { tls.as_ref() }.map_or(0, |tls| c_int::from(tls.connection.is_connected()))
}

/// taaj_tls_read: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection; `buffer` `capacity` writable
/// bytes unless `capacity` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_read(tls: *mut TaajTls, buffer: *mut u8, capacity: usize) -> usize {
    // SAFETY: NULL or a live connection.
    let Some(tls) = (unsafe { tls.as_mut() }) else { return 0 };
    // SAFETY: the caller's promise.
    tls.connection.read(unsafe { output(buffer, capacity) })
}

/// taaj_tls_write: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection; `bytes` `length` readable
/// bytes unless `length` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_write(tls: *mut TaajTls, bytes: *const u8, length: usize) -> c_int {
    // SAFETY: NULL or a live connection.
    let Some(tls) = (unsafe { tls.as_mut() }) else { return -1 };
    // SAFETY: the caller's promise.
    let result = tls.connection.write(unsafe { input(bytes, length) });
    tls.settle();
    if result.is_ok() {
        0
    } else {
        -1
    }
}

/// taaj_tls_peer_closed: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_peer_closed(tls: *const TaajTls) -> c_int {
    // SAFETY: NULL or a live connection.
    unsafe { tls.as_ref() }.map_or(0, |tls| c_int::from(tls.connection.peer_closed()))
}

/// taaj_tls_close: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_close(tls: *mut TaajTls) {
    // SAFETY: NULL or a live connection.
    if let Some(tls) = unsafe { tls.as_mut() } {
        tls.connection.close();
        tls.settle();
    }
}

/// taaj_tls_error: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_error(tls: *const TaajTls) -> *const c_char {
    // SAFETY: NULL or a live connection.
    match unsafe { tls.as_ref() } {
        Some(tls) if !tls.message.is_empty() => tls.message.as_ptr().cast(),
        _ => core::ptr::null(),
    }
}

/// taaj_tls_certificate_refused: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_certificate_refused(tls: *const TaajTls) -> c_int {
    // SAFETY: NULL or a live connection.
    let refused = unsafe { tls.as_ref() }.and_then(|tls| tls.connection.error()).is_some_and(|error| matches!(error, Error::Sent(alert) if certificate_alert(alert)));
    c_int::from(refused)
}

/// taaj_tls_free: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection, not used again.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_free(tls: *mut TaajTls) {
    if !tls.is_null() {
        // SAFETY: from Box::into_raw, given back once.
        drop(unsafe { Box::from_raw(tls) });
    }
}
