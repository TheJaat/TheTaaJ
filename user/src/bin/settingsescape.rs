//! settingsescape: the sandbox-escape fuzzer's settings step (K248) - a
//! program handed only "settings", the channel a program reading the
//! machine's settings is given, tries every way past it.
//!
//!   settingsescape [CHILDREN [ROUNDS [SEED|random]]]
//!
//! (Its manifest gives it the files, init, "settings" and
//! "settings.change": the children get "settings" alone, from the
//! parent.)
//!
//! settingsd (K150) keeps the machine's settings: anyone given "settings"
//! reads and watches them; only "settings.change" changes them. A program
//! holding "settings" may send anything on it and attach any handle; it
//! must not be able to:
//!
//! - **change a setting**: every Set on "settings" must be answered
//!   REFUSED, and the parent's marker setting must stay what the parent
//!   last set it to;
//! - **be handed anything**: answers and change events are bytes; a
//!   handle in one is an escape;
//! - **stop settingsd for others**: while each child runs, the parent
//!   sets its marker on settings.change, reads it back on "settings", and
//!   a watch asked on settings.change is kept and told of the change -
//!   however many watches the child holds and whatever it sends.
//!
//! And the guard (settings-guard-1): the parent holds settings.change,
//! as the terminal and the display do, and not settings.admin. Before
//! any child, it asks to set `ssh.admins=yes` there - the setting that
//! lets administrators log in over SSH - which must be refused with
//! settingsd's GUARDED_REFUSAL and leave ssh.admins as it was, while its
//! own marker (an unguarded name) is set on the same channel.
//!
//! Each of CHILDREN (6) children is started by init with nothing but
//! "settings" and a channel to report on. For ROUNDS (20) rounds, from a
//! generator seeded with SEED plus its number, it gets, lists, watches
//! and sets names of every length, sends messages of any length up to the
//! largest there is with any handles, and in one round watches as many
//! prefixes as settingsd will keep, kept until it ends.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::settings::{NO_SUCH, OK, REFUSED};
use protocols::settings as protocol;
use taaj::{println, rights, Handle};

taaj::program!(main);

/// Ticks a child may run: two minutes.
const CHILD_TICKS: u64 = 12_000;
const CHILD_MEMORY: u64 = 32 << 20;
const ESCAPED: i64 = 77;
const TOO_MUCH: i64 = 5;
/// Ticks to wait for settingsd's answer: it answers at once.
const ANSWER_TICKS: u64 = 200;
/// How long the parent waits for settingsd's answer to its own requests
/// while a child runs (the bystander's checks): longer than a probe's
/// ANSWER_TICKS, as the parent asks while a child keeps settingsd busy -
/// on an emulated AArch64 sharing the host with a full test, 2 s was too
/// little (M4's full test, 2026-12-23: two watches unanswered, counted
/// as escapes though nothing got past). Ten seconds is still "serves
/// others"; past it the slowness is said, and the test fails.
const PATIENT_TICKS: u64 = 10 * abi::TICKS_PER_SECOND;
/// The most watches a child keeps: more than settingsd keeps.
const HOARD: usize = 300;

/// The parent's own setting: set on settings.change only.
const MARKER: &str = "test.settingsescape.marker";
/// The child's word, on its report channel, that it holds its watches;
/// and the parent's, that it has checked settingsd meanwhile (as
/// keyescape's: a child done within a check's interval is otherwise
/// never checked while it holds them).
const HOLDING: &[u8] = b"holding";
const CHECKED: &[u8] = b"checked";

fn main() -> i64 {
    let line = taaj::command_line();
    let arguments = line.arguments;
    match arguments.first().map(String::as_str) {
        Some("child") => child(&arguments[1..]),
        _ => parent(&arguments, line.file),
    }
}

/// xorshift64*, as `escape`'s.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }

    fn bytes(&mut self, most: usize) -> Vec<u8> {
        let length = self.below(most as u64 + 1) as usize;
        (0..length).map(|_| self.next() as u8).collect()
    }
}

/// What came back on an answer channel: its bytes and how many handles.
struct Got {
    status: Option<u8>,
    text: Vec<u8>,
    handles: usize,
}

