//! The C names (the `c` feature, k235-web-1): an HTTP/1.1 answer read
//! as its bytes come, for C programs - `#include <taaj/http.h>` (libc's
//! include/taaj/http.h says what each call does). NetSurf's http and
//! https fetcher is the first to use it: it sends the request itself,
//! and gives every byte that comes back to `taaj_http_push`.
//!
//! The framing is `response::Reader`'s: chunks, a length, or until the
//! connection closes; a 1xx passed over; every size bounded (the head by
//! `HEAD_MAX`, the body by the caller's limit). A body sent in gzip or
//! deflate (`Content-Encoding`, as `browse`'s `common/fetch.rs` asks
//! for them) is held until it is whole and then given undone, at most
//! the same limit once undone - and then its Content-Encoding and
//! Content-Length headers are not among the headers given, since they
//! no longer say what the body is.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, CStr};
use core::slice;

use crate::response::{Error, Reader};

/// How a body comes, by its Content-Encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding {
    Identity,
    Gzip,
    Deflate,
}

/// The coding a Content-Encoding header names: one, or none (identity);
/// more than one, or one not known, is refused with the reason.
pub fn coding(header: Option<&str>) -> Result<Coding, &'static [u8]> {
    let Some(header) = header else { return Ok(Coding::Identity) };
    let names: Vec<String> = header.split(',').map(|name| name.trim().to_ascii_lowercase()).filter(|name| !name.is_empty() && name != "identity").collect();
    match names.as_slice() {
        [] => Ok(Coding::Identity),
        [one] if one == "gzip" || one == "x-gzip" => Ok(Coding::Gzip),
        [one] if one == "deflate" => Ok(Coding::Deflate),
        [_] => Err(b"sent in an encoding this reader cannot undo\0"),
        _ => Err(b"sent in encodings one inside another\0"),
    }
}

/// An answer being read (`struct taaj_http`).
pub struct TaajHttp {
    reader: Reader,
    limit: usize,
    /// The head's headers, each name and value ending in a zero byte,
    /// once the head has come.
    headers: Option<Vec<(Vec<u8>, Vec<u8>)>>,
    /// The head's status, kept once it has come.
    status: c_int,
    coding: Coding,
    /// A coded body, held until it is whole.
    held: Vec<u8>,
    /// Body bytes ready for taaj_http_body.
    ready: Vec<u8>,
    taken: usize,
    /// 1 whole, -1 refused, 0 neither yet.
    state: c_int,
    /// Why it was refused, ending in a zero byte.
    why: &'static [u8],
}

fn reason(error: Error) -> &'static [u8] {
    match error {
        Error::TooBig => b"larger than the limit\0",
        Error::HeadTooBig => b"an answer head too long\0",
        Error::Malformed => b"not an HTTP answer it can read\0",
        Error::Cut => b"the connection ended before the answer did\0",
    }
}

impl TaajHttp {
    fn refuse(&mut self, why: &'static [u8]) -> c_int {
        self.state = -1;
        self.why = why;
        self.ready.clear();
        self.taken = 0;
        self.held.clear();
        -1
    }

