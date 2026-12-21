//! ptytest: a test of the SSH session's terminal (K185, pty-2) without
//! SSH - `taaj::pty::Session` with a real shell on its other side, and
//! this program as the client: it types what a person at `ssh -t` would
//! (the bytes a terminal in raw mode sends) and reads what their
//! terminal would be sent.
//!
//!   with programs ptytest
//!
//! It starts the built-in `shell` on the session's ends, as sshd-3 will,
//! and checks, each within a time limit:
//!   - the greeting and the prompt arrive, and bracketed pastes are
//!     turned on for the client (the line editor asks for them);
//!   - a typed line is echoed, a DEL rubs out (Backspace), and the
//!     command's output comes with "\r\n" line ends (ONLCR) - every "\n"
//!     the client gets has a "\r" before it;
//!   - `stty size` is answered with the size given at the start, and
//!     with the new one after `resize`;
//!   - Ctrl+C stops a program that sleeps (`forever sleep`), and the
//!     prompt comes back;
//!   - `exit` ends the session: the screen closes, the pastes are turned
//!     off again, `finished` says so, and the shell's process ends.
//!
//! It says "ptytest: N checks, all passed", or each failure and then
//! "ptytest: K of N checks failed" (code 1).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use taaj::pty::{Session, Terminal};
use taaj::start::Given;
use taaj::{println, Handle};

taaj::program!(main);

/// How long each step may take, in ticks: 30 s - a shell started and a
/// program run from the disk under TCG on AArch64, with room to spare.
const PATIENCE: u64 = 3000;

/// The shell's prompt with no PS1, in the root (shell.rs's `prompt`).
const PROMPT: &[u8] = b"taaj:/> ";

/// The size the session starts with, and the one it is changed to.
const START: (u32, u32) = (100, 30);
const RESIZED: (u32, u32) = (120, 40);

struct Test {
    session: Session,
    shell: Handle,
    /// Everything the client was sent.
    client: Vec<u8>,
    checks: u32,
    failed: u32,
}

impl Test {
    /// Drives the session until `done` holds for what the client got
    /// from `from` on, or PATIENCE runs out. True if it held.
    fn until(&mut self, from: usize, done: &dyn Fn(&Session, &[u8]) -> bool) -> bool {
        let end = taaj::ticks() + PATIENCE;
        loop {
            let client = &mut self.client;
            self.session.step(&mut |bytes: &[u8]| {
                client.extend_from_slice(bytes);
                bytes.len()
            });
            if done(&self.session, &self.client[from.min(self.client.len())..]) {
                return true;
            }
            let now = taaj::ticks();
            if now >= end {
                return false;
            }
            let mut waits = Vec::new();
            self.session.waits(&mut waits);
            let deadline = self.session.deadline().map_or(end, |at| at.min(end));
            if waits.is_empty() {
                taaj::sleep(deadline.saturating_sub(now).max(1));
            } else {
                let _ = taaj::object_wait_for(&waits, Some(deadline));
            }
        }
    }

    /// Types `keys` as a client would: all of them, as the session takes
    /// them (it may take fewer at a time while the shell is busy).
    fn type_keys(&mut self, keys: &[u8]) -> bool {
        let mut typed = 0;
        loop {
            typed += self.session.input(&keys[typed..]);
            if typed == keys.len() {
                return true;
            }
            // No room: the session is driven until there is again.
            if !self.until(usize::MAX, &|session, _| session.input_room()) {
                return false;
            }
        }
    }

    /// One check: said only if it failed.
    fn check(&mut self, ok: bool, what: &str) {
        self.checks += 1;
        if !ok {
            self.failed += 1;
            println!("ptytest: FAIL: {what}");
        }
    }

    /// Types `keys`, then waits until the client got `wanted` after what
    /// it had: a check named `what`. Where the client's bytes for this
    /// step start.
    fn exchange(&mut self, keys: &[u8], wanted: &[u8], what: &str) -> usize {
        let from = self.client.len();
        let typed = self.type_keys(keys);
        let seen = typed && self.until(from, &|_, got| contains(got, wanted));
        self.check(seen, what);
        from
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || haystack.windows(needle.len()).any(|window| window == needle)
}

/// The position just after the first `needle` in `haystack`.
fn after(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle).map(|at| at + needle.len())
}

/// The last bytes the client got, escaped, for a failure's log.
fn tail(bytes: &[u8]) -> String {
    let mut text = String::new();
    for &byte in &bytes[bytes.len().saturating_sub(160)..] {
        match byte {
            b'\r' => text.push_str("\\r"),
            b'\n' => text.push_str("\\n"),
            0x20..=0x7E => text.push(byte as char),
            _ => text.push_str(&alloc::format!("\\x{byte:02x}")),
        }
    }
    text
}