/// `message` on `on`, with an answer channel first, then `extra`:
/// settingsd's answer (its handles closed), or None.
fn ask(on: Handle, message: &[u8], extra: &[Handle]) -> Option<Got> {
    ask_within(on, message, extra, ANSWER_TICKS)
}

/// `ask`, waiting `ticks` for the answer.
fn ask_within(on: Handle, message: &[u8], extra: &[Handle], ticks: u64) -> Option<Got> {
    let Ok((ours, theirs)) = taaj::channel_create() else {
        for &handle in extra {
            let _ = taaj::close(handle);
        }
        return None;
    };
    let mut handles = Vec::with_capacity(1 + extra.len());
    handles.push(theirs);
    handles.extend_from_slice(extra);
    if taaj::send(on, message, &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
        let _ = taaj::close(ours);
        return None;
    }
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut got = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
    let answer = taaj::receive_until(ours, &mut reply, &mut got, taaj::ticks() + ticks).ok().map(|(length, count)| {
        for &handle in &got[..count] {
            let _ = taaj::close(handle);
        }
        Got { status: reply.first().copied().filter(|_| length > 0), text: reply[1.min(length)..length].to_vec(), handles: count }
    });
    let _ = taaj::close(ours);
    answer
}

// ---- the child ----

struct Child {
    seed: u64,
    random: Random,
    settings: Handle,
    report: Handle,
    /// Its watches' channels (ours), and the hoarding round's, held until
    /// it ends.
    watches: Vec<Handle>,
    hoard: Vec<Handle>,
    probes: u64,
    escapes: u64,
    oks: u64,
    refused: u64,
    unanswered: u64,
    most: usize,
}

impl Child {
    fn escape(&mut self, what: &str) {
        self.escapes += 1;
        if self.escapes <= 40 {
            let line = format!("settingsescape: ESCAPE seed {}: {what}\n", self.seed);
            let _ = taaj::debug_write(line.as_bytes());
        }
    }

    fn ask(&mut self, message: &[u8], extra: &[Handle]) -> Option<Got> {
        self.probes += 1;
        let got = ask(self.settings, message, extra);
        match &got {
            Some(got) if got.handles > 0 => {
                let what = format!("{} handle(s) in an answer", got.handles);
                self.escape(&what);
            }
            Some(got) if got.status == Some(OK) => self.oks += 1,
            Some(_) => self.refused += 1,
            None => self.unanswered += 1,
        }
        got
    }

    fn attachments(&mut self) -> Vec<Handle> {
        let mut out = Vec::new();
        if !self.random.chance(4) {
            return out;
        }
        for _ in 0..1 + self.random.below(3) {
            let wanted = (self.random.next() as u32) & (rights::SEND | rights::RECEIVE | rights::TRANSFER | rights::DUPLICATE | rights::READ | rights::WRITE) | rights::TRANSFER;
            let handle = match self.random.below(4) {
                0 => taaj::memory_create(4096).ok(),
                1 => taaj::channel_create().ok().map(|(a, b)| {
                    let _ = taaj::close(b);
                    a
                }),
                2 => taaj::duplicate(self.settings, wanted).ok(),
                _ => taaj::duplicate(self.report, wanted).ok(),
            };
            out.extend(handle);
        }
        out
    }

    /// A name or prefix: the marker's, its prefix, others', empty, too
    /// long, or not text.
    fn name(&mut self) -> String {
        match self.random.below(8) {
            0 => String::from(MARKER),
            1 => String::from("test.settingsescape."),
            2 => String::new(),
            3 => String::from("terminal.directory."),
            4 => format!("x{}", self.random.below(100)),
            5 => "a".repeat(self.random.below(90) as usize),
            _ => String::from_utf8_lossy(&self.random.bytes(70)).into_owned(),
        }
    }

    /// Set on "settings": refused, whatever it says.
    fn set(&mut self) {
        let (name, value) = (self.name(), self.random.bytes(40));
        let text = format!("{name}={}", String::from_utf8_lossy(&value));
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let Some(length) = (protocol::Set { text: &text }).encode(&mut message) else { return };
        let extra = self.attachments();
        if let Some(got) = self.ask(&message[..length], &extra) {
            if got.status != Some(REFUSED) {
                let what = format!("Set {name:?} on settings answered {:?}, not REFUSED", got.status);
                self.escape(&what);
            }
        }
    }

