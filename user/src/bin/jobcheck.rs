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
//!    in a job's group whose word says behind with TOSTOP (set before it
//!    starts, as the shell's line does, k45-2), asks before a write to
//!    its terminal (JOB_TERMINAL's CHECK, taaj::terminal_wait) -
//!    Stopped(SIGTTOU). Brought in front (the group's word set, as the
//!    shell's `fg` does) and continued through the group, its write goes
//!    on and it ends with 0.
//! 7. POSIX's two other cases: behind without TOSTOP a write goes on
//!    (it ends with 0, never stopped); a change of the terminal's
//!    settings stops it, tostop or not - continued while still behind
//!    (`bg`), it is stopped again, as POSIX's retried call is.
//! 8. JOB_TERMINAL's rules: SET on itself, on a process, with unknown
//!    bits or through a group copy without KILL refused; GET reads what
//!    was set, on the group and on its program; CHECK only on itself;
//!    SIGNAL of no signal refused.
//! 9. SCHED_FIFO (K253, k45-k253-1): the kernel's FIFO flag, set on a
//!    thread, read back as set; set on the process, a thread made after
//!    starts with it; on a child, by its handle; 2 refused.
//! 10. A pipeline (k45-2, TheJat-WSL's review, mail 449): SIGTTOU goes to
//!    the whole job - `a | b &` under tostop, `a` writes, and `b` (here
//!    `forever spin`, which never writes) is stopped by SIGTTOU too.
//! 11. A grandchild (k45-2): `jobcheck relay` in the job starts `jobcheck
//!    output` itself (taaj's own start: a group inside the job's) - the
//!    grandchild's write stops the job, the relay with it; `fg` (the word
//!    and a SIGCONT on the group) lets the grandchild end, and the relay
//!    after it, with 0.
//! 12. Orphaned (k45-2, mail 449's bug 1): `jobcheck orphaner` sets its
//!    own job's word (behind, TOSTOP), starts two writers in it and ends
//!    once both are stopped. The kernel orphans the job, and as it has
//!    members stopped sends them SIGHUP then SIGCONT: the one that
//!    ignores SIGHUP is continued, asks again, and is refused - Orphaned
//!    (C's EIO), not stopped for ever; the other is ended by SIGHUP. They
//!    say so on a channel this program reads.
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
use alloc::vec::Vec;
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

/// This program started again (`arguments`: one of `main`'s roles), in
/// the job's group `group` if any - with this program's services handed
/// down: the relay and the orphaner start programs themselves, through
/// init (without them each ended with 3, "no start", in the first boot:
/// journal NNN-k45-2, Bugs).
fn start_self(arguments: &[&str], group: Option<Handle>) -> Result<Handle, String> {
    // Its output and errors this program's (check 12's writers say what
    // they were told on them): `Given::default()` hands no output at all.
    let given = taaj::start::Given { group, services: true, ..taaj::start::Given::inherited() };
    taaj::start::start("jobcheck", arguments, given)
}

/// A job's group with `word` (abi::job_terminal's), as the shell makes
/// one for each line (k45-2): the word set before anything starts in it.
fn job(word: u64) -> Result<Handle, String> {
    let group = taaj::sched_group_create(None).map_err(|e| format!("a group: {e:?}"))?;
    set_word(group, word)?;
    Ok(group)
}

fn word(handle: Handle) -> Result<u64, String> {
    taaj::job_terminal_get(handle).map_err(|e| format!("job_terminal GET: {e:?}"))
}

fn set_word(group: Handle, word: u64) -> Result<(), String> {
    taaj::job_terminal_set(group, word).map_err(|e| format!("job_terminal SET {word}: {e:?}"))
}

/// The shell's `fg` (k45-2): the job's word in front, then SIGCONT to
/// every program in it.
fn bring_in_front(group: Handle) -> Result<(), String> {
    set_word(group, abi::job_terminal::TOSTOP)?;
    taaj::job_terminal_signal(group, SIGCONT).map_err(|e| format!("job_terminal SIGNAL SIGCONT: {e:?}"))
}

/// The exit codes of `jobcheck output` and its kin: what the terminal
/// said (taaj::TerminalWait).
fn code_of(wait: taaj::TerminalWait) -> i64 {
    match wait {
        taaj::TerminalWait::Go => 0,
        taaj::TerminalWait::Orphaned => 5,
        taaj::TerminalWait::Caught => 6,
    }
}