fn main() -> i64 {
    let terminal = Terminal { term: b"xterm-256color", columns: START.0, rows: START.1 };
    let (session, ends) = match Session::new(&terminal) {
        Ok(made) => made,
        Err(error) => {
            println!("ptytest: no channels for the session: {error:?}");
            return 2;
        }
    };
    let environment = session.environment();
    let environment: Vec<&str> = environment.as_deref().into_iter().collect();
    // As sshd-3 will start it: the shell's ends as its standard input and
    // output, not said to be the screen (it gives its programs SCREEN
    // itself), this program's names handed down, and no log right.
    let given = Given { input: Some(ends.keys), output: Some(ends.screen), no_log: true, services: true, ..Default::default() };
    let shell = match taaj::start::start_built_in("shell", &[], &environment, given) {
        Ok(process) => process,
        Err(why) => {
            println!("ptytest: the shell could not be started: {why}");
            return 2;
        }
    };
    let mut test = Test { session, shell, client: Vec::new(), checks: 0, failed: 0 };

    // The greeting and the first prompt; the line editor's raw mode with
    // pastes, told to the client.
    let greeted = test.until(0, &|_, got| contains(got, b"Welcome to TheTaaJ") && contains(got, PROMPT));
    test.check(greeted, "no greeting and prompt from the shell");
    test.check(contains(&test.client, b"\x1b[?2004h"), "the client was not told to bracket pastes");

    // A line typed with a mistake rubbed out by DEL (a terminal's
    // Backspace): echoed by the shell's editor, run, its output with
    // CRLF, then the prompt again.
    // The editor ends the line with "\n" (ONLCR: "\r\n") and turns the
    // pastes off (ESC [ ? 2004 l) before the command runs; the command's
    // line and the prompt follow. So the command's output is the "hi"
    // right before "\r\n" and the prompt - the echoed line's "hi" is
    // followed by the paste mark, not by the prompt.
    let from = test.exchange(b"echo hx\x7fi\r", b"hi\r\ntaaj:/> ", "echo hi: no \"hi\\r\\n\" and prompt came back");
    let got = &test.client[from..];
    test.check(contains(got, b"echo h") && contains(got, b"\r\n\x1b[?2004l"), "the typed line was not echoed and ended");

    // The size: as given at the start, then after a window-change.
    test.exchange(b"stty size\r", b"30 100\r\ntaaj:/> ", "stty size did not say 30 100");
    let changed = test.session.resize(RESIZED.0, RESIZED.1);
    test.check(changed, "resize did not say the size changed");
    test.exchange(b"stty size\r", b"40 120\r\ntaaj:/> ", "stty size did not say 40 120 after resize");

    // Ctrl+C: the discipline sends it alone, the shell stops its
    // foreground program, and the prompt comes back.
    test.exchange(b"forever sleep\r", b"forever: sleep until stopped", "forever did not start");
    let from = test.exchange(b"\x03", b"forever was stopped", "Ctrl+C did not stop forever");
    let back = test.until(from, &|_, got| after(got, b"forever was stopped").is_some_and(|at| contains(&got[at..], PROMPT)));
    test.check(back, "no prompt after Ctrl+C");

    // The end: `exit`, the screen closed by the shell, pastes turned off
    // for the client's terminal, the session finished, the process ended.
    let from = test.client.len();
    let typed = test.type_keys(b"exit\r");
    let finished = typed && test.until(from, &|session, _| session.finished());
    test.check(finished, "exit did not finish the session");
    test.check(test.session.keys_closed() && test.session.screen_closed(), "the shell's channels did not close");
    let off = test.client.windows(8).rposition(|window| window == b"\x1b[?2004l");
    let on = test.client.windows(8).rposition(|window| window == b"\x1b[?2004h");
    test.check(matches!((on, off), (Some(on), Some(off)) if off > on), "bracketed pastes were not turned off at the end");
    let ended = matches!(taaj::object_wait_until(&[test.shell], taaj::ticks() + PATIENCE), Ok(Some(_)));
    test.check(ended, "the shell's process did not end");

    // ONLCR, over everything: no line feed without its carriage return.
    let bare = test.client.windows(2).filter(|pair| pair[1] == b'\n' && pair[0] != b'\r').count() + usize::from(test.client.first() == Some(&b'\n'));
    test.check(bare == 0, "line feeds without a carriage return reached the client");
    let dropped = test.session.take_dropped();
    test.check(dropped == taaj::pty::Dropped::default(), "the session dropped keys, output or messages");

    let _ = taaj::close(test.shell);
    if test.failed == 0 {
        println!("ptytest: {} checks, all passed", test.checks);
        0
    } else {
        println!("ptytest: the client's last bytes: {}", tail(&test.client));
        println!("ptytest: {} of {} checks failed", test.failed, test.checks);
        1
    }
}