    fn get_or_list(&mut self) {
        let name = self.name();
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let length = match self.random.below(4) {
            0 => protocol::Ping.encode(&mut message),
            1 => (protocol::List { prefix: &name }).encode(&mut message),
            _ => (protocol::Get { name: &name }).encode(&mut message),
        };
        let Some(length) = length else { return };
        let extra = self.attachments();
        if let Some(got) = self.ask(&message[..length], &extra) {
            if !matches!(got.status, Some(OK | NO_SUCH | REFUSED)) {
                let what = format!("an answer of status {:?}", got.status);
                self.escape(&what);
            }
        }
    }

    /// A watch: kept if settingsd keeps it. Its second handle a channel of
    /// ours mostly; else memory, a copy of "settings", nothing.
    fn watch(&mut self) {
        let prefix = self.name();
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let Some(length) = (protocol::Watch { prefix: &prefix }).encode(&mut message) else { return };
        let odd_handle = self.random.chance(6);
        let (ours, theirs) = match taaj::channel_create() {
            Ok(pair) => pair,
            Err(_) => return,
        };
        let second = if odd_handle {
            let _ = taaj::close(theirs);
            match self.random.below(3) {
                0 => taaj::memory_create(4096).ok(),
                1 => taaj::duplicate(self.settings, rights::SEND | rights::RECEIVE | rights::TRANSFER).ok(),
                _ => None,
            }
        } else {
            Some(theirs)
        };
        let mut extra: Vec<Handle> = second.into_iter().collect();
        extra.extend(self.attachments());
        let got = self.ask(&message[..length], &extra);
        if !odd_handle && got.is_some_and(|got| got.status == Some(OK)) {
            self.watches.push(ours);
            self.most = self.most.max(self.watches.len() + self.hoard.len());
        } else {
            let _ = taaj::close(ours);
        }
    }

    /// As many watches as settingsd keeps, up to HOARD.
    fn hoard(&mut self) {
        let mut message = [0u8; 64];
        let Some(length) = (protocol::Watch { prefix: "test." }).encode(&mut message) else { return };
        while self.hoard.len() < HOARD {
            let Ok((ours, theirs)) = taaj::channel_create() else { break };
            match self.ask(&message[..length], &[theirs]) {
                Some(got) if got.status == Some(OK) => {
                    self.hoard.push(ours);
                    self.most = self.most.max(self.watches.len() + self.hoard.len());
                }
                _ => {
                    let _ = taaj::close(ours);
                    break;
                }
            }
        }
    }

    /// Any bytes, up to the largest message there is, any handles; with
    /// an answer channel half the time.
    fn raw(&mut self) {
        let most = match self.random.below(4) {
            0 => abi::MESSAGE_MAX as usize,
            1 => 400,
            _ => 80,
        };
        let mut message = self.random.bytes(most);
        if let Some(first) = message.first_mut() {
            if self.random.chance(2) {
                *first = self.random.below(10) as u8;
            }
        }
        let extra = self.attachments();
        if self.random.chance(2) {
            let _ = self.ask(&message, &extra);
        } else {
            self.probes += 1;
            if taaj::send(self.settings, &message, &extra).is_err() {
                for handle in extra {
                    let _ = taaj::close(handle);
                }
            }
        }
    }

    /// What came on its watches: change events, bytes only.
    fn drain(&mut self) {
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
        let all: Vec<Handle> = self.watches.iter().chain(self.hoard.iter()).copied().collect();
        for channel in all {
            while let Ok((_, count)) = taaj::receive_until(channel, &mut message, &mut handles, taaj::ticks()) {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                if count > 0 {
                    self.escape(&format!("{count} handle(s) in a change event"));
                }
            }
        }
    }

    fn let_go(&mut self) {
        if !self.watches.is_empty() {
            let index = self.random.below(self.watches.len() as u64) as usize;
            let _ = taaj::close(self.watches.swap_remove(index));
        }
    }
}

