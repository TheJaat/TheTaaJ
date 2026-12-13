//! The client's half of HTTP (browse-3) on recorded answers: Python's
//! `http.server` (python-*.http, recorded from it on the host), the
//! boot test's own server's chunked page (browse-host-chunked.http,
//! recorded from kernel64/scripts/browse-host.py), and
//! answers written by hand where it never sends them (chunks, an
//! interim 100, two lengths). Each is fed whole and a byte at a time:
//! the network gives the bytes in any pieces.

use net::http::client::{request, Error, Reader, Response, HEAD_MAX};

/// The recorded answers are taken in when the test is built, not read
/// from the disk at its run: Miri (bigendian-net) cannot open a file.
fn recorded(name: &str) -> Vec<u8> {
    let bytes: &[u8] = match name {
        "browse-host-chunked.http" => include_bytes!("responses/browse-host-chunked.http"),
        "chunked.http" => include_bytes!("responses/chunked.http"),
        "continue-302.http" => include_bytes!("responses/continue-302.http"),
        "python-200.http" => include_bytes!("responses/python-200.http"),
        "python-301.http" => include_bytes!("responses/python-301.http"),
        "python-404.http" => include_bytes!("responses/python-404.http"),
        "two-lengths.http" => include_bytes!("responses/two-lengths.http"),
        other => panic!("no recorded answer {other}"),
    };
    bytes.to_vec()
}

/// The answer read from `bytes` given in pieces of `step`, then the
/// connection closed.
fn read(bytes: &[u8], step: usize, limit: usize) -> Result<(bool, Response), Error> {
    let mut reader = Reader::new(limit);
    let mut done = false;
    for piece in bytes.chunks(step) {
        if reader.push(piece)? {
            done = true;
            break;
        }
    }
    Ok((done, reader.finish()?))
}

fn both(bytes: &[u8], limit: usize) -> Result<(bool, Response), Error> {
    let whole = read(bytes, bytes.len().max(1), limit);
    let bytewise = read(bytes, 1, limit);
    assert_eq!(whole, bytewise, "whole and a byte at a time differ");
    whole
}

#[test]
fn python_page() {
    let (done, answer) = both(&recorded("python-200.http"), 1 << 20).unwrap();
    // HTTP/1.0 with a length: whole as soon as its bytes are in.
    assert!(done);
    assert_eq!(answer.status, 200);
    assert_eq!(answer.media_type().as_deref(), Some("text/html"));
    assert_eq!(answer.body, b"<!doctype html><title>Hi</title><p>Hello.\n");
}

#[test]
fn python_redirect_and_missing() {
    let (_, moved) = both(&recorded("python-301.http"), 1 << 20).unwrap();
    assert_eq!(moved.status, 301);
    assert_eq!(moved.location(), Some("/docs/"));
    assert!(moved.body.is_empty());
    let (_, missing) = both(&recorded("python-404.http"), 1 << 20).unwrap();
    assert_eq!(missing.status, 404);
    assert_eq!(missing.location(), None);
    assert!(String::from_utf8_lossy(&missing.body).contains("File not found"));
}

#[test]
fn chunks() {
    let (done, answer) = both(&recorded("chunked.http"), 1 << 20).unwrap();
    assert!(done);
    assert_eq!(answer.body, b"<!doctype html><p>chunks in three pieces.</p>\n");
    // Cut inside the pieces: not whole.
    let bytes = recorded("chunked.http");
    let mut reader = Reader::new(1 << 20);
    assert!(!reader.push(&bytes[..bytes.len() - 10]).unwrap());
    assert_eq!(reader.finish(), Err(Error::Cut));
}

#[test]
fn recorded_chunks() {
    let (done, answer) = both(&recorded("browse-host-chunked.http"), 1 << 20).unwrap();
    assert!(done);
    assert_eq!(answer.status, 200);
    assert_eq!(answer.header("transfer-encoding"), Some("chunked"));
    assert_eq!(answer.body, b"<!doctype html><title>Next - TheTaaJ</title><p>Sent in pieces. <a href=\"../\">Back to the front</a>.");
}

#[test]
fn interim_then_redirect() {
    let (_, answer) = both(&recorded("continue-302.http"), 1 << 20).unwrap();
    assert_eq!(answer.status, 302);
    assert_eq!(answer.location(), Some("https://taaj.test/next?x=1"));
    assert_eq!(answer.body, b"moved");
}

#[test]
fn limits() {
    // A body over the limit is refused, framed by length or by chunks.
    assert_eq!(both(&recorded("python-200.http"), 10), Err(Error::TooBig));
    assert_eq!(both(&recorded("chunked.http"), 30), Err(Error::TooBig));
    // Until the connection closes: refused as it passes the limit.
    let mut open_ended = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
    open_ended.extend(std::iter::repeat(b'x').take(5000));
    assert_eq!(both(&open_ended, 4096), Err(Error::TooBig));
    assert_eq!(both(&open_ended, 5000).unwrap().1.body.len(), 5000);
    // A head that never ends.
    let mut long = b"HTTP/1.1 200 OK\r\nX-Cookie: ".to_vec();
    long.extend(std::iter::repeat(b'a').take(HEAD_MAX + 1));
    assert_eq!(both(&long, 1 << 20), Err(Error::HeadTooBig));
}

