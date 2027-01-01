//! The C names (the `c` feature, k235-web-1): libc links this crate in,
//! so a C program has a TLS client with `#include <taaj/tls.h>`
//! (libc/include/taaj/tls.h says what each call does): TLS 1.3, and 1.2
//! and ALPN for a program that asks for them at creation (tls12-1,
//! `struct taaj_tls_options`). NetSurf's http and https fetcher is the
//! first to use it.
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
use crate::{alpn_ok, Alert, ClientConfig, ClientOptions, Connection, Error, Trust, Version, CLIENT_RANDOM};

/// The suite: the one for real secrets.
type Suite = crypto::Chosen;

/// The certificates a client trusts (`struct taaj_tls_trust`).
pub struct TaajTlsTrust {
    roots: Vec<Vec<u8>>,
}

/// A client connection (`struct taaj_tls`): the crate's, and what it has
/// to send that the program has not taken yet, and why it ended.
pub struct TaajTls {
    pub(crate) connection: Connection<Suite>,
    output: Vec<u8>,
    sent: usize,
    /// Why it ended, ending in a zero byte; empty while it has not.
    message: Vec<u8>,
    /// What the handshake agreed, kept once connected (so that what the
    /// calls below hand out lives until taaj_tls_free, whatever happens
    /// to the connection after): None before.
    agreed: Option<Agreed>,
}

/// What a connection agreed, as the C calls give it.
struct Agreed {
    /// TAAJ_TLS_1_2 or TAAJ_TLS_1_3.
    version: c_int,
    /// The suite's IANA name, ending in a zero byte.
    suite: Vec<u8>,
    /// The protocol ALPN chose, ending in a zero byte; None if none was.
    /// It is one the program offered, from a C string: no zero byte in it.
    alpn: Option<Vec<u8>>,
    /// The server's chain, DER, the leaf first, as it sent it.
    chain: Vec<Vec<u8>>,
}

/// `struct taaj_tls_options` (tls12-1): what a client offers beyond
/// 1.3. Its first field is its size, so that a later version may add
/// fields without breaking programs built before. A field is only ever
/// added at the end - never in the padding after `min_version`, which
/// would not change the size, so that an older library would not see it.
#[repr(C)]
pub struct TaajTlsOptions {
    pub size: usize,
    pub min_version: c_int,
    pub alpn: *const *const c_char,
    pub alpn_count: usize,
}

/// The largest `size` taken: far past any struct of options a later
/// version will have; a size past it is a program's mistake, not a
/// struct (and no slice is made of it).
const OPTIONS_MAX: usize = 4096;

/// TAAJ_TLS_1_2 and TAAJ_TLS_1_3: `min_version`'s, and
/// taaj_tls_version's.
pub const TLS_1_2: c_int = 0x0303;
pub const TLS_1_3: c_int = 0x0304;

/// What taaj_tls_error says once a TLS 1.2 connection's AES-GCM key has
/// sealed all it may (docs/design/tls12.md): writing has ended, reading
/// goes on. Static, so that a fault after it (reading goes on) can be
/// said in its place without freeing what a program may still hold.
pub const WORN_OUT: &CStr = c"closed: the connection's key has sealed all it may; a new connection is needed";

/// `options` as the crate's, or None if they are not ones allowed.
/// NULL is none: TLS 1.3 alone, no ALPN.
///
/// # Safety
/// `options` must be NULL, or point to `options.size` readable bytes
/// whose first are a `struct taaj_tls_options`; its `alpn`, unless
/// `alpn_count` is 0, to `alpn_count` pointers, each NULL or a string
/// ending in a zero byte.
unsafe fn client_options(options: *const TaajTlsOptions) -> Option<ClientOptions> {
    if options.is_null() {
        return Some(ClientOptions::default());
    }
    // The size first, alone: it says how much may be read.
    // SAFETY: at least a size_t readable, as the caller says.
    let size = unsafe { options.cast::<usize>().read_unaligned() };
    let known = core::mem::size_of::<TaajTlsOptions>();
    if !(known..=OPTIONS_MAX).contains(&size) {
        return None;
    }
    // A newer program's fields past ours: only if they are zero (not
    // asked for), else refused - what is asked for is never ignored.
    // SAFETY: `size` readable bytes, as the caller says.
    let past = unsafe { slice::from_raw_parts(options.cast::<u8>().add(known), size - known) };
    if past.iter().any(|&byte| byte != 0) {
        return None;
    }
    // SAFETY: a whole struct taaj_tls_options there (size >= known).
    let options = unsafe { options.read_unaligned() };
    let tls12 = match options.min_version {
        0 | TLS_1_3 => false,
        TLS_1_2 => true,
        _ => return None,
    };
    let mut alpn = Vec::new();
    if options.alpn_count > 0 {
        // Each name takes at least 2 of the list's 2^16 - 3 bytes: a count
        // past that is refused before any pointer is read.
        if options.alpn.is_null() || options.alpn_count > (0xFFFF - 2) / 2 {
            return None;
        }
        // SAFETY: `alpn_count` pointers, as the caller says.
        let names = unsafe { slice::from_raw_parts(options.alpn, options.alpn_count) };
        let mut total = 0usize;
        for &name in names {
            if name.is_null() {
                return None;
            }
            // SAFETY: a string ending in a zero byte, as the caller says.
            let name = unsafe { CStr::from_ptr(name) }.to_bytes();
            // Stop at once past what ALPN can hold (alpn_ok checks it
            // again, with the rest), not after copying all.
            total += 1 + name.len();
            if name.is_empty() || name.len() > 255 || total > 0xFFFF - 2 {
                return None;
            }
            alpn.push(name.to_vec());
        }
        if !alpn_ok(&alpn) {
            return None;
        }
    }
    Some(ClientOptions { tls12, alpn })
}

