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
//! "partial" into it, checks that its channel refuses a READ and a MAP
//! (a save's file is written only, k275-chooser-1), and ends without
//! saying it is done - as a program that crashed. The chooser must leave
//! NAME as it was and remove NAME.saving.
//!
//! `session` (chooser-session-2): plays the log-in, to test the display's
//! routing by door (`gui::choosers`) - it registers a session of its own
//! on the display's session door, `windows.sessions` (SESSION: a door, a
//! chooser channel it reads itself, a hold), and checks: SESSION sent on
//! the machine's `windows` is refused (k279-door-1), and on a session's
//! door too; a window opened through the session's door has its choice
//! passed to the session's chooser, never the machine's; the hold closed
//! (the session ended), the open choice is answered Cancelled, the
//! chooser told ABANDONED, and a new choice refused. Then a second
//! session whose chooser ends while it lives (TheJat-WSL's review point
//! 3): its open choice Cancelled, the next refused - never the
//! machine's chooser; then started again as its log-in does after a
//! crash (k279-restart-1: SESSION_CHOOSER on the hold, with the new
//! chooser's requests) - taken, and the window's next choice reaches
//! the new chooser.

#![no_std]
#![no_main]

extern crate alloc;

use core::fmt::Write;

use gui::chooser::{Forward, Status, ABANDONED};
use gui::protocol::{SessionAnswer, SESSION, SESSION_CHOOSER};
use taaj::Handle;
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

/// A session made and sent on `on`: its door's sending end, its
/// chooser's receiving end, its hold (this end) - and the display's
/// answer, if one came in 5 s.
fn session(on: Handle) -> Option<(Handle, Handle, Handle, Option<SessionAnswer>)> {
    let (door_rx, door) = taaj::channel_create().ok()?;
    let (chooser_tx, chooser) = taaj::channel_create().ok()?;
    let (hold, hold_theirs) = taaj::channel_create().ok()?;
    taaj::send(on, &[SESSION], &[door_rx, chooser_tx, hold_theirs]).ok()?;
    let mut bytes = [0u8; 8];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let answer = match taaj::object_wait_until(&[hold], taaj::ticks() + 5 * abi::TICKS_PER_SECOND) {
        Ok(Some(_)) => taaj::receive(hold, &mut bytes, &mut handles).ok().and_then(|(n, _)| SessionAnswer::decode(&bytes[..n])),
        _ => None,
    };
    Some((door, chooser, hold, answer))
}

/// The choice the display passed to a session's chooser (`chooser`, read
/// here): the window it names and its channel - waited for 5 s.
fn forwarded(chooser: Handle) -> Option<(u32, Handle)> {
    let Ok(Some(_)) = taaj::object_wait_until(&[chooser], taaj::ticks() + 5 * abi::TICKS_PER_SECOND) else { return None };
    let mut bytes = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, given) = taaj::receive(chooser, &mut bytes, &mut handles).ok()?;
    match (Forward::decode(&bytes[..n]), &handles[..given]) {
        (Some(forward), &[channel]) => Some((forward.window, channel)),
        _ => None,
    }
}

