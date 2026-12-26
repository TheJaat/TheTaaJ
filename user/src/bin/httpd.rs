//! httpd: a web server - a program on the disk.
//!
//!   httpd [PORT [DIRECTORY [COUNT]]]
//!
//! Listens on PORT (80, the port set aside for the web, if not said)
//! and gives out the files under DIRECTORY (/www if not said): a
//! request for "/" or for a directory is answered with its
//! index.html. Each connection is served by a thread of its own, up to
//! WORKERS at once (others wait in the listener's backlog), and is kept
//! for request after request while the client wants (K38: HTTP/1.1's
//! keep-alive), until it is quiet for KEEP_WAIT or has had KEEP_MAX.
//! After COUNT connections it ends, once they are all served; without a
//! count it goes on until stopped (Ctrl+C, or `kill`).
//!
//! It is given the file service's reading channel only: whatever a
//! request says, nothing on the disk can be changed through it. And a
//! request's path is checked (net::http::path) before it is put after
//! the directory, so no request reaches a file outside it.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use net::http::{self, Method, Status};
use taaj::files::{path, FileError, Files, Kind, Status as FileStatus};
use taaj::net::{Net, TcpStream};
use taaj::{eprintln, println};

taaj::program!(main);

/// How long a client has to send its whole request: 10 seconds (of 100
/// Hz ticks). One that is slower - or that connects and says nothing -
/// would otherwise hold the server, and everyone waiting behind it,
/// for ever.
const REQUEST_WAIT: u64 = 1000;

/// After the answer, how long to go on reading what the client still
/// sends (and throwing it away) before closing: 2 seconds. Closing a
/// connection with unread bytes in it makes TCP send a reset, and a
/// reset can make the client throw away the end of the answer it has
/// not read yet.
const LINGER: u64 = 200;

/// How long a kept connection may be quiet before the next request:
/// 5 seconds.
const KEEP_WAIT: u64 = 500;
/// Requests on one connection at most: then it is closed, and the
/// client opens another.
const KEEP_MAX: u32 = 100;
/// Connections served at once.
const WORKERS: usize = 8;

/// A connection, and the bytes read on it that are not a request's yet:
/// what a client sent after one request (the next, already) is kept for
/// the next.
struct Connection {
    stream: TcpStream,
    head: Vec<u8>,
    filled: usize,
}

/// What was answered, for the log line.
struct Served {
    status: Status,
    /// Body bytes written.
    bytes: u64,
}

/// Reads the request's head: the bytes up to the empty line. An error
/// is the status to answer with - None if there is no one to answer
/// (the client went away, or never said anything).
/// `quiet` is how long the client may take to start one: REQUEST_WAIT
/// for a connection's first, KEEP_WAIT for the next on a kept one.
fn read_head(connection: &mut Connection, quiet: u64) -> Result<usize, Option<Status>> {
    let started = taaj::ticks();
    loop {
        if let Some(end) = http::head_length(&connection.head[..connection.filled]) {
            return Ok(end);
        }
        if connection.filled == connection.head.len() {
            return Err(Some(Status::HeadersTooLarge));
        }
        // Until something comes, the quiet allowed; once it has begun,
        // the whole request has REQUEST_WAIT from then.
        let deadline = started + if connection.filled == 0 { quiet } else { REQUEST_WAIT };
        let filled = connection.filled;
        match connection.stream.read_until(&mut connection.head[filled..], deadline) {
            Ok(Some(0)) | Err(_) => return Err(if filled == 0 { None } else { Some(Status::BadRequest) }),
            Ok(Some(count)) => connection.filled += count,
            Ok(None) => return Err(if filled == 0 { None } else { Some(Status::RequestTimeout) }),
        }
    }
}

