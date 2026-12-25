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
//! 6. SIGTTOU under `stty tostop` (k45-k253-1): `jobcheck output`, started
//!    behind with TOSTOP (abi::startup's bits: its word from its first
//!    instruction), asks before a write to its terminal (JOB_TERMINAL's
//!    CHECK, taaj::terminal_wait) - Stopped(SIGTTOU). Brought in front
//!    (its word set, as the shell's `fg` does) and continued, its write
//!    goes on and it ends with 0.
//! 7. POSIX's two other cases: behind without TOSTOP a write goes on
//!    (it ends with 0, never stopped); a change of the terminal's
//!    settings stops it, tostop or not - continued while still behind
//!    (`bg`), it is stopped again, as POSIX's retried call is.
//! 8. JOB_TERMINAL's rules: SET on itself and unknown bits refused, GET
//!    reads what was set, CHECK only on itself.
//! 9. SCHED_FIFO (K253, k45-k253-1): the kernel's FIFO flag, set on a
//!    thread, read back as set; set on the process, a thread made after
//!    starts with it; on a child, by its handle; 2 refused.
//!
//! Each check prints "jobcheck: <n> passed" or "jobcheck: <n> FAILED:
//! why"; the last line is "jobcheck: all passed" or "jobcheck: FAILED".

#![no_std]
#![no_main]

extern crate alloc;

use abi::signal::{exit_code, SIGCONT, SIGINT, SIGKILL, SIGSTOP, SIGTSTP, SIGTTOU};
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

/// This program started again, as a job's program that asks before it
/// writes (`output`) or changes the terminal's settings (`settings`),
/// with `terminal` (abi::startup's BACKGROUND and TOSTOP) its place.
fn start_asking(what: &str, terminal: u64) -> Result<Handle, String> {
    let given = taaj::start::Given { terminal, ..taaj::start::Given::default() };
    taaj::start::start("jobcheck", &[what], given)
}

fn word(process: Handle) -> Result<u64, String> {
    taaj::job_terminal_get(process).map_err(|e| format!("job_terminal GET: {e:?}"))
}

fn set_word(process: Handle, word: u64) -> Result<(), String> {
    taaj::job_terminal_set(process, word).map_err(|e| format!("job_terminal SET {word}: {e:?}"))
}

fn tostop_write_stops() -> Result<(), String> {
    use abi::job_terminal::{BACKGROUND, TOSTOP};
    let child = start_asking("output", abi::startup::BACKGROUND | abi::startup::TOSTOP)?;
    let result = (|| {
        expect(child, STOPPED, Event::Stopped(SIGTTOU))?;
        match word(child)? {
            w if w == BACKGROUND | TOSTOP => {}
            w => return Err(format!("its word is {w}, not BACKGROUND | TOSTOP from its start")),
        }
        // `fg`: in front first, then continued. Not `Continued` looked
        // for: a wait tells the latest state, as POSIX's waitpid does,
        // and this child writes and ends at once - on AArch64 it had
        // ended before the wait looked (`told Ended(0), not Continued`,
        // journal NNN-k45-k253-1, Bug 2). Its end with 0 is the proof
        // that it went on, in front, and wrote.
        set_word(child, TOSTOP)?;
        // Asked for its end alone (no options), so that a quick wait's
        // `Continued` is not told either.
        send(child, SIGCONT)?;
        expect(child, 0, Event::Ended(0))
    })();
    if result.is_err() {
        let _ = taaj::signal_send(child, SIGKILL);
    }
    result
}

fn posix_other_cases() -> Result<(), String> {
    // Behind, tostop off: the write goes on.
    let child = start_asking("output", abi::startup::BACKGROUND)?;
    expect(child, OPTIONS, Event::Ended(0)).map_err(|why| format!("a background write without tostop: {why}"))?;
    // A change of settings behind: stopped, tostop or not; continued
    // still behind (`bg`), stopped again.
    let child = start_asking("settings", abi::startup::BACKGROUND)?;
    let result = (|| {
        expect(child, STOPPED, Event::Stopped(SIGTTOU))?;
        // Its continue is not looked for (Bug 2: the latest state is
        // told, and it is stopped again at once); a second stop by
        // SIGTTOU proves it was continued and asked again.
        send(child, SIGCONT)?;
        expect(child, STOPPED, Event::Stopped(SIGTTOU)).map_err(|why| format!("continued behind: {why}"))
    })();
    send(child, SIGKILL)?;
    expect(child, OPTIONS, Event::Ended(exit_code(SIGKILL)))?;
    result
}

