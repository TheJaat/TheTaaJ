//! choosecheck twice | abandon NAME - the file chooser's boot test's
//! program (K279, chooser-1; kernel/kernel64/scripts/chooser-test.sh).
//! It has no files (its manifest: windows only).
//!
//! `twice`: asks for a file to open, and at once again - the display
//! must refuse the second (`second: refused`) - and for a save named with
//! a path, which is never sent (`a path is not sent`); then waits for the
//! first's answer (`first: cancelled`, the user's Escape).
//!
//! `abandon NAME`: asks where to save NAME; given the file, writes
//! "partial" into it and ends without saying it is done - as a program
//! that crashed. The chooser must leave NAME as it was and remove
//! NAME.saving.

#![no_std]
#![no_main]

extern crate alloc;

use core::fmt::Write;

use gui::chooser::Status;
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<160>::new();
        let _ = write!(line, "[choosecheck] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// The next answer from the chooser.
fn answer(app: &mut App) -> Option<(Status, Option<taaj::files::File>)> {
    loop {
        match app.next() {
            AppEvent::Chosen { status, file, .. } => return Some((status, file)),
            AppEvent::Gone => return None,
            _ => {}
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let mut app = match App::open(b"choosecheck", 200, 80) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("choosecheck: no window: {}", error.describe());
            return 1;
        }
    };
    match arguments.iter().map(|a| a.as_str()).collect::<alloc::vec::Vec<_>>().as_slice() {
        ["twice"] => {
            let first = app.choose_open("first");
            let second = app.choose_open("second");
            log!("asked twice: {first} {second}");
            if app.choose_save("a path", "docs/x.png") {
                log!("a path was sent");
                return 1;
            }
            log!("a path is not sent");
            // The second's answer comes first: the display's, at once.
            match answer(&mut app) {
                Some((Status::Refused, None)) => log!("second: refused"),
                other => {
                    log!("second: not refused ({:?})", other.map(|(s, _)| s));
                    return 1;
                }
            }
            match answer(&mut app) {
                Some((Status::Cancelled, None)) => log!("first: cancelled"),
                other => {
                    log!("first: {:?}", other.map(|(s, _)| s));
                    return 1;
                }
            }
            0
        }
        ["abandon", name] => {
            if !app.choose_save("abandon", name) {
                log!("could not ask");
                return 1;
            }
            match answer(&mut app) {
                Some((Status::Picked, Some(file))) => {
                    let written = file.write_at(0, b"partial").is_ok();
                    log!("given a file, wrote to it ({written}); ending without done");
                    // Ends: the window closes, and the display tells the
                    // chooser the save was given up.
                    3
                }
                other => {
                    log!("not given a file ({:?})", other.map(|(s, _)| s));
                    1
                }
            }
        }
        _ => {
            eprintln!("usage: choosecheck twice | abandon NAME");
            1
        }
    }
}