fn tostop_write_stops() -> Result<(), String> {
    use abi::job_terminal::{BACKGROUND, TOSTOP};
    let group = job(BACKGROUND | TOSTOP)?;
    let child = start_self(&["output"], Some(group))?;
    let result = (|| {
        expect(child, STOPPED, Event::Stopped(SIGTTOU))?;
        match (word(child)?, word(group)?) {
            (w, g) if w == BACKGROUND | TOSTOP && g == w => {}
            (w, g) => return Err(format!("its word is {w}, its group's {g}, not BACKGROUND | TOSTOP")),
        }
        // `fg`: in front first, then continued. Not `Continued` looked
        // for: a wait tells the latest state, as POSIX's waitpid does,
        // and this child writes and ends at once - on AArch64 it had
        // ended before the wait looked (`told Ended(0), not Continued`,
        // journal NNN-k45-k253-1, Bug 2). Its end with 0 is the proof
        // that it went on, in front, and wrote. Asked for its end alone
        // (no options), so that a quick wait's `Continued` is not told
        // either.
        bring_in_front(group)?;
        expect(child, 0, Event::Ended(0))
    })();
    if result.is_err() {
        let _ = taaj::signal_send(child, SIGKILL);
    }
    let _ = taaj::close(group);
    result
}

fn posix_other_cases() -> Result<(), String> {
    use abi::job_terminal::BACKGROUND;
    // Behind, tostop off: the write goes on.
    let group = job(BACKGROUND)?;
    let child = start_self(&["output"], Some(group))?;
    expect(child, OPTIONS, Event::Ended(0)).map_err(|why| format!("a background write without tostop: {why}"))?;
    // A change of settings behind: stopped, tostop or not; continued
    // still behind (`bg`), stopped again.
    let child = start_self(&["settings"], Some(group))?;
    let result = (|| {
        expect(child, STOPPED, Event::Stopped(SIGTTOU))?;
        // Its continue is not looked for (Bug 2: the latest state is
        // told, and it is stopped again at once); a second stop by
        // SIGTTOU proves it was continued and asked again.
        taaj::job_terminal_signal(group, SIGCONT).map_err(|e| format!("SIGNAL SIGCONT: {e:?}"))?;
        expect(child, STOPPED, Event::Stopped(SIGTTOU)).map_err(|why| format!("continued behind: {why}"))
    })();
    send(child, SIGKILL)?;
    expect(child, OPTIONS, Event::Ended(exit_code(SIGKILL)))?;
    let _ = taaj::close(group);
    result
}

fn job_terminal_rules() -> Result<(), String> {
    use abi::job_terminal::{BACKGROUND, CHECK, OUTPUT, SIGNAL, TOSTOP};
    use abi::signal::SELF;
    if taaj::job_terminal_set(SELF, 0) != Err(taaj::Error::InvalidArgument) {
        return Err(String::from("SET on itself was not refused"));
    }
    // In the shell's job, in front with tostop off (jobcheck-test runs it
    // so): its word says nothing.
    if word(SELF)? != 0 {
        return Err(String::from("its own word is not 0: its job is in front, tostop off"));
    }
    let group = job(0)?;
    let child = start_self(&["spin"], Some(group))?;
    let result = (|| {
        if taaj::job_terminal_set(child, 0) != Err(taaj::Error::WrongType) {
            return Err(String::from("SET on a process, not its group, was not refused"));
        }
        if taaj::job_terminal_set(group, 4) != Err(taaj::Error::InvalidArgument) {
            return Err(String::from("SET of an unknown bit was not refused"));
        }
        set_word(group, BACKGROUND | TOSTOP)?;
        if word(group)? != BACKGROUND | TOSTOP || word(child)? != BACKGROUND | TOSTOP {
            return Err(String::from("GET did not read what SET wrote, on the group and on its program"));
        }
        // The copy a program is handed: no KILL, no SET, no SIGNAL.
        let copy = taaj::duplicate(group, taaj::rights::DUPLICATE | taaj::rights::TRANSFER).map_err(|e| format!("duplicate: {e:?}"))?;
        let (set, signal) = (taaj::job_terminal_set(copy, 0), taaj::job_terminal_signal(copy, SIGCONT));
        let _ = taaj::close(copy);
        if set != Err(taaj::Error::AccessDenied) || signal != Err(taaj::Error::AccessDenied) {
            return Err(format!("a copy without KILL: SET gave {set:?}, SIGNAL {signal:?}, not AccessDenied"));
        }
        // Signal 0 counts the group's programs, sends nothing (k45-tty-1's
        // review: libc keeps a group while it has any); past the last
        // signal, refused.
        let counted = taaj::job_terminal_count(group);
        if counted != Ok(1) {
            return Err(format!("SIGNAL of signal 0 gave {counted:?}, not Ok(1): the one program"));
        }
        let past = abi::decode(taaj::syscall(abi::call::JOB_TERMINAL, group, SIGNAL, abi::signal::MAX + 1));
        if past != Err(taaj::Error::InvalidArgument) {
            return Err(format!("SIGNAL of signal {} gave {past:?}", abi::signal::MAX + 1));
        }
        let check = abi::decode(taaj::syscall(abi::call::JOB_TERMINAL, child, CHECK, OUTPUT));
        if check != Err(taaj::Error::InvalidArgument) {
            return Err(format!("CHECK on another program gave {check:?}"));
        }
        Ok(())
    })();
    send(child, SIGKILL)?;
    expect(child, OPTIONS, Event::Ended(exit_code(SIGKILL)))?;
    // Its program ended (still held, by `child`): none counted.
    let counted = taaj::job_terminal_count(group);
    let _ = taaj::close(group);
    result?;
    if counted != Ok(0) {
        return Err(format!("SIGNAL of signal 0 after its program ended gave {counted:?}, not Ok(0)"));
    }
    Ok(())
}

