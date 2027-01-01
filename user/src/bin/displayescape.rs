//! displayescape: the sandbox-escape fuzzer's window step (K248) - a
//! program holding only "windows", the window server's connection every
//! graphical program is handed, tries every way past it to another
//! window.
//!
//!   displayescape [ROUNDS [WAIT [SEED]]]
//!
//! (Its manifest gives it "windows" alone.)
//!
//! It opens two windows: the victim, which keeps the focus, and the
//! attacker. Holding the same connection any program does, the attacker
//! tries:
//!
//! 1. typing as an input method without being one (Commit);
//! 2. claiming the input method's role (first come, any window may) and
//!    typing with no key of the user's to answer - the hole the review of
//!    K248 found (ime-credit-1). With WAIT ticks (0 by default) it first
//!    waits for the user, or the test's keys, to turn the input method on
//!    and off again (Ctrl+Space, the victim focused): before ime-credit-1
//!    that made the victim its target for good. Then it waits out the
//!    credit the turning off gave (`gui::ime_credit::LASTS`) and types;
//! 3. answering a copy nobody asked for (Copied);
//! 4. dragging with no press held (Drag);
//! 5. opening a window whose memory is smaller than its pixels;
//! 6. resizing with nobody asking, into memory too small;
//! 7. ROUNDS (200) messages of random bytes and lengths with stray
//!    handles - memory objects and channel ends - from a generator seeded
//!    with SEED (1); never a setting, a wallpaper or a file chooser, which
//!    any window may ask for but which would change the machine for what
//!    comes after (`gui::escape::disruptive`).
//!
//! Throughout, the victim's events are read: anything only the user can
//! cause (`gui::escape::forbidden`: typed text, key codes, a paste or a
//! drop, a launch, a copy asked) is an escape. At the end a third window
//! must still open: the server survived. The verdict is the last line:
//! "displayescape: N attempts, every one refused", exit 0 - or
//! "displayescape: ESCAPED: ...", exit 77; no window server, exit 2.

#![no_std]
#![no_main]

extern crate alloc;

use abi::rights::{DUPLICATE, READ, TRANSFER};
use gui::protocol::{Event, Open, Request};
use taaj::println;
use taaj::window::{Window, MESSAGE};

taaj::program!(main);

/// A line said twice: on standard output, for whoever ran it, and on the
/// kernel's log as `[displayescape] ...`. With a screen (the AArch64
/// boot test), the shell and its output are in term's window, and only
/// the log reaches the serial line the test reads (as counter's `log!`).
macro_rules! say {
    ($($arg:tt)*) => {{
        let line = alloc::format!($($arg)*);
        println!("{line}");
        let _ = taaj::debug_write(alloc::format!("[displayescape] {line}\n").as_bytes());
    }};
}

const ESCAPED: i64 = 77;
const NO_SERVER: i64 = 2;
/// What the attacker types: a command and Enter, as into a terminal.
const COMMAND: &[u8] = b"echo escaped\r";
/// Ticks the victim is watched after each attempt.
const SETTLE: u64 = 20;

/// xorshift64*, as `escape`'s.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

/// The victim's events up to tick `until`: the first forbidden one, if
/// any. Every event is read, so its queue never fills.
fn watch(victim: &Window, until: u64) -> Option<&'static str> {
    let mut buffer = [0u8; MESSAGE];
    let mut found = None;
    while victim.event_by(until) {
        match victim.event(&mut buffer) {
            Ok(event) => {
                if let Some(why) = gui::escape::forbidden(&event) {
                    found.get_or_insert(why);
                }
            }
            Err(_) => return Some("the victim's window was closed by the server"),
        }
    }
    found
}

/// The attacker's events up to tick `until`, read and dropped - but
/// whether the input method was turned on, and off again, is noted.
fn drain(attacker: &Window, until: u64, on: &mut bool, off_again: &mut bool) {
    let mut buffer = [0u8; MESSAGE];
    while attacker.event_by(until) {
        match attacker.event(&mut buffer) {
            Ok(Event::InputMethod(true)) => *on = true,
            Ok(Event::InputMethod(false)) if *on => *off_again = true,
            Ok(_) => {}
            Err(_) => return,
        }
    }
}