/// The file a request's path names under the site's directory, and its
/// size. A directory is answered with the index.html inside it.
fn find(files: &Files, site: &str, name: &str) -> Result<(String, u64), Status> {
    // `site` starts with '/' (see main), and so does `full`: a path from
    // the root, whatever directory httpd was started in.
    let full = match (name.is_empty(), site) {
        (true, _) => String::from(site),
        (false, "/") => format!("/{name}"),
        (false, _) => format!("{site}/{name}"),
    };
    let refused = |error: FileError| match error {
        FileError::Refused(FileStatus::NotFound | FileStatus::BadName | FileStatus::NotDirectory) => Status::NotFound,
        _ => Status::InternalError,
    };
    match files.stat(&full).map_err(refused)? {
        (Kind::File, size) => Ok((full, size)),
        (Kind::Directory, _) => {
            let index = format!("{full}/index.html");
            match files.stat(&index).map_err(refused)? {
                (Kind::File, size) => Ok((index, size)),
                (Kind::Directory | Kind::Symlink | Kind::Socket, _) => Err(Status::NotFound),
            }
        }
        // stat follows links: one left is one that leads nowhere.
        (Kind::Symlink | Kind::Socket, _) => Err(Status::NotFound),
    }
}

/// Writes a small page saying what went wrong (only its head, to HEAD).
fn refuse(stream: &mut TcpStream, status: Status, body: bool, keep: bool) -> Served {
    let page = http::error_page(status);
    let head = http::response_head(status, "text/html; charset=utf-8", page.len() as u64, keep);
    let mut answer = head;
    if body {
        answer.push_str(&page);
    }
    let bytes = if stream.write(answer.as_bytes()).is_ok() && body { page.len() as u64 } else { 0 };
    Served { status, bytes }
}

/// Writes the file: the head, then its bytes a message at a time, as
/// the file service gives them.
fn give(stream: &mut TcpStream, files: &Files, file: &str, size: u64, body: bool, keep: bool) -> Served {
    let head = http::response_head(Status::Ok, http::content_type(file), size, keep);
    let mut served = Served { status: Status::Ok, bytes: 0 };
    if stream.write(head.as_bytes()).is_err() || !body {
        return served;
    }
    while served.bytes < size {
        let mut written = Ok(());
        let read = files.read_from(file, served.bytes, |piece| {
            // Never more than the head promised, even if the file grew
            // in the meantime: the client counts on Content-Length.
            let piece = &piece[..piece.len().min((size - served.bytes) as usize)];
            written = stream.write(piece);
            served.bytes += piece.len() as u64;
        });
        // The head has gone out, so an error can no longer be said in
        // the status: the connection ends short of Content-Length, and
        // that is how the client learns the answer is not whole.
        match (read, written) {
            (Ok(0), _) | (Err(_), _) | (_, Err(_)) => break,
            _ => {}
        }
    }
    served
}

/// Serves one request on a connection: what was asked, what was
/// answered, and whether the connection is kept for another. None if no
/// request came (the client went, or was quiet for `quiet`).
fn serve(connection: &mut Connection, files: &Files, site: &str, quiet: u64, last: bool) -> Option<(String, Served, bool)> {
    let length = match read_head(connection, quiet) {
        Ok(length) => length,
        Err(None) => return None,
        Err(Some(status)) => return Some((String::from("-"), refuse(&mut connection.stream, status, true, false), false)),
    };
    let head = connection.head[..length].to_vec();
    // The rest is the next request's beginning.
    connection.head.copy_within(length..connection.filled, 0);
    connection.filled -= length;
    let request = match http::parse(&head) {
        Ok(request) => request,
        Err(status) => return Some((String::from("-"), refuse(&mut connection.stream, status, true, false), false)),
    };
    let what = format!("{} {}", request.method_name, request.target);
    let body = request.method != Method::Head;
    if request.method == Method::Other {
        // Its body, if it has one, is not read: the connection is not
        // kept (where the next request would start is not known).
        return Some((what, refuse(&mut connection.stream, Status::MethodNotAllowed, true, false), false));
    }
    let keep = request.keep_alive() && !last;
    let served = match http::path(request.target).and_then(|name| find(files, site, &name)) {
        Ok((file, size)) => give(&mut connection.stream, files, &file, size, body, keep),
        Err(status) => refuse(&mut connection.stream, status, body, keep),
    };
    Some((what, served, keep))
}