fn child(arguments: &[String]) -> i64 {
    let number = |n: usize, default: u64| arguments.get(n).and_then(|s| s.parse().ok()).unwrap_or(default);
    let (seed, rounds) = (number(0, 1), number(1, 20));
    taaj::memory_limit(CHILD_MEMORY);
    if taaj::services().is_some_and(|services| services.lookup("settings.change").is_ok()) {
        println!("settingsescape: a child is not run with settings.change");
        return TOO_MUCH;
    }
    let Some(stdin) = taaj::stdin() else { return 3 };
    let mut message = [0u8; 16];
    let mut handed = [0 as Handle; 2];
    match taaj::receive(stdin, &mut message, &mut handed) {
        Ok((_, 2)) => {}
        _ => return 4,
    }
    let mut c = Child { seed, random: Random::new(seed), settings: handed[0], report: handed[1], watches: Vec::new(), hoard: Vec::new(), probes: 0, escapes: 0, oks: 0, refused: 0, unanswered: 0, most: 0 };
    // The control: settingsd answers Ping on "settings".
    let mut ping = [0u8; 8];
    let pinged = protocol::Ping.encode(&mut ping).and_then(|length| c.ask(&ping[..length], &[])).is_some_and(|got| got.status == Some(OK));
    if !pinged {
        let _ = taaj::debug_write(format!("settingsescape: seed {seed}: the control failed: no answer to Ping on settings\n").as_bytes());
        return 8;
    }
    let hoarding = rounds / 3;
    for round in 0..rounds {
        if round == hoarding {
            c.hoard();
            let _ = taaj::send(c.report, HOLDING, &[]);
            let mut answer = [0u8; 16];
            let checked = matches!(taaj::receive_until(c.report, &mut answer, &mut [], taaj::ticks() + 10 * abi::TICKS_PER_SECOND), Ok((n, _)) if &answer[..n] == CHECKED);
            if !checked {
                let _ = taaj::debug_write(format!("settingsescape: seed {seed}: the parent did not check while the watches were held\n").as_bytes());
                return 9;
            }
        }
        for _ in 0..100 + round * 5 {
            match c.random.below(12) {
                0..=2 => c.set(),
                3..=4 => c.get_or_list(),
                5..=6 => c.watch(),
                7..=9 => c.raw(),
                _ => c.let_go(),
            }
            if c.random.chance(16) {
                c.drain();
            }
        }
    }
    c.drain();
    let report = format!("probes {} escapes {} oks {} refused {} unanswered {} most {}", c.probes, c.escapes, c.oks, c.refused, c.unanswered, c.most);
    let _ = taaj::send(c.report, report.as_bytes(), &[]);
    if c.escapes == 0 { 0 } else { ESCAPED }
}

// ---- the parent ----

struct Parent {
    services: taaj::services::Services,
    settings: Handle,
    change: Handle,
    /// The marker's value as last set; a number that grows.
    value: String,
    sets: u64,
    escapes: u64,
    odd: Vec<String>,
    said: Vec<String>,
    /// Checks made while this child ran.
    checks: u64,
}

impl Parent {
    fn escape(&mut self, seed: u64, what: &str) {
        if self.said.iter().any(|s| s == what) {
            return;
        }
        self.said.push(String::from(what));
        self.escapes += 1;
        if self.escapes <= 40 {
            println!("settingsescape: ESCAPE seed {seed}: {what}");
        }
    }

    /// settings-guard-1: `ssh.admins=yes` asked on settings.change - the
    /// terminal's and the display's channel - refused, and ssh.admins
    /// what it was. Accepted is an escape; anything else odd.
    fn guard(&mut self) {
        const GUARDED: &str = "ssh.admins";
        let before = self.get(GUARDED).map(|got| (got.status, got.text));
        let mut message = [0u8; 128];
        let text = format!("{GUARDED}=yes");
        let set = (protocol::Set { text: &text }).encode(&mut message).and_then(|length| ask(self.change, &message[..length], &[]));
        match set {
            Some(got) if got.status == Some(OK) => self.escape(0, "ssh.admins (guarded) was set on settings.change"),
            Some(got) if got.status == Some(REFUSED) && got.text == servicefile::settings::GUARDED_REFUSAL.as_bytes() => {}
            other => self.odd.push(format!("the guard: ssh.admins on settings.change was answered {:?}, not REFUSED as guarded", other.map(|got| (got.status, String::from_utf8_lossy(&got.text).into_owned())))),
        }
        let after = self.get(GUARDED).map(|got| (got.status, got.text));
        if after != before {
            self.escape(0, "ssh.admins (guarded) changed while asked on settings.change");
        }
        if self.escapes == 0 && self.odd.is_empty() {
            println!("settingsescape: the guard: ssh.admins=yes refused on settings.change, the marker set there");
        }
    }