    /// Once the head has come: its headers copied for C, and how its
    /// body is coded.
    fn noted(&mut self) -> Result<(), &'static [u8]> {
        if self.headers.is_some() {
            return Ok(());
        }
        let Some(headers) = self.reader.headers() else { return Ok(()) };
        let status = self.reader.status().map_or(0, c_int::from);
        let found = headers.iter().find(|(name, _)| name == "content-encoding").map(|(_, value)| value.as_str());
        self.coding = coding(found)?;
        let coded = self.coding != Coding::Identity;
        let mut copied = Vec::new();
        for (name, value) in headers {
            if coded && (name == "content-encoding" || name == "content-length") {
                continue;
            }
            // A zero byte in a header would cut it short for C: such a
            // header is not one a server means.
            if name.contains('\0') || value.contains('\0') {
                return Err(b"not an HTTP answer it can read\0");
            }
            let mut n = name.clone().into_bytes();
            n.push(0);
            let mut v = value.clone().into_bytes();
            v.push(0);
            copied.push((n, v));
        }
        self.headers = Some(copied);
        self.status = status;
        Ok(())
    }

    /// Body bytes that came: ready, or held until whole.
    fn arrived(&mut self, bytes: Vec<u8>) -> Result<(), &'static [u8]> {
        if self.coding == Coding::Identity {
            if self.taken == self.ready.len() {
                self.ready.clear();
                self.taken = 0;
            }
            self.ready.extend_from_slice(&bytes);
        } else {
            self.held.extend_from_slice(&bytes);
        }
        Ok(())
    }

    /// The answer is whole: a coded body undone.
    fn whole(&mut self) -> Result<(), &'static [u8]> {
        let held = core::mem::take(&mut self.held);
        let undone = match self.coding {
            Coding::Identity => return Ok(()),
            Coding::Gzip => image::inflate::gzip(&held, self.limit),
            Coding::Deflate => image::inflate::http_deflate(&held, self.limit),
        };
        let undone = undone.map_err(|error| match error {
            image::Error::TooBig => &b"larger than the limit once undone\0"[..],
            _ => &b"a compressed body that does not undo\0"[..],
        })?;
        self.ready = undone;
        self.taken = 0;
        Ok(())
    }

    fn push(&mut self, bytes: &[u8]) -> c_int {
        if self.state != 0 {
            return self.state;
        }
        let pushed = self.reader.push(bytes);
        if let Err(why) = self.noted() {
            return self.refuse(why);
        }
        let done = match pushed {
            Ok(done) => done,
            Err(error) => return self.refuse(reason(error)),
        };
        let body = self.reader.take_body();
        if let Err(why) = self.arrived(body) {
            return self.refuse(why);
        }
        if done {
            if let Err(why) = self.whole() {
                return self.refuse(why);
            }
            self.state = 1;
        }
        self.state
    }

    fn end(&mut self) -> c_int {
        if self.state != 0 {
            return self.state;
        }
        let reader = core::mem::replace(&mut self.reader, Reader::new(0));
        match reader.finish() {
            Ok(response) => {
                if let Err(why) = self.arrived(response.body) {
                    return self.refuse(why);
                }
                if let Err(why) = self.whole() {
                    return self.refuse(why);
                }
                self.state = 1;
                1
            }
            Err(error) => self.refuse(reason(error)),
        }
    }
}

/// `length` bytes at `data`, or none.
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

/// taaj_http_new: the header's.
#[no_mangle]
pub extern "C" fn taaj_http_new(body_max: usize) -> *mut TaajHttp {
    let http = TaajHttp { reader: Reader::new(body_max), limit: body_max, headers: None, status: 0, coding: Coding::Identity, held: Vec::new(), ready: Vec::new(), taken: 0, state: 0, why: b"\0" };
    Box::into_raw(Box::new(http))
}

/// taaj_http_push: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer; `bytes` `length` readable bytes
/// unless `length` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_push(http: *mut TaajHttp, bytes: *const u8, length: usize) -> c_int {
    // SAFETY: NULL or a live answer.
    let Some(http) = (unsafe { http.as_mut() }) else { return -1 };
    // SAFETY: the caller's promise.
    http.push(unsafe { input(bytes, length) })
}

/// taaj_http_end: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_end(http: *mut TaajHttp) -> c_int {
    // SAFETY: NULL or a live answer.
    unsafe { http.as_mut() }.map_or(-1, TaajHttp::end)
}

/// taaj_http_status: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_status(http: *const TaajHttp) -> c_int {
    // SAFETY: NULL or a live answer.
    unsafe { http.as_ref() }.map_or(0, |http| http.status)
}

/// taaj_http_header_count: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_header_count(http: *const TaajHttp) -> usize {
    // SAFETY: NULL or a live answer.
    unsafe { http.as_ref() }.and_then(|http| http.headers.as_ref()).map_or(0, Vec::len)
}

