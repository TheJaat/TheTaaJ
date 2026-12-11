//! jobcheck: job control's kernel half, in a running system (K45).
//!
//!   jobcheck      every check below, in order; exit code 0 if all
//!                 passed, 1 if not
//!
//! It starts `forever` (from the disk, through init, as `debug` does)
//! and sends it signals, and waits with taaj::wait_events - what the
//! shell's `fg` and `bg` will use:
//!
//! 1. held: `forever for 300` (3 s) is stopped at once by SIGSTOP and
//!    left stopped 5 s. Its wait tells Stopped(SIGSTOP), once. Then
//!    SIGKILL: it must end with SIGKILL's code - had it gone on while
//!    stopped, it would have ended by itself, with 0, long before.
//!    (A kill always ends a stopped process.)
//! 2. stop, continue, stop again: `forever spin`, SIGTSTP -> Stopped(20),
//!    SIGCONT -> Continued, SIGSTOP -> Stopped(19), SIGCONT -> Continued.
//! 3. Ctrl+C rescues a stopped job: stopped by SIGTSTP, then SIGINT -
//!    it ends at once with SIGINT's code (TheTaaJ's choice: POSIX would
//!    keep it pending until SIGCONT; see the K45 journal).
//! 4. Only a system process may start one: spawn_system from here is
//!    refused (AccessDenied) - the kernel says so before it looks at the
//!    launcher, so none is needed.
//! 5. NOHANG (POSIX's WNOHANG, taaj::wait_events_now): nothing to
//!    tell is said at once; a SIGSTOP's stop (decided as it is sent) is
//!    told once; then nothing again.
//!
//! Each check prints "jobcheck: <n> passed" or "jobcheck: <n> FAILED:
//! why"; the last line is "jobcheck: all passed" or "jobcheck: FAILED".

#![no_std]
#![no_main]

extern crate alloc;

use abi::signal::{exit_code, SIGCONT, SIGINT, SIGKILL, SIGSTOP, SIGTSTP};
use abi::wait_events::{Event, CONTINUED, OPTIONS, STOPPED};
use alloc::format;
use alloc::string::String;
use taaj::{println, Handle};

taaj::program!(main);

fn start(arguments: &[&str]) -> Result<Handle, String> {
    taaj::start::start("forever", arguments, taaj::start::Given::default())
}

fn send(process: Handle, signal: u64) -> Result<(), String> {
    taaj::signal_send(process, signal).map_err(|e| format!("sending {}: {e:?}", abi::signal::name(signal)))
}

/// The next event of `process`, which must be `expected`.
fn expect(process: Handle, options: u64, expected: Event) -> Result<(), String> {
    match taaj::wait_events(&[process], options) {
        Ok((0, event)) if event == expected => Ok(()),
        Ok((_, event)) => Err(format!("told {event:?}, not {expected:?}")),
        Err(e) => Err(format!("wait_events: {e:?}")),
    }
}

fn held_until_killed() -> Result<(), String> {
    let child = start(&["for", "300"])?;
    send(child, SIGSTOP)?;
    expect(child, STOPPED, Event::Stopped(SIGSTOP))?;
    taaj::sleep(5 * abi::TICKS_PER_SECOND);
    send(child, SIGKILL)?;
    // Not Stopped again: told once. Its end, by the kill.
    expect(child, OPTIONS, Event::Ended(exit_code(SIGKILL)))
}

fn stop_continue_stop() -> Result<(), String> {
    let child = start(&["spin"])?;
    let steps = [
        (SIGTSTP, Event::Stopped(SIGTSTP)),
        (SIGCONT, Event::Continued),
        (SIGSTOP, Event::Stopped(SIGSTOP)),
        (SIGCONT, Event::Continued),
    ];
    for (signal, event) in steps {
        send(child, signal)?;
        expect(child, STOPPED | CONTINUED, event)?;
    }
    send(child, SIGKILL)?;
    expect(child, OPTIONS, Event::Ended(exit_code(SIGKILL)))
}

fn interrupt_ends_stopped() -> Result<(), String> {
    let child = start(&["spin"])?;
    send(child, SIGTSTP)?;
    expect(child, STOPPED, Event::Stopped(SIGTSTP))?;
    send(child, SIGINT)?;
    expect(child, OPTIONS, Event::Ended(exit_code(SIGINT)))
}

fn nohang() -> Result<(), String> {
    let child = start(&["spin"])?;
    let now = |options| taaj::wait_events_now(&[child], options).map_err(|e| format!("wait_events_now: {e:?}"));
    let result = (|| {
        if let Some(told) = now(STOPPED)? {
            return Err(format!("told {told:?} before any stop"));
        }
        send(child, SIGSTOP)?;
        match now(STOPPED)? {
            Some((0, Event::Stopped(SIGSTOP))) => {}
            other => return Err(format!("after SIGSTOP: {other:?}, not Stopped(19)")),
        }
        match now(OPTIONS)? {
            None => Ok(()),
            Some(told) => Err(format!("told again: {told:?}")),
        }
    })();
    send(child, SIGKILL)?;
    expect(child, OPTIONS, Event::Ended(exit_code(SIGKILL)))?;
    result
}

fn system_refused() -> Result<(), String> {
    match taaj::spawn_system(0, "forever", &[], 0) {
        Err(taaj::Error::AccessDenied) => Ok(()),
        other => Err(format!("spawn_system gave {other:?}, not AccessDenied")),
    }
}

/// One check: its name and what it does.
type Check = (&'static str, fn() -> Result<(), String>);

fn main() -> i64 {
    let checks: [Check; 5] = [
        ("held until killed", held_until_killed),
        ("stop, continue, stop", stop_continue_stop),
        ("SIGINT ends a stopped job", interrupt_ends_stopped),
        ("SPAWN_SYSTEM refused", system_refused),
        ("NOHANG", nohang),
    ];
    let mut failed = false;
    for (n, (what, check)) in checks.iter().enumerate() {
        match check() {
            Ok(()) => println!("jobcheck: {} passed ({what})", n + 1),
            Err(why) => {
                println!("jobcheck: {} FAILED ({what}): {why}", n + 1);
                failed = true;
            }
        }
    }
    println!("jobcheck: {}", if failed { "FAILED" } else { "all passed" });
    i64::from(failed)
}