/// `bytes` and a zero byte.
fn c_string(bytes: &[u8]) -> Vec<u8> {
    let mut string = Vec::with_capacity(bytes.len() + 1);
    string.extend_from_slice(bytes);
    string.push(0);
    string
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
                self.message = c_string(describe(error).as_bytes());
            }
        }
        if self.agreed.is_none() && self.connection.is_connected() {
            let version = match self.connection.version() {
                Some(Version::Tls12) => TLS_1_2,
                Some(Version::Tls13) => TLS_1_3,
                None => return,
            };
            let Some(suite) = self.connection.suite_name() else { return };
            self.agreed = Some(Agreed {
                version,
                suite: c_string(suite.as_bytes()),
                alpn: self.connection.alpn().map(c_string),
                chain: self.connection.peer_certificates().to_vec(),
            });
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
    // SAFETY: the caller's promises; no options.
    unsafe { taaj_tls_client_options_with(host, trust, core::ptr::null(), now, random) }
}

/// taaj_tls_client_options_with: the header's.
///
/// # Safety
/// As `taaj_tls_client_with`; `options` as `client_options` says.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_client_options_with(host: *const c_char, trust: *const TaajTlsTrust, options: *const TaajTlsOptions, now: i64, random: *const u8) -> *mut TaajTls {
    if host.is_null() || random.is_null() {
        return core::ptr::null_mut();
    }
    // SAFETY: NULL or a live trust.
    let Some(trust) = (unsafe { trust.as_ref() }) else { return core::ptr::null_mut() };
    // SAFETY: the caller's promise.
    let Some(options) = (unsafe { client_options(options) }) else { return core::ptr::null_mut() };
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
    let Some(connection) = Connection::<Suite>::client_with_options(config, options) else { return core::ptr::null_mut() };
    let mut tls = Box::new(TaajTls { connection, output: Vec::new(), sent: 0, message: Vec::new(), agreed: None });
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
        Some(tls) if tls.connection.worn_out() => WORN_OUT.as_ptr(),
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

/// taaj_tls_version: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_version(tls: *const TaajTls) -> c_int {
    // SAFETY: NULL or a live connection.
    unsafe { tls.as_ref() }.and_then(|tls| tls.agreed.as_ref()).map_or(0, |agreed| agreed.version)
}

/// taaj_tls_cipher_name: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_cipher_name(tls: *const TaajTls) -> *const c_char {
    // SAFETY: NULL or a live connection.
    unsafe { tls.as_ref() }.and_then(|tls| tls.agreed.as_ref()).map_or(core::ptr::null(), |agreed| agreed.suite.as_ptr().cast())
}

/// taaj_tls_alpn: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_alpn(tls: *const TaajTls) -> *const c_char {
    // SAFETY: NULL or a live connection.
    let agreed = unsafe { tls.as_ref() }.and_then(|tls| tls.agreed.as_ref());
    agreed.and_then(|agreed| agreed.alpn.as_ref()).map_or(core::ptr::null(), |name| name.as_ptr().cast())
}

/// taaj_tls_peer_certificate_count: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_peer_certificate_count(tls: *const TaajTls) -> usize {
    // SAFETY: NULL or a live connection.
    unsafe { tls.as_ref() }.and_then(|tls| tls.agreed.as_ref()).map_or(0, |agreed| agreed.chain.len())
}

/// taaj_tls_peer_certificate: the header's.
///
/// # Safety
/// `tls` must be NULL or a live connection; `length` NULL or a writable
/// size_t.
#[no_mangle]
pub unsafe extern "C" fn taaj_tls_peer_certificate(tls: *const TaajTls, index: usize, length: *mut usize) -> *const u8 {
    // SAFETY: NULL or a writable size_t, as the caller says.
    let Some(length) = (unsafe { length.as_mut() }) else { return core::ptr::null() };
    *length = 0;
    // SAFETY: NULL or a live connection.
    let agreed = unsafe { tls.as_ref() }.and_then(|tls| tls.agreed.as_ref());
    match agreed.and_then(|agreed| agreed.chain.get(index)) {
        Some(der) => {
            *length = der.len();
            der.as_ptr()
        }
        None => core::ptr::null(),
    }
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