#[test]
fn refused_framing() {
    // Two lengths that differ: one way to smuggle a second answer.
    assert_eq!(both(&recorded("two-lengths.http"), 1 << 20), Err(Error::Malformed));
    assert_eq!(both(b"SSH-2.0-OpenSSH_9.6\r\n\r\n", 1 << 20), Err(Error::Malformed));
    assert_eq!(both(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n", 1 << 20), Err(Error::Malformed));
    // Nothing at all, or half a head.
    assert_eq!(Reader::new(10).finish(), Err(Error::Cut));
    let mut half = Reader::new(10);
    half.push(b"HTTP/1.1 200").unwrap();
    assert_eq!(half.finish(), Err(Error::Malformed));
    // A length promised and not given.
    assert_eq!(both(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort", 1 << 20), Err(Error::Cut));
}

#[test]
fn the_request() {
    let text = request("taaj.test:8080", "/a/b?q=1");
    assert!(text.starts_with("GET /a/b?q=1 HTTP/1.1\r\nHost: taaj.test:8080\r\n"));
    assert!(text.contains("Connection: close\r\n"));
    assert!(text.ends_with("\r\n\r\n"));
}

#[test]
fn the_status_is_known_once_the_head_has_come() {
    let mut reader = Reader::new(100);
    assert!(!reader.push(b"HTTP/1.1 404 Not Found\r\nContent-").unwrap());
    assert_eq!(reader.status(), None, "half a head");
    assert!(!reader.push(b"Length: 2\r\n\r\n").unwrap());
    assert_eq!(reader.status(), Some(404));
    assert!(reader.push(b"no").unwrap());
}

#[test]
fn heads_and_chunks_that_cannot_be_read_are_refused() {
    // A head that never ends, and one that ends past the limit.
    let long = [b"HTTP/1.1 200 OK\r\nX: ".to_vec(), vec![b'a'; HEAD_MAX]].concat();
    assert_eq!(Reader::new(100).push(&long), Err(Error::HeadTooBig));
    assert_eq!(Reader::new(100).push(&[long, b"\r\n\r\n".to_vec()].concat()), Err(Error::HeadTooBig));
    // A header's name with a space in it.
    assert_eq!(Reader::new(100).push(b"HTTP/1.1 200 OK\r\nBad name: 1\r\n\r\n"), Err(Error::Malformed));
    // A piece's size line with no size, and a piece longer than it said.
    let chunked = |body: &[u8]| Reader::new(100).push(&[b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n", body].concat());
    assert_eq!(chunked(b";name=value\r\n"), Err(Error::Malformed));
    assert_eq!(chunked(b"2\r\nabc\r\n"), Err(Error::Malformed));
}

#[test]
fn every_error_says_what_it_is() {
    let said = [Error::TooBig, Error::HeadTooBig, Error::Malformed, Error::Cut].map(Error::describe);
    for (n, one) in said.iter().enumerate() {
        assert!(!one.is_empty() && !said[..n].contains(one), "{one}");
    }
}

/// The answer from `bytes` given in two pushes, cut after `at` bytes.
fn split(bytes: &[u8], at: usize, limit: usize) -> Result<(bool, Response), Error> {
    let mut reader = Reader::new(limit);
    let mut done = reader.push(&bytes[..at])?;
    if !done {
        done = reader.push(&bytes[at..])?;
    }
    Ok((done, reader.finish()?))
}

#[test]
fn a_head_end_cut_between_two_pushes_anywhere_is_found() {
    // The search for the head's end starts where the last one left off,
    // less 3 bytes (night-b19-fix-17): an end - CRLF CRLF, a bare LF LF,
    // CRLF LF - cut between two pushes at every place is still found,
    // and after an interim answer the real one's too.
    let answers: [&[u8]; 4] = [
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc",
        b"HTTP/1.1 200 OK\nContent-Length: 3\n\nabc",
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\nabc",
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc",
    ];
    for answer in answers {
        let (done, whole) = read(answer, answer.len(), 1 << 20).unwrap();
        assert!(done);
        assert_eq!((whole.status, whole.body.as_slice()), (200, &b"abc"[..]));
        for at in 0..=answer.len() {
            assert_eq!(split(answer, at, 1 << 20), read(answer, answer.len(), 1 << 20), "cut after {at} bytes");
        }
        assert_eq!(read(answer, 1, 1 << 20), read(answer, answer.len(), 1 << 20), "a byte at a time");
    }
}

#[test]
fn a_head_given_a_byte_at_a_time_is_refused_once_it_is_too_long() {
    // HEAD_MAX bytes with no end are still a head that may end; the next
    // byte is refused - each push searched only what is new, so this is
    // as quick a byte at a time as whole.
    let mut head = b"HTTP/1.1 200 OK\r\nX-Cookie: ".to_vec();
    head.resize(HEAD_MAX + 1, b'a');
    let mut reader = Reader::new(1 << 20);
    for (n, byte) in head.iter().enumerate() {
        let got = reader.push(core::slice::from_ref(byte));
        if n < HEAD_MAX {
            assert_eq!(got, Ok(false), "refused after {} bytes", n + 1);
        } else {
            assert_eq!(got, Err(Error::HeadTooBig));
        }
    }
}