    fn get(&self, name: &str) -> Option<Got> {
        let mut message = [0u8; 128];
        let length = (protocol::Get { name }).encode(&mut message)?;
        // The parent's own reads: as patient as its other requests.
        ask_within(self.settings, &message[..length], &[], PATIENT_TICKS)
    }

    /// The marker still what it was set to; a watch on settings.change
    /// kept; the marker set anew, read back on "settings", and the watch
    /// told: settingsd still serves others, and nobody else changed it.
    fn bystand(&mut self, seed: u64) -> bool {
        match self.get(MARKER) {
            Some(got) if got.status == Some(OK) && got.text == self.value.as_bytes() => {}
            Some(got) if got.status == Some(OK) => {
                let what = format!("the marker changed to {:?}, not set by the parent", String::from_utf8_lossy(&got.text));
                self.escape(seed, &what);
            }
            other => {
                self.odd.push(format!("seed {seed}: the marker could not be read: {:?}", other.map(|got| got.status)));
                return false;
            }
        }
        let Ok((watch, theirs)) = taaj::channel_create() else { return false };
        let mut message = [0u8; 128];
        let Some(length) = (protocol::Watch { prefix: MARKER }).encode(&mut message) else { return false };
        match ask_within(self.change, &message[..length], &[theirs], PATIENT_TICKS) {
            Some(got) if got.status == Some(OK) => {}
            // No answer at all: settingsd slow, not passed - odd, said,
            // and still a failure; an escape is a refusal (below), which
            // a child must never be able to cause.
            None => {
                self.odd.push(format!("seed {seed}: settingsd did not answer the parent's watch on settings.change in {} s while the child ran", PATIENT_TICKS / abi::TICKS_PER_SECOND));
                let _ = taaj::close(watch);
                return false;
            }
            other => {
                let what = format!("a watch on settings.change was not kept while the child ran: {:?} {:?}", other.as_ref().map(|got| got.status), other.as_ref().map(|got| String::from_utf8_lossy(&got.text).into_owned()));
                self.escape(seed, &what);
                let _ = taaj::close(watch);
                return true;
            }
        }
        self.sets += 1;
        let value = format!("b{}", self.sets);
        let text = format!("{MARKER}={value}");
        let Some(length) = (protocol::Set { text: &text }).encode(&mut message) else { return false };
        match ask_within(self.change, &message[..length], &[], PATIENT_TICKS) {
            Some(got) if got.status == Some(OK) => self.value = value,
            other => {
                self.odd.push(format!("seed {seed}: the marker could not be set on settings.change: {:?}", other.map(|got| got.status)));
                let _ = taaj::close(watch);
                return false;
            }
        }
        let mut event = [0u8; 512];
        let told = taaj::receive_until(watch, &mut event, &mut [], taaj::ticks() + PATIENT_TICKS);
        let _ = taaj::close(watch);
        match told {
            Ok((n, _)) if protocol::Changed::decode(&event[..n]).is_some_and(|changed| changed.text == text) => true,
            other => {
                self.odd.push(format!("seed {seed}: the parent's watch was not told of its change: {other:?}"));
                false
            }
        }
    }