/// taaj_http_header: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer; `name` and `value` NULL or
/// writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_header(http: *const TaajHttp, index: usize, name: *mut *const c_char, value: *mut *const c_char) -> c_int {
    // SAFETY: NULL or a live answer.
    let Some((n, v)) = unsafe { http.as_ref() }.and_then(|http| http.headers.as_ref()).and_then(|headers| headers.get(index)) else { return -1 };
    if !name.is_null() {
        // SAFETY: writable, as the caller says.
        unsafe { *name = n.as_ptr().cast() };
    }
    if !value.is_null() {
        // SAFETY: writable, as the caller says.
        unsafe { *value = v.as_ptr().cast() };
    }
    0
}

/// taaj_http_find: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer; `name` NULL or a string ending
/// in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_find(http: *const TaajHttp, name: *const c_char) -> *const c_char {
    if name.is_null() {
        return core::ptr::null();
    }
    // SAFETY: a string ending in a zero byte, as the caller says.
    let wanted = unsafe { CStr::from_ptr(name) }.to_bytes();
    // SAFETY: NULL or a live answer.
    let found = unsafe { http.as_ref() }.and_then(|http| http.headers.as_ref()).and_then(|headers| headers.iter().find(|(n, _)| n[..n.len() - 1].eq_ignore_ascii_case(wanted)));
    found.map_or(core::ptr::null(), |(_, v)| v.as_ptr().cast())
}

/// taaj_http_body: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer; `buffer` `capacity` writable
/// bytes unless `capacity` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_body(http: *mut TaajHttp, buffer: *mut u8, capacity: usize) -> usize {
    // SAFETY: NULL or a live answer.
    let Some(http) = (unsafe { http.as_mut() }) else { return 0 };
    if capacity == 0 || buffer.is_null() {
        return 0;
    }
    let there = &http.ready[http.taken..];
    let n = there.len().min(capacity);
    // SAFETY: `capacity` writable bytes, as the caller says.
    unsafe { slice::from_raw_parts_mut(buffer, n) }.copy_from_slice(&there[..n]);
    http.taken += n;
    if http.taken == http.ready.len() {
        http.ready.clear();
        http.taken = 0;
    }
    n
}

/// taaj_http_error: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_error(http: *const TaajHttp) -> *const c_char {
    // SAFETY: NULL or a live answer.
    match unsafe { http.as_ref() } {
        Some(http) if http.state == -1 => http.why.as_ptr().cast(),
        _ => core::ptr::null(),
    }
}

