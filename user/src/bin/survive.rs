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
//!
//! Before the crash, two open files are moved (hold-rekeep-1: only the
//! nodes a request moves are kept again): one inside a directory then
//! renamed - read through its same handle after the restart, the new
//! service having taken back where it went; and one removed while open,
//! a new file then written at its name - its handle must never read the
//! new file (a removed file waiting in REMOVED is let go at a restart,
//! as an orphan at a mount, so its client is told it is gone).
//!
//! And a burst: MANY files open in one directory, renamed at once - each
//! kept again, more than init's queue holds (CHANNEL_QUEUE_MAX), so some
//! wait in the file service and are sent again (`fileserver::held`); a
//! moment later, after the restart, every one is read through its handle.

#![no_std]
#![no_main]

use fileserver::protocol::{self, open, Request, Status, MESSAGE_MAX};
use taaj::files::{Event, FileError};
use taaj::{eprintln, println};

taaj::program!(main);

/// Open files renamed at once: more than init's queue holds.
const MANY: usize = 100;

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
    // Moved while open: under a directory renamed, and removed.
    let _ = files.make_directory("survive/dir");
    if files.write("survive/dir/inner", b"moved with its directory").is_err() || files.write("survive/gone", b"removed while open").is_err() {
        return fail("writing survive/dir/inner and survive/gone");
    }
    let Ok(inner) = files.open("survive/dir/inner", open::READ) else { return fail("opening survive/dir/inner") };
    let Ok(gone) = files.open("survive/gone", open::READ) else { return fail("opening survive/gone") };
    if files.rename("survive/dir", "survive/moved").is_err() {
        return fail("renaming survive/dir");
    }
    if files.remove("survive/gone").is_err() {
        return fail("removing survive/gone");
    }
    if files.write("survive/gone", b"another file").is_err() {
        return fail("writing survive/gone again");
    }
    let _ = files.make_directory("survive/many");
    let mut many = alloc::vec::Vec::new();
    for n in 0..MANY {
        let name = alloc::format!("survive/many/{n}");
        if files.write(&name, name.as_bytes()).is_err() {
            return fail(&alloc::format!("writing {name}"));
        }
        match files.open(&name, open::READ) {
            Ok(file) => many.push(file),
            Err(_) => return fail(&alloc::format!("opening {name}")),
        }
    }
    if files.rename("survive/many", "survive/burst").is_err() {
        return fail("renaming survive/many");
    }
    // On the disk before the crash (the sleep below is past any hold):
    // removed just before it.
    if files.write("survive/early", b"removed just before").is_err() {
        return fail("writing survive/early");
    }
    // The keeps that waited for room in init's queue go within a few
    // tries (at most 32 ticks apart): given time, before the crash.
    taaj::sleep(abi::TICKS_PER_SECOND / 2);
    // Answered and held, not on the disk yet when the service dies: made
    // again by the next one from the intent log (fs-meta-1). The removal
    // is unlink's, held where it may be: on a test disk only with
    // etc/fs-hold-removes there (boot64-test's), which says so - its
    // removal is then one of the changes made again; elsewhere it is
    // committed at once, with what was held before it.
    if files.remove_held("survive/early").is_err() {
        return fail("removing survive/early");
    }
    if files.write("survive/held", b"written just before").is_err() {
        return fail("writing survive/held");
    }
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
    let mut held = alloc::vec::Vec::new();
    let read = files.read("survive/held", |bytes| held.extend_from_slice(bytes));
    if read.is_err() || held != b"written just before" {
        return fail("the file written just before the crash was not as answered");
    }
    match files.stat("survive/early") {
        Err(FileError::Refused(Status::NotFound)) => {}
        Ok(_) => return fail("the file removed just before the crash came back"),
        Err(error) => return fail(&alloc::format!("survive/early after the crash: {}", error.describe())),
    }
    let _ = files.remove("survive/held");
    println!("survive: a file written just before it was as answered, and one removed was gone: kept");
    // The same open file, read through the same handle.
    let mut got = [0u8; 64];
    match file.read_at(0, &mut got) {
        Ok(n) if &got[..n] == b"kept across a restart" => println!("survive: the open file was read through the same handle: kept"),
        Ok(n) => return fail(&alloc::format!("the open file read {n} other bytes")),
        Err(error) => return fail(&alloc::format!("the open file: {}", error.describe())),
    }
    // The moved ones, through their same handles: kept as they became.
    match inner.read_at(0, &mut got) {
        Ok(n) if &got[..n] == b"moved with its directory" => {}
        Ok(n) => return fail(&alloc::format!("the file in the renamed directory read {n} other bytes")),
        Err(error) => return fail(&alloc::format!("the file in the renamed directory: {}", error.describe())),
    }
    if gone.read_at(0, &mut got).is_ok_and(|n| &got[..n] == b"another file") {
        return fail("the file removed while open came back as the new file at its name");
    }
    for (n, file) in many.iter().enumerate() {
        let want = alloc::format!("survive/many/{n}");
        match file.read_at(0, &mut got) {
            Ok(length) if &got[..length] == want.as_bytes() => {}
            Ok(_) => return fail(&alloc::format!("open file {n} of the renamed burst read other bytes")),
            Err(error) => return fail(&alloc::format!("open file {n} of the renamed burst: {}", error.describe())),
        }
    }
    drop(many);
    for n in 0..MANY {
        let _ = files.remove(&alloc::format!("survive/burst/{n}"));
    }
    let _ = files.remove("survive/burst");
    println!("survive: {MANY} open files renamed at once were kept as they became: kept");
    drop((inner, gone));
    let _ = (files.remove("survive/moved/inner"), files.remove("survive/moved"), files.remove("survive/gone"));
    println!("survive: the open files moved before it were kept as they became: kept");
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