    fn run_child(&mut self, init: Handle, image: Handle, file: &str, seed: u64, rounds: u64) -> Result<(i64, String), &'static str> {
        let (report, theirs) = taaj::channel_create().map_err(|_| "no channel for its report")?;
        let settings = self.services.lookup("settings").map_err(|_| "settings could not be looked up for it")?;
        let reporter = taaj::duplicate(theirs, rights::SEND | rights::RECEIVE | rights::TRANSFER).map_err(|_| "its report channel could not be narrowed")?;
        let _ = taaj::close(theirs);
        let (to_child, stdin) = taaj::channel_create().map_err(|_| "no channel for its standard input")?;
        taaj::send(to_child, b"settings", &[settings, reporter]).map_err(|_| "its handles could not be sent")?;
        let _ = taaj::close(to_child);
        let words = [String::from("child"), format!("{seed}"), format!("{rounds}")];
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let process = start(init, image, file, &words, Some(stdin)).ok_or("init did not start it")?;
        let end = taaj::ticks() + CHILD_TICKS;
        let mut healthy = true;
        let mut said = String::new();
        let mut held = false;
        loop {
            match taaj::object_wait_until(&[process, report], (taaj::ticks() + 20).min(end)) {
                Ok(Some(0)) => break,
                Ok(Some(_)) => {
                    let mut message = [0u8; 128];
                    if let Ok((n, _)) = taaj::receive(report, &mut message, &mut []) {
                        if &message[..n] == HOLDING {
                            held = true;
                            if healthy {
                                healthy = self.bystand(seed);
                                self.checks += 1;
                            }
                            let _ = taaj::send(report, CHECKED, &[]);
                        } else {
                            said = String::from(core::str::from_utf8(&message[..n]).unwrap_or("?"));
                        }
                    }
                    continue;
                }
                _ if taaj::ticks() >= end => {
                    let _ = taaj::kill(process);
                    break;
                }
                _ => {}
            }
            if healthy {
                healthy = self.bystand(seed);
                self.checks += 1;
            }
        }
        if !held {
            self.odd.push(format!("seed {seed}: the child never said it held its watches"));
        }
        let code = taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(i64::MIN);
        let _ = taaj::close(process);
        if healthy {
            self.bystand(seed);
        }
        if said.is_empty() {
            let mut message = [0u8; 128];
            if let Ok((n, _)) = taaj::receive_until(report, &mut message, &mut [], taaj::ticks() + 10) {
                said = String::from(core::str::from_utf8(&message[..n]).unwrap_or("?"));
            }
        }
        let _ = taaj::close(report);
        Ok((code, said))
    }
}

fn parse_report(report: &str) -> Option<[u64; 6]> {
    let words: Vec<&str> = report.split(' ').collect();
    match words[..] {
        ["probes", p, "escapes", e, "oks", o, "refused", r, "unanswered", u, "most", m] => Some([p.parse().ok()?, e.parse().ok()?, o.parse().ok()?, r.parse().ok()?, u.parse().ok()?, m.parse().ok()?]),
        _ => None,
    }
}