fn job_terminal_rules() -> Result<(), String> {
    use abi::job_terminal::{BACKGROUND, CHECK, OUTPUT, TOSTOP};
    use abi::signal::SELF;
    if taaj::job_terminal_set(SELF, 0) != Err(taaj::Error::InvalidArgument) {
        return Err(String::from("SET on itself was not refused"));
    }
    if word(SELF)? != 0 {
        return Err(String::from("its own word is not 0: nobody set it"));
    }
    let child = start(&["spin"])?;
    let result = (|| {
        if taaj::job_terminal_set(child, 4) != Err(taaj::Error::InvalidArgument) {
            return Err(String::from("SET of an unknown bit was not refused"));
        }
        set_word(child, BACKGROUND | TOSTOP)?;
        if word(child)? != BACKGROUND | TOSTOP {
            return Err(String::from("GET did not read what SET wrote"));
        }
        let check = abi::decode(taaj::syscall(abi::call::JOB_TERMINAL, child, CHECK, OUTPUT));
        if check != Err(taaj::Error::InvalidArgument) {
            return Err(format!("CHECK on another program gave {check:?}"));
        }
        Ok(())
    })();
    send(child, SIGKILL)?;
    expect(child, OPTIONS, Event::Ended(exit_code(SIGKILL)))?;
    result
}

fn fifo_read_back() -> Result<(), String> {
    use abi::sched::{FIFO, PROCESS, THREAD};
    let get = |target, id| taaj::sched_get(target, id, FIFO).map_err(|e| format!("SCHED_GET FIFO: {e:?}"));
    let set = |target, id, value| taaj::sched_set(target, id, FIFO, value).map_err(|e| format!("SCHED_SET FIFO {value}: {e:?}"));
    if get(THREAD, 0)? != 0 || get(PROCESS, 0)? != 0 {
        return Err(String::from("SCHED_FIFO before it was set"));
    }
    set(THREAD, 0, 1)?;
    if get(THREAD, 0)? != 1 {
        return Err(String::from("a thread's FIFO flag did not read back as set"));
    }
    if taaj::sched_set(THREAD, 0, FIFO, 2) != Err(taaj::Error::InvalidArgument) {
        return Err(String::from("FIFO 2 was not refused"));
    }
    set(THREAD, 0, 0)?;
    // The process's: every thread's, and a new one's from its start.
    set(PROCESS, 0, 1)?;
    let seen = alloc::sync::Arc::new(core::sync::atomic::AtomicU64::new(9));
    let theirs = seen.clone();
    let thread = taaj::thread::spawn(move || {
        let flag = taaj::sched_get(THREAD, 0, FIFO).unwrap_or(7);
        theirs.store(flag, core::sync::atomic::Ordering::SeqCst);
    })
    .map_err(|e| format!("a thread: {e:?}"))?;
    thread.join();
    let flag = seen.load(core::sync::atomic::Ordering::SeqCst);
    let mine = get(THREAD, 0)?;
    set(PROCESS, 0, 0)?;
    if flag != 1 || mine != 1 {
        return Err(format!("set on the process: a new thread read {flag}, this one {mine}, not 1"));
    }
    // A child's, by its handle.
    let child = start(&["spin"])?;
    let result = (|| {
        set(PROCESS, child, 1)?;
        match get(PROCESS, child)? {
            1 => Ok(()),
            other => Err(format!("a child's FIFO flag read {other}")),
        }
    })();
    send(child, SIGKILL)?;
    expect(child, OPTIONS, Event::Ended(exit_code(SIGKILL)))?;
    result
}

fn main() -> i64 {
    // Started again by check 6 or 7: a job's program that asks before it
    // writes or changes the terminal's settings, and ends with 0 once it
    // may (taaj::terminal_wait - what taaj::write and libc's tcsetattr do).
    match taaj::command_line().arguments.first().map(String::as_str) {
        Some("output") => {
            taaj::terminal_wait(abi::job_terminal::OUTPUT);
            return 0;
        }
        Some("settings") => {
            taaj::terminal_wait(abi::job_terminal::SETTINGS);
            return 0;
        }
        _ => {}
    }
    let checks: [Check; 9] = [
        ("held until killed", held_until_killed),
        ("stop, continue, stop", stop_continue_stop),
        ("SIGINT ends a stopped job", interrupt_ends_stopped),
        ("SPAWN_SYSTEM refused", system_refused),
        ("NOHANG", nohang),
        ("SIGTTOU: a background write under tostop", tostop_write_stops),
        ("SIGTTOU: POSIX's other cases", posix_other_cases),
        ("JOB_TERMINAL's rules", job_terminal_rules),
        ("SCHED_FIFO read back", fifo_read_back),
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