fn sessions() -> i64 {
    let names = taaj::services();
    let (Some(machine), Some(windows)) = (names.as_ref().and_then(|names| names.lookup("windows").ok()), names.as_ref().and_then(|names| names.lookup("windows.sessions").ok())) else {
        log!("session: no windows, or no session door");
        return 1;
    };
    // Not on the machine's door (k279-door-1): only the log-in, which
    // alone has the session door, registers sessions.
    match session(machine).map(|(_, _, _, answer)| answer) {
        Some(Some(SessionAnswer::Refused(why))) => log!("a session through the machine's windows: refused ({why})"),
        other => {
            log!("a session through the machine's windows: not refused ({other:?})");
            return 1;
        }
    }
    let Some((door, chooser, hold, registered)) = session(windows) else {
        log!("session: could not send");
        return 1;
    };
    let Some(SessionAnswer::Registered(id)) = registered else {
        log!("session: not registered ({registered:?})");
        return 1;
    };
    log!("session {id} registered");
    // Not on a session's door: a session cannot register another.
    match session(door).map(|(_, _, _, answer)| answer) {
        Some(Some(SessionAnswer::Refused(why))) => log!("a session through a session's door: refused ({why})"),
        other => {
            log!("a session through a session's door: not refused ({other:?})");
            return 1;
        }
    }
    let mut app = match App::open_on(door, b"in a session", 200, 80) {
        Ok(app) => app,
        Err(error) => {
            log!("session: no window through its door: {}", error.describe());
            return 1;
        }
    };
    if !app.choose_open("through the session") {
        log!("session: could not ask");
        return 1;
    }
    let Some((window, channel)) = forwarded(chooser) else {
        log!("session: its chooser was not given the choice");
        return 1;
    };
    log!("the session's chooser was given window {window}'s choice");
    // The session ends while its choice is open.
    let _ = taaj::close(hold);
    match answer(&mut app) {
        Some((Status::Cancelled, None)) => log!("its session ended: the open choice cancelled"),
        other => {
            log!("its session ended: the open choice {:?}", other.map(|(s, _)| s));
            return 1;
        }
    }
    let mut told = [0u8; 8];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    match taaj::receive(channel, &mut told, &mut handles) {
        Ok((1, 0)) if told[0] == ABANDONED => log!("the session's chooser was told: abandoned"),
        other => log!("the session's chooser was told: {other:?}"),
    }
    // The session's windows end with it (login-screen-1): this one is
    // closed by the display, so nothing more is chosen through it.
    let _ = app.choose_open("after the end");
    match answer(&mut app) {
        None => log!("after its session ended: its window closed with it"),
        other => {
            log!("after its session ended: {:?}", other.map(|(s, _)| s));
            return 1;
        }
    }
    drop(app);
    // A second session, whose chooser ends while it lives (point 3).
    let Some((door, chooser, hold, Some(SessionAnswer::Registered(id)))) = session(windows) else {
        log!("second session: not registered");
        return 1;
    };
    log!("session {id} registered");
    let mut app = match App::open_on(door, b"second session", 200, 80) {
        Ok(app) => app,
        Err(error) => {
            log!("second session: no window: {}", error.describe());
            return 1;
        }
    };
    let _ = app.choose_open("its chooser ends");
    if forwarded(chooser).is_none() {
        log!("second session: its chooser was not given the choice");
        return 1;
    }
    // Its chooser "crashes": its requests' end, and the choice's, closed.
    let _ = taaj::close(chooser);
    match answer(&mut app) {
        Some((Status::Cancelled, None)) => log!("its chooser ended: the open choice cancelled"),
        other => {
            log!("its chooser ended: the open choice {:?}", other.map(|(s, _)| s));
            return 1;
        }
    }
    let _ = app.choose_open("no chooser");
    match answer(&mut app) {
        Some((Status::Refused, None)) => log!("its chooser ended: the next refused"),
        other => {
            log!("its chooser ended: the next {:?}", other.map(|(s, _)| s));
            return 1;
        }
    }
    // Its log-in starts the chooser again (k279-restart-1): the new
    // one's requests sent on the hold (SESSION_CHOOSER), the display's
    // answer the session's own number - and the window chooses again,
    // through the new chooser.
    let Ok((again_tx, again)) = taaj::channel_create() else {
        log!("session: no channel for a new chooser");
        return 1;
    };
    if taaj::send(hold, &[SESSION_CHOOSER], &[again_tx]).is_err() {
        log!("its chooser started again: the hold did not take it");
        return 1;
    }
    let mut bytes = [0u8; 8];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let answered = match taaj::object_wait_until(&[hold], taaj::ticks() + 5 * abi::TICKS_PER_SECOND) {
        Ok(Some(_)) => taaj::receive(hold, &mut bytes, &mut handles).ok().and_then(|(n, _)| SessionAnswer::decode(&bytes[..n])),
        _ => None,
    };
    match answered {
        Some(SessionAnswer::Registered(again_id)) if again_id == id => log!("its chooser started again: taken for session {id}"),
        other => {
            log!("its chooser started again: not taken ({other:?})");
            return 1;
        }
    }
    let _ = app.choose_open("its chooser again");
    match forwarded(again) {
        Some((window, _)) => log!("the new chooser was given window {window}'s choice"),
        None => {
            log!("its chooser started again: the new one was not given the choice");
            return 1;
        }
    }
    log!("session: done");
    0
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    if arguments.iter().map(|a| a.as_str()).eq(["session"]) {
        return sessions();
    }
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
                    // A save's file is written only (k275-chooser-1): asked
                    // straight on its channel, as no library would let a
                    // program, it gives nothing of what it holds.
                    let refused = |result: Result<(), taaj::files::FileError>| matches!(result, Err(taaj::files::FileError::Refused(taaj::files::Status::NotPermitted)));
                    let read = refused(file.read_at(0, &mut [0u8; 16]).map(|_| ()));
                    let mapped = refused(file.map(0, 4096).map(|(object, _)| {
                        let _ = taaj::close(object);
                    }));
                    log!("the save's file read through its channel: refused ({read}), mapped: refused ({mapped})");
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
            eprintln!("usage: choosecheck twice | abandon NAME | session");
            1
        }
    }
}