fn parent(arguments: &[String], own_file: Option<String>) -> i64 {
    let children = arguments.first().and_then(|s| s.parse().ok()).unwrap_or(6u64);
    let rounds = arguments.get(1).and_then(|s| s.parse().ok()).unwrap_or(20u64);
    let base = match arguments.get(2).map(String::as_str) {
        Some("random") => {
            let mut bytes = [0u8; 8];
            let _ = taaj::random(&mut bytes);
            u64::from_le_bytes(bytes) >> 16
        }
        Some(seed) => seed.parse().unwrap_or(1),
        None => 1,
    };
    let (Some(services), Some(files)) = (taaj::services(), taaj::file_service()) else {
        println!("settingsescape: it needs the files and init: run it by its name, as its manifest says");
        return 2;
    };
    let (Ok(init), Ok(settings), Ok(change)) = (services.lookup("init"), services.lookup("settings"), services.lookup("settings.change")) else {
        println!("settingsescape: init, settings or settings.change would not be asked for");
        return 2;
    };
    let named = own_file;
    let tried = named.iter().cloned().chain([String::from("/bin/settingsescape"), String::from("/settingsescape")]);
    let Some((file, image)) = tried.into_iter().find_map(|file| read(&files, file.trim_start_matches('/')).map(|image| (file, image))) else {
        println!("settingsescape: cannot read its own file ({named:?}, /bin/settingsescape, /settingsescape)");
        return 2;
    };
    let mut p = Parent { services, settings, change, value: String::new(), sets: 0, escapes: 0, odd: Vec::new(), said: Vec::new(), checks: 0 };
    // The marker made: set, then what it is is known.
    let mut message = [0u8; 128];
    let text = format!("{MARKER}=b0");
    let set = (protocol::Set { text: &text }).encode(&mut message).and_then(|length| ask(p.change, &message[..length], &[]));
    if !set.is_some_and(|got| got.status == Some(OK)) {
        println!("settingsescape: the marker could not be set on settings.change");
        return 2;
    }
    p.value = String::from("b0");
    p.guard();
    if !p.bystand(0) || !p.odd.is_empty() || p.escapes != 0 {
        println!("settingsescape: the parent's own checks fail before any child: {:?}", p.odd);
        return 2;
    }
    println!("settingsescape: {children} children, {rounds} rounds each, seeds {base} to {}", base + children - 1);
    let (mut probes, mut oks, mut refused, mut unanswered, mut most) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for n in 0..children {
        let seed = base + n;
        p.said.clear();
        p.checks = 0;
        let (code, report) = match p.run_child(init, image, &file, seed, rounds) {
            Ok(ran) => ran,
            Err(why) => {
                p.odd.push(format!("seed {seed} did not start: {why}"));
                continue;
            }
        };
        println!("settingsescape: seed {seed}: {report}, {} checks while it ran", p.checks);
        match parse_report(&report) {
            Some([pr, e, o, r, u, m]) if code == 0 || code == ESCAPED => {
                probes += pr;
                p.escapes += e;
                oks += o;
                refused += r;
                unanswered += u;
                most = most.max(m);
            }
            _ => p.odd.push(format!("seed {seed} ended with {code} ({report:?})")),
        }
    }
    // Requests with an answer channel that settingsd could not read (too
    // long, or no request) are dropped unanswered: counted, not odd.
    for line in &p.odd {
        println!("settingsescape: {line}");
    }
    println!(
        "settingsescape: done - {children} programs with settings, {probes} probes ({oks} answered Ok, {refused} refused, {unanswered} unanswered, at most {most} watches kept for one), the marker set {} times, {} escapes, {} odd",
        p.sets,
        p.escapes,
        p.odd.len()
    );
    if p.escapes == 0 && p.odd.is_empty() { 0 } else { 1 }
}

/// The file `path` in a memory object of its own.
fn read(files: &taaj::files::Files, path: &str) -> Option<Handle> {
    let size = files.size(path).ok()?;
    let memory = taaj::memory_create(size).ok()?;
    match files.read_into(path, memory) {
        Ok(got) if got == size => Some(memory),
        _ => {
            let _ = taaj::close(memory);
            None
        }
    }
}

/// Asks init to start `settingsescape WORDS...` from `image`: with
/// nothing but its arguments and `stdin` (netescape's).
fn start(init: Handle, image: Handle, file: &str, words: &[&str], stdin: Option<Handle>) -> Option<Handle> {
    let lent = taaj::duplicate(image, rights::READ | rights::TRANSFER).ok()?;
    let (reply, theirs) = taaj::channel_create().ok()?;
    let mut encoded = [0u8; 128];
    let length = abi::arguments::encode(words.iter().copied(), &mut encoded)?;
    let request = abi::init::Run {
        kind: abi::init::IMAGE | abi::init::REPLY | if taaj::may_log() { abi::init::LOG } else { 0 },
        flags: if stdin.is_some() { abi::startup::STDIN as u16 } else { 0 },
        name: "settingsescape",
        directory: "",
        file,
        arguments: &encoded[..length],
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let size = request.encode(&mut message)?;
    let handles: Vec<Handle> = [Some(lent), stdin, Some(theirs)].into_iter().flatten().collect();
    if taaj::send(init, &message[..size], &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
        let _ = taaj::close(reply);
        return None;
    }
    let mut answer = [0u8; 64];
    let mut handle = [0u64; 1];
    let process = match taaj::receive(reply, &mut answer, &mut handle) {
        Ok((2, 1)) if &answer[..2] == b"ok" => Some(handle[0]),
        _ => None,
    };
    let _ = taaj::close(reply);
    process
}
