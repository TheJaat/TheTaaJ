//! holdcheck - the file service's session holds checked from a program
//! (k184-rest-1, K184): what a log-in does with a user's files' key, for
//! a user number no one has, on a system disk with per-user keys. Run by
//! an administrator (USER_KEY wants the root channel that may change
//! files); scripts/user-keys-test.sh runs it as ann.
//!
//! Two sessions of the user are given the same key, each with its own
//! hold. Then:
//! - a REMOVE naming a session that is not there, and one naming none,
//!   are NotFound - a held session is ended only by its own number;
//! - a second key for the user while one is loaded: Exists;
//! - the first session ended by its number, and not again;
//! - the second left: holdcheck exits with its hold open, so the file
//!   service sees the hold close - as when a log-in is killed - and
//!   counts it out, letting the key go. The test reads that in fs's log.
//!
//! ```text
//! holdcheck          prints "[holdcheck] N checks, all passed; session ID left open"
//! ```
//!
//! Exit status: 0 when every check passed, 1 if one failed, 2 if they
//! could not be made.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::files::{FileError, Status};
use taaj::{eprintln, println};

taaj::program!(main);

/// No one's: above every number useradd gives.
const USER: u16 = 64_000;

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("[holdcheck] started without the file service");
        return 2;
    };
    let key = [0x4B; 32];
    let other = [0x4C; 32];
    let mut checks = 0;
    let mut failed = 0;
    let mut check = |ok: bool, what: &str| {
        checks += 1;
        if !ok {
            failed += 1;
            println!("[holdcheck] FAILED: {what}");
        }
    };
    let hold = || taaj::channel_create().ok();
    let Some((first_hold, first_held)) = hold() else {
        eprintln!("[holdcheck] no channel for a hold");
        return 2;
    };
    let first = match files.user_key_add_held("/", USER, &key, first_held) {
        Ok(session) => session,
        Err(FileError::Refused(Status::NotSupported)) => {
            eprintln!("[holdcheck] this disk has no per-user keys");
            return 2;
        }
        Err(error) => {
            eprintln!("[holdcheck] the first session's key: {}", error.describe());
            return 2;
        }
    };
    let Some((second_hold, second_held)) = hold() else {
        eprintln!("[holdcheck] no channel for a hold");
        return 2;
    };
    let second = files.user_key_add_held("/", USER, &key, second_held);
    check(matches!(second, Ok(id) if id != first), "a second session of the same user, the same key: its own number");
    let Ok(second) = second else { return 1 };

    // Another key while one is loaded, with a hold: refused, and its hold
    // closed by the file service (nothing counted in).
    if let Some((third_hold, third_held)) = hold() {
        let refused = files.user_key_add_held("/", USER, &other, third_held);
        check(matches!(refused, Err(FileError::Refused(Status::Exists))), "another key for the same user: Exists");
        let _ = taaj::close(third_hold);
    }

    let missing = first.wrapping_add(second).wrapping_add(1000);
    check(
        matches!(files.user_key_remove_session("/", USER, missing), Err(FileError::Refused(Status::NotFound))),
        "a REMOVE naming no session there: NotFound",
    );
    check(
        matches!(files.user_key_remove_session("/", USER ^ 1, first), Err(FileError::Refused(Status::NotFound))),
        "a REMOVE naming the session for another user: NotFound",
    );
    check(
        matches!(files.user_key_remove("/", USER), Err(FileError::Refused(Status::NotFound))),
        "a REMOVE naming none, with only held sessions: NotFound",
    );
    check(files.user_key_remove_session("/", USER, first).is_ok(), "the first session ended by its number");
    let _ = taaj::close(first_hold);
    check(
        matches!(files.user_key_remove_session("/", USER, first), Err(FileError::Refused(Status::NotFound))),
        "the first session ended twice: NotFound",
    );

    if failed > 0 {
        println!("[holdcheck] {failed} of {checks} checks failed");
        let _ = files.user_key_remove_session("/", USER, second);
        let _ = taaj::close(second_hold);
        return 1;
    }
    // The second session's hold left open: it closes as this program
    // exits, and the file service counts the session out (the test reads
    // "session ID ended without its log-out" and the key let go).
    println!("[holdcheck] {checks} checks, all passed; session {second} left open");
    let _ = second_hold;
    0
}
