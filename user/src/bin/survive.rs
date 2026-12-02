//! survive: a test of K146 - an open file and a watch outlive the file
//! service.
//!
//!   with files survive
//!
//! Writes a file, opens it and watches its directory; then has the file
//! service die (fileserver::protocol::CRASH, K148's test - under a name
//! of its own, so that K148's record does not count it with poisoned's)
//! and started again by init. The new service takes back the open file
//! and the watch it left in its hold: the file is read through the same
//! handle, and a file made afterwards is heard of on the same watch.

#![no_std]
#![no_main]

use fileserver::protocol::{self, open, Request, MESSAGE_MAX};
use taaj::files::Event;
use taaj::{eprintln, println};

taaj::program!(main);

fn fail(why: &str) -> i64 {
    eprintln!("survive: FAILED - {why}");
    1
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else { return fail("no file service (with files survive)") };
    let _ = files.make_directory("survive");
    if files.write("survive/kept", b"kept across a restart").is_err() {
        return fail("writing survive/kept");
    }
    let Ok(file) = files.open("survive/kept", open::READ) else { return fail("opening survive/kept") };
    let Ok(watch) = files.watch("survive") else { return fail("watching survive") };
    // The file service dies serving this: init starts it again.
    let mut message = [0u8; MESSAGE_MAX];
    let Some(length) = Request::new(protocol::CRASH, "survive", 0).encode(&mut message) else { return fail("CRASH") };
    let Ok((answer, theirs)) = taaj::channel_create() else { return fail("a channel") };
    if taaj::send(files.channel(), &message[..length], &[theirs]).is_err() {
        return fail("sending CRASH");
    }
    let mut reply = [0u8; MESSAGE_MAX];
    if taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 1000).is_ok_and(|(n, _)| n > 0) {
        return fail("the file service answered CRASH instead of dying");
    }
    println!("survive: the file service died, and was started again");
    // The same open file, read through the same handle.
    let mut got = [0u8; 64];
    match file.read_at(0, &mut got) {
        Ok(n) if &got[..n] == b"kept across a restart" => println!("survive: the open file was read through the same handle: kept"),
        Ok(n) => return fail(&alloc::format!("the open file read {n} other bytes")),
        Err(error) => return fail(&alloc::format!("the open file: {}", error.describe())),
    }
    // The same watch, hearing of a file made now.
    if files.write("survive/new", b"x").is_err() {
        return fail("writing survive/new");
    }
    let mut heard = false;
    while let Some(event) = watch.next(500) {
        if matches!(&event, Event::Made(name) if name.ends_with("new")) {
            heard = true;
            break;
        }
    }
    // The watch and the file let go first: the removals' events then find
    // the watch's channel closed, and the service lets go of it too (and
    // of what it kept of it) - no channel left behind.
    drop(watch);
    drop(file);
    let _ = (files.remove("survive/new"), files.remove("survive/kept"), files.remove("survive"));
    if !heard {
        return fail("the watch did not hear of survive/new");
    }
    println!("survive: the watch heard of survive/new");
    0
}

extern crate alloc;