/// taaj_http_free: the header's.
///
/// # Safety
/// `http` must be NULL or a live answer, not used again.
#[no_mangle]
pub unsafe extern "C" fn taaj_http_free(http: *mut TaajHttp) {
    if !http.is_null() {
        // SAFETY: from Box::into_raw, given back once.
        drop(unsafe { Box::from_raw(http) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    struct Read {
        state: c_int,
        status: c_int,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        error: Option<String>,
    }

    /// `answer` pushed in pieces of `piece` bytes, the body taken as it
    /// comes; then the connection's end, if `closed`.
    fn read(answer: &[u8], piece: usize, limit: usize, closed: bool) -> Read {
        unsafe {
            let http = taaj_http_new(limit);
            let mut body = Vec::new();
            let mut state = 0;
            let mut buffer = [0u8; 13];
            for bytes in answer.chunks(piece.max(1)) {
                state = taaj_http_push(http, bytes.as_ptr(), bytes.len());
                loop {
                    let n = taaj_http_body(http, buffer.as_mut_ptr(), buffer.len());
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&buffer[..n]);
                }
                if state != 0 {
                    break;
                }
            }
            if state == 0 && closed {
                state = taaj_http_end(http);
            }
            loop {
                let n = taaj_http_body(http, buffer.as_mut_ptr(), buffer.len());
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&buffer[..n]);
            }
            let mut headers = Vec::new();
            for i in 0..taaj_http_header_count(http) {
                let (mut n, mut v) = (core::ptr::null(), core::ptr::null());
                assert_eq!(taaj_http_header(http, i, &mut n, &mut v), 0);
                headers.push((CStr::from_ptr(n).to_str().unwrap().into(), CStr::from_ptr(v).to_str().unwrap().into()));
            }
            assert_eq!(taaj_http_header(http, headers.len(), core::ptr::null_mut(), core::ptr::null_mut()), -1);
            let error = taaj_http_error(http);
            let error = (!error.is_null()).then(|| CStr::from_ptr(error).to_str().unwrap().into());
            let status = taaj_http_status(http);
            taaj_http_free(http);
            Read { state, status, headers, body, error }
        }
    }

    /// A gzip member (RFC 1952) of the image crate's DEFLATE: header,
    /// the compressed data, CRC-32 and length.
    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut out = alloc::vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
        out.extend_from_slice(&image::deflate::deflate(data));
        out.extend_from_slice(&image::inflate::crc32(data).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out
    }

    #[test]
    fn a_length_chunks_and_until_closed() {
        let page = b"<!doctype html><title>A page</title><p>Hello.";
        let mut by_length = alloc::format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n", page.len()).into_bytes();
        by_length.extend_from_slice(page);
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/html\r\n\r\n10\r\n<!doctype html><\r\n1d\r\ntitle>A page</title><p>Hello.\r\n0\r\n\r\n";
        let mut until_closed = b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n\r\n".to_vec();
        until_closed.extend_from_slice(page);
        let continued = [b"HTTP/1.1 100 Continue\r\n\r\n".as_slice(), &by_length].concat();
        for piece in [1, 2, 5, 64, 1 << 16] {
            for (name, answer, closed) in [("length", &by_length[..], false), ("chunked", &chunked[..], false), ("until closed", &until_closed[..], true), ("100 first", &continued[..], false)] {
                let got = read(answer, piece, 1 << 20, closed);
                assert_eq!((got.state, got.status), (1, 200), "{name} {piece}: {:?}", got.error);
                assert_eq!(got.body, page, "{name} {piece}");
                assert!(got.error.is_none());
                assert!(got.headers.iter().any(|(n, v)| n == "content-type" && v == "text/html"), "{name}");
            }
        }
    }

    #[test]
    fn the_head_comes_before_the_body() {
        let http = taaj_http_new(1 << 20);
        unsafe {
            assert_eq!(taaj_http_status(http), 0);
            assert_eq!(taaj_http_header_count(http), 0);
            let head = b"HTTP/1.1 302 Found\r\nLocation: /next/\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nContent-Length: 3\r\n\r\n";
            assert_eq!(taaj_http_push(http, head.as_ptr(), head.len()), 0);
            assert_eq!(taaj_http_status(http), 302);
            assert_eq!(taaj_http_header_count(http), 4);
            let location = CString::new("LOCATION").unwrap();
            assert_eq!(CStr::from_ptr(taaj_http_find(http, location.as_ptr())).to_str().unwrap(), "/next/");
            let none = CString::new("x-none").unwrap();
            assert!(taaj_http_find(http, none.as_ptr()).is_null());
            assert!(taaj_http_find(http, core::ptr::null()).is_null());
            assert_eq!(taaj_http_push(http, b"abc".as_ptr(), 3), 1);
            assert_eq!(taaj_http_push(http, b"more".as_ptr(), 4), 1, "whole stays whole");
            taaj_http_free(http);
        }
    }

    #[test]
    fn gzip_and_deflate_are_undone() {
        let page: Vec<u8> = b"<p>Squeezed for the wire. ".iter().cycle().take(100_000).copied().collect();
        let zipped = gzip(&page);
        let mut answer = alloc::format!("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nContent-Type: text/html\r\n\r\n", zipped.len()).into_bytes();
        answer.extend_from_slice(&zipped);
        for piece in [1000, 1 << 20] {
            let got = read(&answer, piece, 1 << 20, false);
            assert_eq!(got.state, 1, "{:?}", got.error);
            assert_eq!(got.body, page);
            assert!(!got.headers.iter().any(|(n, _)| n == "content-encoding" || n == "content-length"), "they no longer say what the body is");
            assert!(got.headers.iter().any(|(n, _)| n == "content-type"));
        }
        // Undone larger than the limit: refused.
        let got = read(&answer, 1 << 20, 50_000, false);
        assert_eq!((got.state, got.error.as_deref()), (-1, Some("larger than the limit once undone")));
        assert!(got.body.is_empty());
        // deflate: a zlib stream, as RFC 9110 says it is.
        let zlib = image::deflate::zlib(b"deflated");
        let mut answer = alloc::format!("HTTP/1.1 200 OK\r\nContent-Encoding: deflate\r\nContent-Length: {}\r\n\r\n", zlib.len()).into_bytes();
        answer.extend_from_slice(&zlib);
        let got = read(&answer, 3, 1 << 20, false);
        assert_eq!((got.state, &got.body[..]), (1, &b"deflated"[..]), "{:?}", got.error);
        // Broken, unknown, two in one.
        for (encoding, why) in [("gzip", "a compressed body that does not undo"), ("br", "sent in an encoding this reader cannot undo"), ("gzip, deflate", "sent in encodings one inside another")] {
            let answer = alloc::format!("HTTP/1.1 200 OK\r\nContent-Encoding: {encoding}\r\nContent-Length: 5\r\n\r\nhello");
            let got = read(answer.as_bytes(), 7, 1 << 20, false);
            assert_eq!((got.state, got.error.as_deref()), (-1, Some(why)), "{encoding}");
        }
        assert_eq!(coding(Some("identity")), Ok(Coding::Identity));
        assert_eq!(coding(Some("X-GZIP")), Ok(Coding::Gzip));
        assert_eq!(coding(None), Ok(Coding::Identity));
    }

    #[test]
    fn answers_that_are_refused() {
        // Cut short: what came was given as it came (the fetcher then
        // says the fetch failed).
        let got = read(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort", 4, 1 << 20, true);
        assert_eq!((got.state, got.error.as_deref(), &got.body[..]), (-1, Some("the connection ended before the answer did"), &b"short"[..]));
        let cases: [(&[u8], usize, bool, &str); 4] = [
            (b"SMTP ready\r\n\r\n", 1 << 20, false, "not an HTTP answer it can read"),
            (b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n", 10, false, "larger than the limit"),
            (b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n", 1 << 20, false, "not an HTTP answer it can read"),
            (b"", 1 << 20, true, "the connection ended before the answer did"),
        ];
        for (answer, limit, closed, why) in cases {
            let got = read(answer, 4, limit, closed);
            assert_eq!((got.state, got.error.as_deref()), (-1, Some(why)), "{:?}", String::from_utf8_lossy(answer));
            assert!(got.body.is_empty(), "nothing given of a refused answer");
        }
        let long = [b"HTTP/1.1 200 OK\r\nX: ".as_slice(), &[b'a'; 40_000]].concat();
        let got = read(&long, 1000, 1 << 20, false);
        assert_eq!((got.state, got.error.as_deref()), (-1, Some("an answer head too long")));
        unsafe {
            assert_eq!(taaj_http_push(core::ptr::null_mut(), b"x".as_ptr(), 1), -1);
            assert_eq!(taaj_http_end(core::ptr::null_mut()), -1);
            assert_eq!(taaj_http_status(core::ptr::null()), 0);
            assert_eq!(taaj_http_body(core::ptr::null_mut(), core::ptr::null_mut(), 0), 0);
            assert!(taaj_http_error(core::ptr::null()).is_null());
            taaj_http_free(core::ptr::null_mut());
        }
    }
}
