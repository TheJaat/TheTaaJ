//! poisoned: a test of K148 - a request that crashes the file service is
//! refused after the second time, and the service stays up.
//!
//!   with files poisoned
//!
//! (`with files`: the shell gives an ordinary program no names.)
//!
//! Sends fileserver::protocol::CRASH three times on "files": the file
//! service dies serving it twice (init restarts it each time), and the
//! third is refused unserved (Status::Poisoned). Then an ordinary
//! request, to see the service is there.

#![no_std]
#![no_main]

use fileserver::protocol::{self, Request, Status, MESSAGE_MAX};
use taaj::{eprintln, println};

taaj::program!(main);

/// One request on `files`, and what came of it: the status, or None if
/// the service died without answering.
fn ask(files: taaj::Handle, op: u8) -> Option<Status> {
    let mut message = [0u8; MESSAGE_MAX];
    let length = Request::new(op, "", 0).encode(&mut message)?;
    let (answer, theirs) = taaj::channel_create().ok()?;
    if taaj::send(files, &message[..length], &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        return None;
    }
    // A file service started again mounts the disk first: time for that.
    let mut reply = [0u8; MESSAGE_MAX];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 1000);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 => Some(Status::from_u8(reply[0])),
        _ => None,
    }
}

fn main() -> i64 {
    let Some(files) = taaj::services().and_then(|services| services.lookup("files").ok()) else {
        eprintln!("poisoned: no file service for this program");
        return 1;
    };
    let mut refused = false;
    for time in 1..=3 {
        match ask(files, protocol::CRASH) {
            None => println!("poisoned: {time}: the file service died serving it"),
            Some(Status::Poisoned) => {
                println!("poisoned: {time}: refused - {}", Status::Poisoned.describe());
                refused = true;
            }
            Some(status) => println!("poisoned: {time}: answered {}", status.describe()),
        }
    }
    // Still there for everyone else.
    let there = ask(files, protocol::ACCESS) == Some(Status::Ok);
    println!("poisoned: the file service {}", if there { "is there" } else { "is not there" });
    if refused && there {
        0
    } else {
        1
    }
}