/// Serves a connection, request after request while it is kept (K38);
/// then closes it quietly.
fn serve_connection(stream: TcpStream, files: &Files, site: &str) {
    let (from, _) = stream.peer();
    let mut connection = Connection { stream, head: vec![0u8; http::HEAD_MAX], filled: 0 };
    let mut served = 0u32;
    loop {
        let quiet = if served == 0 { REQUEST_WAIT } else { KEEP_WAIT };
        match serve(&mut connection, files, site, quiet, served + 1 == KEEP_MAX) {
            Some((what, answer, keep)) => {
                served += 1;
                println!("httpd: {from} \"{what}\" {} {} bytes", answer.status.code(), answer.bytes);
                if !keep {
                    break;
                }
            }
            None => {
                if served == 0 {
                    println!("httpd: {from} sent no request");
                }
                break;
            }
        }
    }
    if served > 1 {
        println!("httpd: {from}: {served} requests on one connection");
    }
    finish(&mut connection.stream);
}

/// No more to write; reads what the client still sends, for a while,
/// so that the close that follows is a quiet one.
fn finish(stream: &mut TcpStream) {
    if stream.shutdown().is_err() {
        return;
    }
    let deadline = taaj::ticks() + LINGER;
    let mut rest = [0u8; 512];
    while let Ok(Some(1..)) = stream.read_until(&mut rest, deadline) {}
}

fn main() -> i64 {
    const USAGE: &str = "usage: httpd [PORT [DIRECTORY [COUNT]]]";
    let arguments = taaj::arguments();
    let (Some(port), Some(count)) = (
        arguments.first().map_or(Some(80u16), |text| text.parse().ok()).filter(|&port| port != 0),
        arguments.get(2).map_or(Some(u64::MAX), |text| text.parse().ok()),
    ) else {
        eprintln!("{USAGE}");
        return 2;
    };
    if arguments.len() > 3 {
        eprintln!("{USAGE}");
        return 2;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("httpd: no files for this program");
        return 1;
    };
    // The site's directory as a whole path from the root, so a name from
    // a request is put after it and nothing else. With its '/' in front
    // (path::display): `resolve` gives "www" for /www, and "www" given
    // back to the file calls is a name in the directory httpd was
    // started in - after `cd bin`, /bin/www, "no such file or
    // directory" (found in VMware, 2026-12-04).
    let site = path::display(&files.resolve(arguments.get(1).map_or("/www", |text| text.as_str())));
    match files.stat(&site) {
        Ok((Kind::Directory, _)) => {}
        Ok((Kind::File | Kind::Symlink | Kind::Socket, _)) => {
            eprintln!("httpd: {site}: not a directory");
            return 1;
        }
        Err(error) => {
            eprintln!("httpd: {site}: {}", error.describe());
            return 1;
        }
    }
    let Some(net) = Net::find() else {
        eprintln!("httpd: no network for this program");
        return 1;
    };
    let mut listener = match net.tcp_listen(port) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("httpd: port {port}: {}", error.describe());
            return 1;
        }
    };
    println!("httpd: serving {site} on port {port}");
    let files = Arc::new(files);
    let site = Arc::new(site);
    // Connections being served now: at WORKERS, the next waits.
    let busy = Arc::new(AtomicUsize::new(0));
    let mut workers = Vec::new();
    for _ in 0..count {
        while busy.load(Ordering::Acquire) >= WORKERS {
            taaj::sleep(1);
        }
        let stream = match listener.accept_until(u64::MAX) {
            Ok(Some(stream)) => stream,
            Ok(None) => continue,
            Err(_) => {
                eprintln!("httpd: the network service stopped");
                return 1;
            }
        };
        busy.fetch_add(1, Ordering::AcqRel);
        let (files, site, busy_too) = (Arc::clone(&files), Arc::clone(&site), Arc::clone(&busy));
        match taaj::thread::spawn(move || {
            serve_connection(stream, &files, &site);
            busy_too.fetch_sub(1, Ordering::AcqRel);
        }) {
            Ok(worker) => workers.push(worker),
            Err(_) => {
                busy.fetch_sub(1, Ordering::AcqRel);
                eprintln!("httpd: no thread for a connection");
            }
        }
        // Those done: joined, their stacks given back.
        let (done, running): (Vec<_>, Vec<_>) = workers.into_iter().partition(taaj::thread::JoinHandle::is_finished);
        done.into_iter().for_each(taaj::thread::JoinHandle::join);
        workers = running;
    }
    for worker in workers {
        worker.join();
    }
    println!("httpd: {count} connections served");
    0
}