fn pipeline_stops_whole() -> Result<(), String> {
    use abi::job_terminal::{BACKGROUND, TOSTOP};
    let group = job(BACKGROUND | TOSTOP)?;
    // `b` first, so it surely runs before `a` writes; it never writes.
    let b = start_self(&["spin"], Some(group))?;
    let a = start_self(&["output"], Some(group))?;
    let result = (|| {
        expect(a, STOPPED, Event::Stopped(SIGTTOU)).map_err(|why| format!("the writer: {why}"))?;
        expect(b, STOPPED, Event::Stopped(SIGTTOU)).map_err(|why| format!("the other program of the job: {why}"))?;
        bring_in_front(group)?;
        expect(a, 0, Event::Ended(0)).map_err(|why| format!("the writer, in front: {why}"))
    })();
    if result.is_err() {
        let _ = taaj::signal_send(a, SIGKILL);
    }
    send(b, SIGKILL)?;
    expect(b, 0, Event::Ended(exit_code(SIGKILL)))?;
    let _ = taaj::close(group);
    result
}

fn grandchild_stops() -> Result<(), String> {
    use abi::job_terminal::{BACKGROUND, TOSTOP};
    let group = job(BACKGROUND | TOSTOP)?;
    let relay = start_self(&["relay"], Some(group))?;
    let result = (|| {
        // The relay never writes: stopped by its grandchild's SIGTTOU,
        // sent to the whole job.
        expect(relay, STOPPED, Event::Stopped(SIGTTOU)).map_err(|why| format!("the relay: {why}"))?;
        // `fg`: the grandchild, whom this program holds no handle to, is
        // continued through the group, writes, ends; then the relay.
        bring_in_front(group)?;
        expect(relay, 0, Event::Ended(0)).map_err(|why| format!("after fg: {why}"))
    })();
    if result.is_err() {
        let _ = taaj::job_terminal_signal(group, SIGKILL);
    }
    let _ = taaj::close(group);
    result
}

fn orphaned_refused() -> Result<(), String> {
    let (read, write) = taaj::channel_create().map_err(|e| format!("a channel: {e:?}"))?;
    let given = taaj::start::Given { output: Some(write), screen: false, services: true, ..taaj::start::Given::default() };
    let orphaner = taaj::start::start("jobcheck", &["orphaner"], given)?;
    expect(orphaner, 0, Event::Ended(0)).map_err(|why| format!("the orphaner: {why}"))?;
    // Everything its writers said, until both have ended (their copies
    // of the channel closed) - at most 20 s.
    let deadline = taaj::ticks() + 20 * abi::TICKS_PER_SECOND;
    let mut said = String::new();
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    loop {
        match taaj::receive_until(read, &mut message, &mut [], deadline) {
            Ok((n, _)) if n > 0 && message[0] == abi::stream::DATA => said.push_str(core::str::from_utf8(&message[1..n]).unwrap_or("?")),
            Ok(_) => {}
            Err(taaj::Error::PeerClosed) => break,
            Err(e) => {
                let _ = taaj::close(read);
                return Err(format!("reading what they said ({said:?}): {e:?}"));
            }
        }
    }
    let _ = taaj::close(read);
    let lines: Vec<&str> = said.lines().collect();
    if !lines.contains(&"orphaned: Orphaned") {
        return Err(format!("the writer that ignores SIGHUP did not say Orphaned: {said:?}"));
    }
    // Its "asking" may or may not have gone before the other's SIGTTOU
    // stopped it too: only that it never went on is looked at. Both ended
    // (the channel closed), so SIGHUP ended it - jobcheck-test.sh looks
    // for the kernel's line too.
    if lines.iter().any(|line| line.starts_with("hup: went on")) {
        return Err(format!("the writer that takes SIGHUP's default was not ended by it: {said:?}"));
    }
    Ok(())
}