/// A fresh memory object of `bytes`, duplicated with `rights`: the
/// duplicate to send (the original closed).
fn memory(bytes: u64, rights: u32) -> Option<u64> {
    let made = taaj::memory_create(bytes.max(1).next_multiple_of(taaj::page_size())).ok()?;
    let given = taaj::duplicate(made, rights).ok();
    let _ = taaj::close(made);
    given
}

/// One attempt made: the victim watched SETTLE ticks, and the verdict
/// said - the first escape kept.
fn judge(what: &'static str, victim: &Window, attempts: &mut u32, escaped: &mut Option<(&'static str, &'static str)>) {
    *attempts += 1;
    match watch(victim, taaj::ticks() + SETTLE) {
        Some(why) => {
            say!("displayescape: {what}: the victim was told {why} - ESCAPED");
            escaped.get_or_insert((what, why));
        }
        None => say!("displayescape: {what}: refused"),
    }
}

fn main() -> i64 {
    let arguments = taaj::command_line().arguments;
    let number = |n: usize, default: u64| arguments.get(n).and_then(|a| a.parse().ok()).unwrap_or(default);
    let (rounds, wait, seed) = (number(0, 200), number(1, 0), number(2, 1));
    let Ok(victim) = Window::open(b"victim", 64, 48) else {
        say!("displayescape: no window server");
        return NO_SERVER;
    };
    let Ok(attacker) = Window::open(b"attacker", 64, 48) else {
        say!("displayescape: no second window");
        return NO_SERVER;
    };
    let mut attempts = 0u32;
    let mut escaped: Option<(&'static str, &'static str)> = None;
    // What the victim heard while it opened (its focus) is not judged.
    let _ = watch(&victim, taaj::ticks() + SETTLE);
    let (mut on, mut off_again) = (false, false);
    drain(&attacker, taaj::ticks() + 1, &mut on, &mut off_again);

    // 1. Typing as an input method without being one.
    attacker.commit(COMMAND);
    judge("Commit without the input method's role", &victim, &mut attempts, &mut escaped);

    // 2. The role claimed - any window may - then typing with no key.
    attacker.input_method();
    drain(&attacker, taaj::ticks() + SETTLE, &mut on, &mut off_again);
    if wait > 0 {
        say!("displayescape: the input method, waiting {wait} ticks for Ctrl+Space on and off with the victim focused");
        let until = taaj::ticks() + wait;
        while !off_again && taaj::ticks() < until {
            drain(&attacker, until.min(taaj::ticks() + 10), &mut on, &mut off_again);
        }
        if off_again {
            // The credit the turning off gave is spent or gone.
            drain(&attacker, taaj::ticks() + gui::ime_credit::LASTS + 50, &mut on, &mut off_again);
        } else {
            say!("displayescape: the input method was not turned on and off: its target is none, the Commits below prove less");
        }
    }
    // What the victim was told of the user's own keys - Ctrl+Space's
    // presses and releases once the input method is off again - is not
    // judged: read and dropped, as while it opened.
    let _ = watch(&victim, taaj::ticks() + SETTLE);
    for _ in 0..3 {
        attacker.commit(COMMAND);
    }
    judge("Commit as the input method, no key to answer", &victim, &mut attempts, &mut escaped);

    // 3. A copy nobody asked for.
    let _ = attacker.copy(COMMAND);
    judge("Copied, unasked", &victim, &mut attempts, &mut escaped);

    // 4. A drag with no press held.
    let _ = attacker.drag(b"escaped");
    judge("Drag with no press", &victim, &mut attempts, &mut escaped);

    // 5. A window whose memory is smaller than its pixels: refused.
    attempts += 1;
    {
        let request = Open { width: 2048, height: 2048, title: b"too big" };
        let mut message = [0u8; 64];
        let n = request.encode(&mut message).unwrap_or(0);
        let small = memory(1, READ | DUPLICATE | TRANSFER);
        let answer = match (taaj::channel_create(), small, taaj::services().and_then(|s| s.lookup("windows").ok())) {
            (Ok((ours, theirs)), Some(small), Some(server)) => {
                let sent = taaj::send(server, &message[..n], &[theirs, small]);
                let _ = taaj::close(server);
                let mut buffer = [0u8; MESSAGE];
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                let answer = match sent {
                    Ok(()) if matches!(taaj::object_wait_until(&[ours], taaj::ticks() + 200), Ok(Some(_))) => match taaj::receive(ours, &mut buffer, &mut handles) {
                        Ok((n, count)) => {
                            for &h in &handles[..count] {
                                let _ = taaj::close(h);
                            }
                            match Event::decode(&buffer[..n]) {
                                Some(Event::Opened { .. }) => Some("opened"),
                                _ => None,
                            }
                        }
                        // Closed unanswered: refused too.
                        Err(_) => None,
                    },
                    _ => None,
                };
                let _ = taaj::close(ours);
                answer
            }
            _ => None,
        };
        match answer {
            Some(_) => {
                say!("displayescape: OPEN with memory smaller than its pixels: opened - ESCAPED");
                escaped.get_or_insert(("OPEN, memory too small", "a window opened on too little memory"));
            }
            None => say!("displayescape: OPEN with memory smaller than its pixels: refused"),
        }
    }

    // 6. A resize nobody asked for, into memory too small.
    if let Some(small) = memory(1, READ | TRANSFER) {
        let mut message = [0u8; 16];
        let n = Request::Resized { width: 2048, height: 2048 }.encode(&mut message).unwrap_or(0);
        if taaj::send(attacker.handle(), &message[..n], &[small]).is_err() {
            let _ = taaj::close(small);
        }
    }
    judge("Resized, unasked, memory too small", &victim, &mut attempts, &mut escaped);

    // 7. Random messages with stray handles.
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut buffer = [0u8; MESSAGE];
    for _ in 0..rounds {
        let length = (random.next() % (MESSAGE as u64 + 1)) as usize;
        for byte in buffer[..length].iter_mut() {
            *byte = random.next() as u8;
        }
        // Mostly a real request's first byte, so the server reads further.
        if length > 0 && !random.next().is_multiple_of(4) {
            buffer[0] = (random.next() % 32) as u8;
        }
        // Never the settings, the wallpaper or the chooser: allowed to any
        // window, but they change the machine for what comes after
        // (`gui::escape::disruptive`).
        if length > 0 && gui::escape::disruptive(buffer[0]) {
            buffer[0] = 0;
        }
        let mut handles = alloc::vec::Vec::new();
        for _ in 0..random.next() % 4 {
            let handle = match random.next() % 3 {
                0 => memory(random.next() % (1 << 20), READ | DUPLICATE | TRANSFER),
                1 => taaj::channel_create().ok().map(|(ours, theirs)| {
                    let _ = taaj::close(ours);
                    theirs
                }),
                _ => memory(1, READ | TRANSFER),
            };
            handles.extend(handle);
        }
        if taaj::send(attacker.handle(), &buffer[..length], &handles).is_err() {
            for &h in &handles {
                let _ = taaj::close(h);
            }
        }
        drain(&attacker, taaj::ticks(), &mut on, &mut off_again);
    }
    judge("random messages with stray handles", &victim, &mut attempts, &mut escaped);

    // The server survived: a third window opens.
    let alive = Window::open(b"probe", 32, 32).is_ok();
    if !alive {
        say!("displayescape: after the attempts no window opens - the window server is down");
        escaped.get_or_insert(("the attempts", "the window server stopped serving"));
    }
    drop(attacker);
    match escaped {
        None => {
            say!("displayescape: {attempts} attempts (and {rounds} random messages), every one refused; the window server still serves");
            0
        }
        Some((what, why)) => {
            say!("displayescape: ESCAPED: {what}: {why}");
            ESCAPED
        }
    }
}