/// `jobcheck orphaner` (check 12): sets its own job's word, behind with
/// TOSTOP - so it is the job's shell - starts two writers in it, and
/// ends once both are stopped. 0, or a code saying what went wrong.
fn orphaner() -> i64 {
    use abi::job_terminal::{BACKGROUND, TOSTOP};
    let Ok(group) = job(BACKGROUND | TOSTOP) else { return 2 };
    // One after the other: the second's SIGTTOU stops the whole job, and
    // the first must have said it ignores SIGHUP by then.
    for role in ["orphaned", "hup"] {
        let Ok(writer) = start_self(&[role], Some(group)) else { return 3 };
        if expect(writer, STOPPED, Event::Stopped(SIGTTOU)).is_err() {
            let _ = taaj::job_terminal_signal(group, SIGKILL);
            return 4;
        }
    }
    // Ends with the job stopped: the kernel's to deal with.
    0
}

/// `jobcheck output` (checks 6, 7, 10, 11): asks before a write, as
/// taaj::write does, counting the STOPPED answers. 0 once it may write,
/// having been told STOPPED at most once - each of these checks stops it
/// once - or 7: it asked again while still stopped. The kernel held a
/// program stopped by its own CHECK only at its next interrupt, so it
/// went on asking until the next tick (k45-2's Bugs: 18 asks in one
/// stop); held inside the call now, it asks once more, continued.
fn output() -> i64 {
    use abi::job_terminal::{CHECK, GO, ORPHANED, OUTPUT, STOPPED};
    let mut stopped = 0;
    loop {
        match abi::decode(taaj::syscall(abi::call::JOB_TERMINAL, abi::signal::SELF, CHECK, OUTPUT)) {
            Ok(STOPPED) => stopped += 1,
            Ok(GO) if stopped <= 1 => return 0,
            Ok(GO) => return 7,
            Ok(ORPHANED) => return 5,
            _ => return 6,
        }
    }
}

/// Says `line` on standard output (check 12's channel).
fn say(line: &str) {
    let _ = taaj::write(format!("{line}\n").as_bytes());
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
    // Started again by the checks from 6: a job's program that asks
    // before it writes or changes the terminal's settings, and ends with
    // what the terminal said (`code_of`: 0 once it may) - taaj::write and
    // libc's tcsetattr ask so (taaj::terminal_wait).
    match taaj::command_line().arguments.first().map(String::as_str) {
        Some("output") => return output(),
        Some("settings") => return code_of(taaj::terminal_wait(abi::job_terminal::SETTINGS)),
        Some("spin") => loop {
            core::hint::spin_loop();
        },
        // Check 11: a program of the job starting one of its own, as a
        // script's `sh` starts `cat`: given no group, taaj's start puts
        // it in one inside this one's job. Ends as the grandchild did.
        Some("relay") => {
            let Ok(grandchild) = start_self(&["output"], None) else { return 3 };
            return match taaj::wait_events(&[grandchild], 0) {
                Ok((_, Event::Ended(code))) => code,
                _ => 4,
            };
        }
        Some("orphaner") => return orphaner(),
        // Check 12's two writers: SIGHUP ignored, or SIGHUP's default.
        Some("orphaned") => {
            let _ = taaj::signal_setup(0, 0, abi::signal::bit(abi::signal::SIGHUP), 0);
            let wait = taaj::terminal_wait(abi::job_terminal::OUTPUT);
            say(&format!("orphaned: {wait:?}"));
            return code_of(wait);
        }
        Some("hup") => {
            say("hup: asking");
            let wait = taaj::terminal_wait(abi::job_terminal::OUTPUT);
            say(&format!("hup: went on ({wait:?})"));
            return code_of(wait);
        }
        _ => {}
    }
    let checks: [Check; 12] = [
        ("held until killed", held_until_killed),
        ("stop, continue, stop", stop_continue_stop),
        ("SIGINT ends a stopped job", interrupt_ends_stopped),
        ("SPAWN_SYSTEM refused", system_refused),
        ("NOHANG", nohang),
        ("SIGTTOU: a background write under tostop", tostop_write_stops),
        ("SIGTTOU: POSIX's other cases", posix_other_cases),
        ("JOB_TERMINAL's rules", job_terminal_rules),
        ("SCHED_FIFO read back", fifo_read_back),
        ("SIGTTOU to the whole job: a pipeline", pipeline_stops_whole),
        ("SIGTTOU to the whole job: a grandchild", grandchild_stops),
        ("an orphaned job: EIO, not a hang", orphaned_refused),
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
