//! The services init starts, described in files (K143).
//!
//! init used to carry its services as tables in its own source: an
//! array of 71 handles numbered by hand, and for each service a list of
//! those numbers, a restart policy, a watchdog and a line or two of
//! conditions. A new service meant editing all of them, in a file
//! nobody else could read. Now each service is a file of its own,
//! `user/services/NAME.service`, and `init.conf` beside them says in
//! which order they start and which names no service file serves. The
//! files are built into init - init runs before there is any file
//! system to read them from - and read by it at boot, with this crate.
//!
//! A file is lines of words; `#` starts a comment.
//!
//! ```text
//! # The file service: the disk's files.
//! grant files.in receive
//! grant files.look.in receive
//! grant names send
//! uses disk
//! watch files.look.out files-access 400
//! priority watched
//! finish between-requests files.look.out
//! ```
//!
//! - `program NAME`: the program to run - the file's own name if there
//!   is no such line. `$disk` and `$card` are whichever drives the disk
//!   and the network card, which only init knows.
//! - `when FACT`, `unless FACT`: whether it runs at all. Every such line
//!   must hold. A fact is something init finds at boot (`FACTS`).
//!   `when FACT FACT...` holds if any of them does (net-usb-1: `when
//!   card usb`, a network card or a USB bus that may have an adapter).
//! - `grant HANDLE RIGHTS...`: one of init's handles, copied with those
//!   rights, in the order the program expects them. `names` is the
//!   service's own channel to the registry, made for it; `crashes` is
//!   a page init makes for it and keeps, the record of the requests it
//!   died serving (K148, `crashes`); `hold`, right after it, a channel
//!   to init on which it leaves its clients' channels, to take back when
//!   it is started again (K146).
//! - `uses NAME...`: the names in that channel's namespace.
//! - `serves NAME HANDLE RIGHTS...`: a name the registry hands out - a
//!   copy of the handle, with those rights.
//! - `watch HANDLE PING PATIENCE`: the watchdog asks the service on
//!   HANDLE, and stops it if no answer comes within PATIENCE ticks.
//! - `priority interactive` or `priority watched`: above programs.
//! - `restart N in SECONDS`: given up on after N ends in that time.
//! - `finish between-requests HANDLE`, `finish shut-down HANDLE`: what
//!   is done before it is stopped at shutdown (K149).
//! - `stop never`: left running at shutdown (the service that switches
//!   the power off).
//! - `stop after SECONDS`: when it is stopped, the time it has between
//!   SIGTERM and SIGKILL to save what it holds (stop-1); 0 to 30, 3 if
//!   not said. 0 is SIGKILL at once.
//! - `start when-asked`: not started at boot - it is "stopped" until
//!   someone with `init.services` asks (`service start NAME`), then
//!   supervised as any other (sshd-4: the machine's sshd, which lets
//!   people in from the network, runs only once an administrator says).
//!   An administrator may keep one on at boot (`service enable NAME`,
//!   sshd-boot-1): init lists it in `/etc/init/enabled` (`enabled`) and
//!   starts it at each boot until `service disable NAME`.
//! - `session`: a console session - the machine's shell, whose user
//!   ends it (`exit`, any code) and init starts it again. Those ends, and
//!   its stops, do not count against a start's grace (health::end_counts,
//!   j102-pkg-1); its faults and its watchdog's stops do, as any end of
//!   another required service does, whatever its code.
//! - `weight N`: its group's weight (K100, k100-weight-1), 1 to 10000,
//!   100 if not said - as Linux's `cpu.weight`. The services share the
//!   services' group of processes in proportion to their weights: a
//!   service of weight 200 gets twice what one of 100 gets while both
//!   are busy. Only between services: their group as a whole still gets
//!   one share against the sessions'.
//!
//! `grant`, `serves`, `watch` and `finish` may end with `if FACT` or
//! `unless FACT`: the line counts only then.
//!
//! A program's manifest (K105), `user/manifests/NAME.manifest`, is
//! read by the shell the same way: `uses NAME` for each name the program
//! is given, or `uses NAME from OTHER` for the registry's OTHER under
//! the program's NAME (`uses files from files.look`: the files, to read
//! only). A program without one is given nothing. `uses jit` (jit-1) lets
//! the program make code at run time; jit is never given under another
//! name, nor another name as jit; init neither (box-names-check-1). A
//! manifest that says `uses init` - its program may start a box, which
//! keeps its starter's `BOX_KEEPS` names as the starter holds them -
//! gives each of those names only as itself. `uses build-code` (k261-macros-2) lets the program load a library that is no signed
//! package's (rustc, its proc-macros). Since k261-cargo-2's second
//! review build-code is no name: the shell asks init to start such a
//! program with it (abi::init::CARRY_CODE), on `carried.build-code`'s
//! channel, and init hands it as a startup handle to the signed, dynamic
//! /bin/rustc alone - checked by init on the object it starts.
//! `carries build-code` (k261-cargo-1, cargo) gives `carried.build-code`
//! - init's channel to ask on, never build-code itself: libc's
//! posix_spawn asks there for a start of /bin/rustc, and init decides.
//! The shell has `carried.build-code` from init (its service file's
//! `uses`) and gives it as itself (k261-cargo-2: only init makes a
//! carried name). A carrier cannot load code itself, nor give anything
//! but /bin/rustc build-code; only a signed program's manifest says
//! `carries` all the same.
//!
//! - `instances KIND`: a file of places (K76 step 2): started once for
//!   each place init keeps for devices of KIND (`KINDS`; how many, the
//!   device table's `kind` line), as `NAME`, `NAME2`, `NAME3`... In its
//!   lines `$n` is the place's suffix - nothing for the first, then
//!   `2`, `3` - and `$.n` the same with a dot: `grant usb$n.device none`
//!   is `usb.device` for the first controller, `usb2.device` for the
//!   second. `expand` puts them in; `place KIND N` is what it leaves.
//! - `each KIND FROM LINE...`: LINE once for each place of KIND from
//!   FROM on, `$n` that place's: one channel per controller for a class
//!   driver, as many as the table drives.
//! - Facts for places: `usb` is the first controller, `usb2`, `usb3`
//!   ... the others (`is_fact`).
//!
//! `init.conf` has `start NAME` lines, in order (a name already started
//! is passed over: `usb` comes early when it drives the disk), and
//! `serves` lines for names init itself serves.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use abi::rights::{DEBUG, DUPLICATE, KILL, POWER, READ, RECEIVE, SEND, TRANSFER, WRITE};

pub mod audit;
pub mod backlog;
pub mod config;
pub mod alive;
pub mod crashes;
pub mod enabled;
pub mod health;
pub mod memory;
pub mod pressure;
pub mod quick;
pub mod settings;
pub mod stop;

#[cfg(test)]
mod tests;

/// What init finds at boot, that a file may depend on.
pub const FACTS: &[&str] = &[
    // A screen the firmware or a GPU made.
    "framebuffer",
    // A virtio console, where logd writes the log (K280).
    "vconsole",
    // That screen is QEMU's standard VGA, whose mode a driver can set
    // (K217).
    "bochs",
    // That screen is Intel's built-in graphics, generations 9-12, whose
    // mode a driver can set (k217-kms-1).
    "igfx",
    // The serial port is the terminal: no display, no window.
    "serial-terminal",
    // A terminal of some kind to show text on.
    "terminal",
    // A disk on a PCI bus or in memory.
    "disk",
    // A USB stick is the disk.
    "usb-disk",
    // A USB controller. A second, third ... is `usb2`, `usb3` - a
    // kind's place (`is_fact`, K76 step 2; `usb2` was a fact of its own
    // from K76's first two controllers).
    "usb",
    // A network card; `card2` a second (K57), as `usb2`.
    "card",
    // Virtio keyboards or pointers.
    "inputs",
    // An I2C controller a laptop's touchpad may be on: Intel's Serial IO
    // (i2c-hid-1, K220).
    "i2c",
    // A PS/2 keyboard (the PC).
    "ps2",
    // A way to switch the machine off.
    "power",
    // ... through ACPI: a PC's firmware, whose AML power runs
    // (platform-dev-1: the controllers only the AML describes).
    "acpi",
    // The kernel's log ring, for logd.
    "log",
    // The kernel's linker handle, for imaged (shlib-8).
    "linker",
    // The kernel's jit handle (jit-1): code made at run time.
    "jit",
    // The kernel's clean-pages handle (clean-pager-1), for the file
    // services: clean paged objects.
    "clean-pages",
    // The kernel's cpu-power handle, for cpupower (K157,
    // k157-cpu-power-1): the CPUs' idle and speed limits.
    "cpu-power",
    // The kernel's platform handle, for power (platform-dev-1): the
    // right to ask for a device only the firmware describes.
    "platform",
    // Memory for the screen's text, kept across a terminal's restart.
    "screen-text",
    // A recovery start (K133): the least that works.
    "recovery",
    // A TPM 2.0 the kernel found (ACPI's TPM2, the FIFO interface:
    // tpmd-1).
    "tpm",
    // The audio service runs: a sound card, or a USB controller for a
    // speaker (K237: volumed keeps its volume).
    "audio",
    // The kernel's command line says `wifisim` (k218-sim-1): the Wi-Fi
    // station with its simulated card and access point (wlan.service).
    // A test's word: no card's driver exists yet.
    "wifisim",
    // The kernel's command line says `btsim` (bt-sim-1): btsim, a
    // simulated Bluetooth radio with two LE keyboards, is btd's in
    // usbbt's place. A test's word: QEMU has no Bluetooth device.
    "btsim",
];

/// The kinds of device init keeps a place for each of (K76 step 2): a
/// file may be started once per place (`instances KIND`), or repeat a
/// line for each place (`each KIND FROM LINE`). How many places a kind
/// has is the device table's `kind` line (devices/drivers.table), which
/// init gives `expand` - not a number written here or in a file.
pub const KINDS: &[&str] = &["usb", "card"];

/// The most places of a kind a file is expanded for: the facts and names
/// `usb2` ... `usb9`. The device table's counts are below it (its check).
pub const PLACES_MAX: usize = 9;

/// A place's suffix, as its names and facts carry it (K76 step 2): none
/// for the first ("usb", "usb.hid.link"), its number from the second on
/// ("usb2", "usb2.hid.link") - the names the first two controllers and
/// cards had before there were places.
pub fn suffix(number: usize) -> alloc::string::String {
    if number <= 1 {
        alloc::string::String::new()
    } else {
        alloc::format!("{number}")
    }
}

/// Whether `word` is a fact: one of FACTS, or a kind's place from the
/// second on (`usb2`, `card3`): "there is a device in that place".
pub fn is_fact(word: &str) -> bool {
    FACTS.contains(&word) || place_fact(word).is_some()
}

/// The kind and place a fact like `usb3` names (from 2); None for any
/// other word - `usb` itself is a plain fact (the first place).
pub fn place_fact(word: &str) -> Option<(&str, usize)> {
    KINDS.iter().find_map(|&kind| {
        let number = word.strip_prefix(kind)?;
        let n: usize = number.parse().ok().filter(|n| (2..=PLACES_MAX).contains(n))?;
        // "usb02" is not "usb2": one spelling per place.
        (number == alloc::format!("{n}")).then_some((kind, n))
    })
}

/// A file's `instances KIND` line, if it has one: it is then started
/// once per place of KIND (K76 step 2).
pub fn instances(text: &str) -> Option<&str> {
    lines(text).find_map(|(_, words)| match words[..] {
        ["instances", kind] => Some(kind),
        _ => None,
    })
}

/// A file as init reads it for place `number` (from 1; 1 for a file
/// with no `instances` line), with `most` the number of places of each
/// kind (the device table's):
///
/// - `instances KIND` becomes `place KIND NUMBER`;
/// - in a file of places, `$n` in any word becomes the place's suffix
///   (`suffix`: "", "2", "3" ...) and `$.n` the same with a dot (".2"),
///   for names whose places are spelt so (`nic`, `nic.2`);
/// - `each KIND FROM LINE...` becomes LINE once for each place of KIND
///   from FROM on, `$n` and `$.n` that place's - a class driver's channel
///   to each USB controller: `each usb 2 grant usbhid.link$n send
///   receive` is `grant usbhid.link2 ...`, `grant usbhid.link3 ...` up to
///   the table's count. The handles keep the order of the lines.
///
/// Lines keep their numbers, except after an `each` line that gives
/// other than one line.
pub fn expand(text: &str, number: usize, most: impl Fn(&str) -> usize) -> Result<alloc::string::String, Error> {
    use alloc::string::String;
    let placed = instances(text).is_some();
    let put = |line: &str, n: usize| put_place(line, n);
    let mut out = String::new();
    for (index, line) in text.lines().enumerate() {
        let fail = |what| Error { line: index + 1, what };
        let code = line.split('#').next().unwrap_or("");
        let words: Vec<&str> = code.split_whitespace().collect();
        match words[..] {
            ["instances", kind] if KINDS.contains(&kind) => {
                if !(1..=most(kind).min(PLACES_MAX)).contains(&number) {
                    return Err(fail("a place the kind does not have"));
                }
                out.push_str(&alloc::format!("place {kind} {number}"));
            }
            ["instances", _] => return Err(fail("instances of a kind init keeps no places for (KINDS)")),
            // What `instances` becomes: written by hand, a plain file
            // would claim a place - another place's names - unasked.
            ["place", ..] => return Err(fail("place KIND NUMBER is expand's: a file of places says instances KIND")),
            ["instances", ..] => return Err(fail("instances KIND")),
            ["each", ..] if placed => return Err(fail("an each line in a file of places")),
            ["each", kind, from, _, ..] => {
                if !KINDS.contains(&kind) {
                    return Err(fail("each of a kind init keeps no places for (KINDS)"));
                }
                let from: usize = from.parse().ok().filter(|&n| n >= 1).ok_or(fail("each KIND FROM: FROM a place's number, from 1"))?;
                // The line itself: after `each KIND FROM` (its words may
                // be spaced any way; the line is read again as words).
                let rest = words[3..].join(" ");
                let mut first = true;
                for n in from..=most(kind).min(PLACES_MAX) {
                    if !first {
                        out.push('\n');
                    }
                    first = false;
                    out.push_str(&put(&rest, n));
                }
            }
            ["each", ..] => return Err(fail("each KIND FROM LINE...")),
            _ if placed => out.push_str(&put(line, number)),
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    Ok(out)
}

/// `line` with place `n`'s `$n` (its suffix) and `$.n` (the same with a
/// dot) put in - each only where it ends a name's part: followed by the
/// end, a dot, a space or another `$`, never by a letter, digit, `_` or
/// `-` (`$nic` is not `$n` and `ic`). One not put in is left as it was,
/// and `service` refuses it.
fn put_place(line: &str, n: usize) -> alloc::string::String {
    let mut out = alloc::string::String::new();
    let mut rest = line;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let (token, value) = if after.starts_with("$.n") {
            ("$.n", if n <= 1 { alloc::string::String::new() } else { alloc::format!(".{n}") })
        } else if after.starts_with("$n") {
            ("$n", suffix(n))
        } else {
            ("$", alloc::string::String::from("$"))
        };
        let ends = after[token.len()..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'));
        if token != "$" && ends {
            out.push_str(&value);
        } else {
            out.push_str(token);
        }
        rest = &after[token.len()..];
    }
    out.push_str(rest);
    out
}

/// A file's services (K76 step 2): its name and text as init reads them
/// (`expand`ed) - once for a plain file, once per place of its kind for
/// a file of places, named by the place (`usb`, `usb2`, ...). A kind
/// with no devices still has its places' services, which then do not
/// run (their `when` facts).
pub fn places(name: &str, text: &str, most: impl Fn(&str) -> usize) -> Result<Vec<(alloc::string::String, alloc::string::String)>, Error> {
    match instances(text) {
        Some(kind) => (1..=most(kind).min(PLACES_MAX))
            .map(|number| Ok((alloc::format!("{name}{}", suffix(number)), expand(text, number, &most)?)))
            .collect(),
        None => Ok(alloc::vec![(alloc::string::String::from(name), expand(text, 1, &most)?)]),
    }
}

/// Rights a copy can be passed on with: whoever holds it may give it
/// away.
pub const DELEGABLE: u32 = DUPLICATE | TRANSFER;

/// The most handles a program is started with.
pub const GRANTS_MAX: usize = abi::SPAWN_HANDLES_MAX as usize;

/// The most restarts a policy may count.
pub const RESTARTS_MAX: usize = 8;

/// A line that counts only if a fact holds (`if`) or does not (`unless`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Condition<'a> {
    pub fact: &'a str,
    pub holds: bool,
}

impl Condition<'_> {
    /// Whether the line counts, given what holds.
    pub fn met(&self, holds: impl Fn(&str) -> bool) -> bool {
        holds(self.fact) == self.holds
    }
}

/// Whether a line with `only` counts.
pub fn counts(only: Option<Condition<'_>>, holds: impl Fn(&str) -> bool) -> bool {
    only.is_none_or(|condition| condition.met(holds))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Grant<'a> {
    pub handle: &'a str,
    pub rights: u32,
    pub only: Option<Condition<'a>>,
}

/// What the watchdog asks: a request that changes nothing and is
/// answered at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ping {
    /// abi::PING, on a channel of its own.
    Ping,
    /// abi::block::INFO: "what disk is this?"
    BlockInfo,
    /// abi::nic::INFO: "what card is this?"
    NicInfo,
    /// abi::net::INFO: "who is this machine?"
    NetInfo,
    /// The file protocol's ACCESS: "what does this channel allow?"
    FilesAccess,
    /// The registry's LIST, on a namespace with nothing in it (K145):
    /// "what may I ask for?" - nothing, at once, and nothing logged.
    NamesList,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Watch<'a> {
    pub handle: &'a str,
    pub ping: Ping,
    /// Ticks an answer may take.
    pub patience: u64,
    pub only: Option<Condition<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Serve<'a> {
    pub name: &'a str,
    pub handle: &'a str,
    pub rights: u32,
    pub only: Option<Condition<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Priority {
    #[default]
    Default,
    /// The way from a key to the screen: before everything.
    Interactive,
    /// Watched services: before programs.
    Watched,
}

/// What is done before a service is stopped at shutdown (K149).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finish<'a> {
    /// Wait until it has answered a request: it is then between two,
    /// with nothing half done.
    BetweenRequests(&'a str),
    /// A disk's driver: block::SHUT_DOWN - the disk's cache written and
    /// the disk told the power is going.
    ShutDown(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FinishStep<'a> {
    pub finish: Finish<'a>,
    pub only: Option<Condition<'a>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Service<'a> {
    /// The file's name, without `.service`.
    pub name: &'a str,
    /// The program: `name`, another, or `$disk` / `$card`.
    pub program: &'a str,
    pub when: Vec<Condition<'a>>,
    /// `when` lines of more than one fact: each holds if any of its
    /// facts does.
    pub when_any: Vec<Vec<&'a str>>,
    pub grants: Vec<Grant<'a>>,
    pub uses: Vec<&'a str>,
    pub serves: Vec<Serve<'a>>,
    pub watches: Vec<Watch<'a>>,
    pub priority: Priority,
    /// Given up on after this many ends ...
    pub restarts: usize,
    /// ... in this many seconds.
    pub restart_window: u64,
    pub finish: Vec<FinishStep<'a>>,
    /// Left running at shutdown.
    pub stays: bool,
    /// Seconds between SIGTERM and SIGKILL when it is stopped (stop-1).
    pub stop_grace: u64,
    /// Started only when asked, never at boot (`start when-asked`).
    pub when_asked: bool,
    /// A console session (`session`, j102-pkg-1): its user ends it, so
    /// its ends are not a start failing.
    pub session: bool,
    /// Its `config-window` lines (K14, device-config-1): windows on PCI
    /// functions' configuration space, sent on `config.windows`.
    pub config_windows: Vec<config::Window<'a>>,
    /// Whether its heap may be swapped (K208's default, swap-default-1):
    /// given "swap" among its names - not among `uses`, which also
    /// orders restarts after a resume. `swap no REASON...` says why not.
    pub swap: bool,
    /// Its group's weight (`weight N`, k100-weight-1):
    /// abi::sched::WEIGHT_DEFAULT unless said.
    pub weight: u64,
    /// The place it is started for (K76 step 2): its kind and number
    /// (from 1), from a file of places as `expand` gave it.
    pub place: Option<(&'a str, usize)>,
}

/// `stop after`'s default: time to save a file or two, short enough that
/// a shutdown that waits on a service that ignores SIGTERM is not long.
pub const STOP_GRACE_DEFAULT: u64 = 3;
/// `stop after`'s most.
pub const STOP_GRACE_MAX: u64 = 30;

impl<'a> Service<'a> {
    /// Whether it runs, given what holds.
    pub fn runs(&self, holds: impl Fn(&str) -> bool) -> bool {
        self.when.iter().all(|condition| condition.met(&holds)) && self.when_any.iter().all(|facts| facts.iter().any(|fact| holds(fact)))
    }

    /// Its grants that count, given what holds: at most GRANTS_MAX.
    pub fn granted(&self, holds: impl Fn(&str) -> bool) -> impl Iterator<Item = &Grant<'a>> {
        self.grants.iter().filter(move |grant| counts(grant.only, &holds))
    }

    /// Its watch, if one counts.
    pub fn watch(&self, holds: impl Fn(&str) -> bool) -> Option<&Watch<'a>> {
        self.watches.iter().find(|watch| counts(watch.only, &holds))
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Init<'a> {
    /// The services, in the order they start: a name and when.
    pub start: Vec<(&'a str, Option<Condition<'a>>)>,
    /// Names init serves itself.
    pub serves: Vec<Serve<'a>>,
}

impl<'a> Init<'a> {
    /// The services to start, in order, given what holds: each once.
    pub fn order(&self, holds: impl Fn(&str) -> bool) -> Vec<&'a str> {
        let mut order: Vec<&'a str> = Vec::new();
        for &(name, only) in &self.start {
            if counts(only, &holds) && !order.contains(&name) {
                order.push(name);
            }
        }
        order
    }
}

/// What is wrong, and on which line (from 1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Error {
    pub line: usize,
    pub what: &'static str,
}

/// Splits a line's trailing `if FACT` / `unless FACT` off.
fn condition<'a>(words: &[&'a str]) -> Result<(usize, Option<Condition<'a>>), &'static str> {
    match words {
        [.., "if", fact] | [.., "unless", fact] => {
            if !is_fact(fact) {
                return Err("no such fact");
            }
            let holds = words[words.len() - 2] == "if";
            Ok((words.len() - 2, Some(Condition { fact, holds })))
        }
        [.., "if"] | [.., "unless"] => Err("a condition with no fact"),
        _ => Ok((words.len(), None)),
    }
}

fn rights(words: &[&str]) -> Result<u32, &'static str> {
    if words.is_empty() {
        return Err("no rights");
    }
    let mut all = 0;
    for &word in words {
        all |= match word {
            "none" => 0,
            "receive" => RECEIVE,
            "send" => SEND,
            "read" => READ,
            "write" => WRITE,
            "delegable" => DELEGABLE,
            // Reading what a handle reaches from inside: the system's
            // with it copies all of memory (K245's hibernation).
            "debug" => DEBUG,
            // The power hardware, on the system's handle: which idle
            // states the CPUs may enter (K157, idle-states-1) - the
            // power service's alone (yes: TheJat-WSL, mailbox 19).
            "power" => POWER,
            // Ending programs, on the system's handle: the memory
            // manager's alone (K86, memory-manager-1).
            "kill" => KILL,
            _ => return Err("no such right"),
        };
    }
    Ok(all)
}

fn number(word: &str) -> Result<u64, &'static str> {
    word.parse().map_err(|_| "not a number")
}

fn serve<'a>(words: &[&'a str]) -> Result<Serve<'a>, &'static str> {
    let (end, only) = condition(words)?;
    match &words[..end] {
        [_, name, handle, given @ ..] => Ok(Serve { name, handle, rights: rights(given)?, only }),
        _ => Err("serves NAME HANDLE RIGHTS..."),
    }
}

/// The words of each line that has any, with its number.
fn lines(text: &str) -> impl Iterator<Item = (usize, Vec<&str>)> {
    text.lines().enumerate().filter_map(|(n, line)| {
        let line = line.split('#').next().unwrap_or("");
        let words: Vec<&str> = line.split_whitespace().collect();
        (!words.is_empty()).then_some((n + 1, words))
    })
}

/// Reads `name.service`.
pub fn service<'a>(name: &'a str, text: &'a str) -> Result<Service<'a>, Error> {
    let mut service = Service {
        name,
        program: name,
        when: Vec::new(),
        when_any: Vec::new(),
        grants: Vec::new(),
        uses: Vec::new(),
        serves: Vec::new(),
        watches: Vec::new(),
        priority: Priority::Default,
        restarts: 5,
        restart_window: 30,
        finish: Vec::new(),
        stays: false,
        stop_grace: STOP_GRACE_DEFAULT,
        when_asked: false,
        session: false,
        config_windows: Vec::new(),
        swap: true,
        weight: abi::sched::WEIGHT_DEFAULT,
        place: None,
    };
    let mut program = false;
    let mut swap_said = false;
    for (line, words) in lines(text) {
        let fail = |what| Error { line, what };
        // `$n` is a place's, put in by `expand`: one left is a file read
        // without it, or a plain file that has no places.
        if words.iter().any(|word| word.contains("$n") || word.contains("$.n")) {
            return Err(fail("a place's $n here: a file of places read without servicefile::expand, or $n in a plain file"));
        }
        match words[0] {
            "place" => match words[..] {
                [_, kind, number] if KINDS.contains(&kind) && service.place.is_none() => match number.parse() {
                    Ok(number @ 1..=PLACES_MAX) => service.place = Some((kind, number)),
                    _ => return Err(fail("place KIND NUMBER: a number from 1 to PLACES_MAX")),
                },
                _ => return Err(fail("place KIND NUMBER, once, of a kind in KINDS")),
            },
            "instances" => return Err(fail("a file of places, read without servicefile::expand")),
            "each" => return Err(fail("an each line, read without servicefile::expand")),
            "program" => match words[..] {
                [_, given] if !program => {
                    service.program = given;
                    program = true;
                }
                [_, _] => return Err(fail("a second program")),
                _ => return Err(fail("program NAME")),
            },
            "when" | "unless" => match words[..] {
                [kind, fact] if is_fact(fact) => service.when.push(Condition { fact, holds: kind == "when" }),
                [_, _] => return Err(fail("no such fact")),
                ["when", _, _, ..] if words[1..].iter().all(|fact| is_fact(fact)) => service.when_any.push(words[1..].to_vec()),
                ["when", _, _, ..] => return Err(fail("no such fact")),
                _ => return Err(fail("when FACT..., or unless FACT")),
            },
            "grant" => {
                let (end, only) = condition(&words).map_err(fail)?;
                match &words[..end] {
                    [_, handle, given @ ..] => service.grants.push(Grant { handle, rights: rights(given).map_err(fail)?, only }),
                    _ => return Err(fail("grant HANDLE RIGHTS...")),
                }
            }
            // A carried name (k261-cargo-2) only as the shell holds one:
            // `carried.build-code`, meaning build-code, to give on as
            // itself. init's namespace is the only place one is made.
            "uses" if words[1..].iter().any(|name| name.starts_with(CARRIED_PREFIX) && *name != CARRIED_BUILD_CODE) => {
                return Err(fail("only build-code is carried: uses carried.build-code"))
            }
            "uses" if words.len() > 1 => service.uses.extend_from_slice(&words[1..]),
            "swap" => {
                no_swap(&words, &mut swap_said).map_err(fail)?;
                service.swap = false;
            }
            "uses" => return Err(fail("uses NAME...")),
            "serves" => service.serves.push(serve(&words).map_err(fail)?),
            "watch" => {
                let (end, only) = condition(&words).map_err(fail)?;
                let [_, handle, ping, patience] = words[..end] else { return Err(fail("watch HANDLE PING PATIENCE")) };
                let ping = match ping {
                    "ping" => Ping::Ping,
                    "block-info" => Ping::BlockInfo,
                    "nic-info" => Ping::NicInfo,
                    "net-info" => Ping::NetInfo,
                    "files-access" => Ping::FilesAccess,
                    "names-list" => Ping::NamesList,
                    _ => return Err(fail("no such ping")),
                };
                service.watches.push(Watch { handle, ping, patience: number(patience).map_err(fail)?, only });
            }
            "priority" => {
                service.priority = match words[..] {
                    [_, "interactive"] => Priority::Interactive,
                    [_, "watched"] => Priority::Watched,
                    _ => return Err(fail("priority interactive, or priority watched")),
                }
            }
            "restart" => {
                let [_, count, "in", seconds] = words[..] else { return Err(fail("restart N in SECONDS")) };
                let count = number(count).map_err(fail)? as usize;
                if count == 0 || count > RESTARTS_MAX {
                    return Err(fail("restarts: 1 to 8"));
                }
                service.restarts = count;
                service.restart_window = number(seconds).map_err(fail)?;
            }
            "finish" => {
                let (end, only) = condition(&words).map_err(fail)?;
                let finish = match words[..end] {
                    [_, "between-requests", handle] => Finish::BetweenRequests(handle),
                    [_, "shut-down", handle] => Finish::ShutDown(handle),
                    _ => return Err(fail("finish between-requests HANDLE, or finish shut-down HANDLE")),
                };
                service.finish.push(FinishStep { finish, only });
            }
            "config-window" => {
                let (end, only) = condition(&words).map_err(fail)?;
                if service.config_windows.len() == config::WINDOWS_MAX {
                    return Err(fail("at most 4 config-window lines"));
                }
                service.config_windows.push(config::window(&words[1..end], only).map_err(fail)?);
            }
            "stop" => match words[..] {
                [_, "never"] => service.stays = true,
                [_, "after", seconds] => {
                    let seconds = number(seconds).map_err(fail)?;
                    if seconds > STOP_GRACE_MAX {
                        return Err(fail("stop after: 0 to 30 seconds"));
                    }
                    service.stop_grace = seconds;
                }
                _ => return Err(fail("stop never, or stop after SECONDS")),
            },
            "weight" => {
                let [_, weight] = words[..] else { return Err(fail("weight N")) };
                service.weight = number(weight).map_err(fail)?;
                if !(abi::sched::WEIGHT_MIN..=abi::sched::WEIGHT_MAX).contains(&service.weight) {
                    return Err(fail("weight: 1 to 10000"));
                }
            }
            "start" => match words[..] {
                [_, "when-asked"] => service.when_asked = true,
                _ => return Err(fail("start when-asked")),
            },
            "session" => match words[..] {
                [_] => service.session = true,
                _ => return Err(fail("session, alone")),
            },
            _ => return Err(fail("not a line a service file has")),
        }
    }
    // Whatever holds, the grants must fit: at most GRANTS_MAX lines of
    // them (abi::SPAWN_HANDLES_MAX, 16 since K204).
    // One that stays running at shutdown and is never started at boot
    // would be stopped by nobody but asked for by someone: not a service
    // that makes sense.
    if service.stays && service.when_asked {
        return Err(Error { line: 0, what: "stop never and start when-asked" });
    }
    if service.grants.len() > GRANTS_MAX {
        return Err(Error { line: 0, what: "more than 16 grants" });
    }
    if !service.uses.is_empty() && !service.grants.iter().any(|grant| grant.handle == "names") {
        return Err(Error { line: 0, what: "uses names, but is not granted its names channel" });
    }
    // Windows reach a service only on `config.windows`: without it, init
    // would make them and keep them, never handed over (the review of
    // device-config-1).
    if !service.config_windows.is_empty() && !service.grants.iter().any(|grant| grant.handle == "config.windows") {
        return Err(Error { line: 0, what: "asks for config windows, but is not granted config.windows" });
    }
    Ok(service)
}

/// Reads `init.conf`.
pub fn init(text: &str) -> Result<Init<'_>, Error> {
    let mut init = Init { start: Vec::new(), serves: Vec::new() };
    for (line, words) in lines(text) {
        let fail = |what| Error { line, what };
        match words[0] {
            "start" => {
                let (end, only) = condition(&words).map_err(fail)?;
                match words[..end] {
                    [_, name] => init.start.push((name, only)),
                    _ => return Err(fail("start NAME")),
                }
            }
            "serves" => init.serves.push(serve(&words).map_err(fail)?),
            _ => return Err(fail("not a line init.conf has")),
        }
    }
    Ok(init)
}

/// A `swap no REASON...` line (swap-default-1): a heap that may not be
/// swapped says why, once.
fn no_swap(words: &[&str], said: &mut bool) -> Result<(), &'static str> {
    match words {
        ["swap", "no", _, ..] if !*said => {
            *said = true;
            Ok(())
        }
        ["swap", "no", _, ..] => Err("a second swap line"),
        _ => Err("swap no REASON..."),
    }
}

/// Reads a program's manifest (K105): the names it is given, each as
/// (the program's name for it, the registry's). A `swap no REASON...`
/// line is read here too (checked; what it means is `swaps`).
pub fn manifest(text: &str) -> Result<Vec<(&str, &str)>, Error> {
    let mut uses = Vec::new();
    let mut swap_said = false;
    let mut full_said = false;
    // The first line giving a name a box keeps from another service's.
    let mut renamed_kept = None;
    for (line, words) in lines(text) {
        match words[..] {
            // A carried name (k261-cargo-1) is said with `carries`, and
            // means only what it carries.
            ["uses", name] | ["uses", name, "from", _] | ["uses", _, "from", name] if name.starts_with(CARRIED_PREFIX) => {
                return Err(Error { line, what: "a carried name is said with carries: carries build-code" })
            }
            ["uses", name] => uses.push((name, name)),
            // The jit handle (jit-1) only under its own name: libc asks
            // for "jit", and a manifest says plainly that its program
            // may make code.
            ["uses", name, "from", other] if (name == JIT_NAME) != (other == JIT_NAME) => {
                return Err(Error { line, what: "jit is given only as itself: uses jit" })
            }
            // build-code (k261-macros-2) only under its own name: libc
            // asks for "build-code", and a manifest says plainly that
            // its program loads unsigned code.
            ["uses", name, "from", other] if (name == BUILD_CODE_NAME) != (other == BUILD_CODE_NAME) => {
                return Err(Error { line, what: "build-code is given only as itself: uses build-code" })
            }
            // init (box-names-check-1) only under its own name, as jit:
            // libc starts programs with "init", and a box keeps it.
            ["uses", name, "from", other] if (name == INIT_NAME) != (other == INIT_NAME) => {
                return Err(Error { line, what: "init is given only as itself: uses init" })
            }
            ["uses", name, "from", other] => {
                if name != other && BOX_KEEPS.contains(&name) && renamed_kept.is_none() {
                    renamed_kept = Some(line);
                }
                uses.push((name, other))
            }
            ["uses", ..] => return Err(Error { line, what: "uses NAME, or uses NAME from OTHER" }),
            // k261-cargo-1, the user's choice for cargo: build-code held
            // to hand on to the programs it starts that may have it (the
            // signed rustc, libc's posix_spawn decides), never used by
            // the carrier itself - its name for it is `carried.build-code`,
            // which the registry never answers a lookup of. Given as the
            // shell's own `carried.build-code` (k261-cargo-2: the
            // registry never makes a carried name from a plain one).
            ["carries", BUILD_CODE_NAME] => uses.push((CARRIED_BUILD_CODE, CARRIED_BUILD_CODE)),
            ["carries", ..] => return Err(Error { line, what: "only build-code is carried: carries build-code" }),
            ["swap", ..] => no_swap(&words, &mut swap_said).map_err(|what| Error { line, what })?,
            // k125-lock-1: its windows may cover the screen when it asks
            // (`fullscreen`, below) - once, and nothing after the word.
            ["fullscreen"] if !full_said => full_said = true,
            ["fullscreen"] => return Err(Error { line, what: "a second fullscreen line" }),
            ["fullscreen", ..] => return Err(Error { line, what: "fullscreen, alone" }),
            _ => return Err(Error { line, what: "not a line a manifest has" }),
        }
    }
    // Used or carried, not both; and said once.
    if uses.iter().filter(|&&(_, from)| from == BUILD_CODE_NAME || from == CARRIED_BUILD_CODE).count() > 1 {
        return Err(Error { line: 0, what: "build-code is used or carried, once" });
    }
    // A program that may start a box (it holds init) hands into it each
    // BOX_KEEPS name as it holds it: so it holds each only as itself.
    if let Some(line) = renamed_kept {
        if uses.iter().any(|&(given, _)| given == INIT_NAME) {
            return Err(Error { line, what: "with init, a name a box keeps is given only as itself" });
        }
    }
    Ok(uses)
}

/// Whether a program whose manifest is `text` is given "swap" for its
/// heap (swap-default-1): yes unless it says `swap no REASON...`. Given
/// by whoever starts it, beside the manifest's names - not one of them,
/// so a developer's signed list (devsign, K106) need not name it.
pub fn swaps(text: &str) -> bool {
    !lines(text).any(|(_, words)| words.first() == Some(&"swap"))
}

/// Whether a program whose manifest is `text` may make its windows
/// cover the whole screen when it asks (K125, k125-lock-1): its manifest
/// says `fullscreen`. Not a name: whoever starts it tells the display,
/// with the program's own door (`gui::protocol::PROGRAM`). Without it,
/// only the user's Super+F makes its window full screen.
pub fn fullscreen(text: &str) -> bool {
    lines(text).any(|(_, words)| words[..] == ["fullscreen"])
}

/// init's name: the channel a program starts programs on (libc's
/// posix_spawn), given only as itself (box-names-check-1).
pub const INIT_NAME: &str = "init";

/// The names a program in a tree of its own - a box, started with libc's
/// `addroot_np` - keeps of its starter's: libc's own list, `BOX_KEEPS` in
/// libc/src/spawn.rs (box-allowlist-1), which a test here reads to keep
/// the two the same. libc matches them as the starter holds them, not by
/// the service behind them: a starter given `uses net from net.admin`
/// would hand net.admin into a box as "net". So a manifest that gives
/// init gives each of these only as itself (`manifest`,
/// box-names-check-1). Without init a program starts nothing, so it may
/// be given `net` from `net.admin` (httpd, route, timesync...).
pub const BOX_KEEPS: [&str; 5] = ["init", "imaged", "swap", "net", "jit"];

/// The jit handle's name (jit-1): code made at run time - MEMORY_PROTECT's
/// read and run, which libc's mprotect and mmap ask with PROT_EXEC. A
/// program is given it only if its manifest says `uses jit`; whoever
/// starts it adds nothing (unlike "swap"), and under no other name.
pub const JIT_NAME: &str = "jit";

/// Whether a program whose manifest is `text` may make code at run time
/// (jit-1): it says `uses jit`. A manifest that cannot be read gives
/// nothing.
pub fn uses_jit(text: &str) -> bool {
    manifest(text).is_ok_and(|uses| uses.contains(&(JIT_NAME, JIT_NAME)))
}

/// The right to load unsigned code (k261-macros-2, the user's option A
/// for Rust proc-macros): imaged's "build-code" channel, the only one it
/// takes LoadFile on - a library that is no signed package's, handed
/// over as a file. A program's manifest says `uses build-code` to have
/// it; since k261-cargo-2's second review init alone hands it, as a
/// startup handle, to the signed, dynamic /bin/rustc - no namespace
/// holds it.
pub const BUILD_CODE_NAME: &str = "build-code";

/// Whether a program whose manifest is `text` may load unsigned code
/// (k261-macros-2): it says `uses build-code`. A manifest that cannot be
/// read gives nothing.
pub fn uses_build_code(text: &str) -> bool {
    manifest(text).is_ok_and(|uses| uses.contains(&(BUILD_CODE_NAME, BUILD_CODE_NAME)))
}

/// A carried name's prefix (k261-cargo-1): the registry's
/// (`registry::protocol::CARRIED_PREFIX`).
pub const CARRIED_PREFIX: &str = "carried.";

/// build-code as a carrier holds it (k261-cargo-1): `carries build-code`
/// - init's channel to ask on for build-code for /bin/rustc
/// (k261-cargo-2's second review), never build-code itself.
pub const CARRIED_BUILD_CODE: &str = "carried.build-code";

/// Whether a program whose manifest is `text` carries build-code to hand
/// on (k261-cargo-1): it says `carries build-code` (cargo). A manifest
/// that cannot be read gives nothing.
pub fn carries_build_code(text: &str) -> bool {
    manifest(text).is_ok_and(|uses| uses.contains(&(CARRIED_BUILD_CODE, CARRIED_BUILD_CODE)))
}

/// A manifest's names as the shell takes them (k261-cargo-2, second
/// review) - build-code meaning "asked of init", which checks again
/// itself: build-code only if a trusted key signed the program
/// (`signed` - not a disk with no key, where nothing is checked) and its
/// image is dynamic (`dynamic`: a static rustc loads no proc-macro, and
/// the libc.a it was linked with may predate the rule that withholds
/// build-code from what it starts); `carried.build-code` only if signed.
/// Every other name as it is. A developer who wants rustc's proc-macros
/// on their own disk trusts a key of their own (packages/trusted) and
/// signs /bin/rustc and /bin/cargo with it (`pkgtool sign-bin`).
pub fn code_checked<'a>(names: Vec<(&'a str, &'a str)>, signed: bool, dynamic: bool) -> Vec<(&'a str, &'a str)> {
    names
        .into_iter()
        .filter(|&(given, _)| match given {
            BUILD_CODE_NAME => signed && dynamic,
            CARRIED_BUILD_CODE => signed,
            _ => true,
        })
        .collect()
}

/// The name a heap that may be swapped is given (swap-default-1).
pub const SWAP_NAME: (&str, &str) = ("swap", "swap");

/// What a program started only to look is given for each registry name
/// its manifest asks for (desktop-basics-1 round 2b, the shell's
/// `Grant::UsualLooking`): the files, /tmp and /mnt to read, the
/// settings to read and watch, the display, the packages in use (which
/// nobody may change), its heap's swap. An allow-list: a name not here -
/// `disk`, `init`, `files.unlock`, anything added later - is not given
/// at all, so nothing that may change a thing passes through it.
pub const LOOKING: [(&str, &str); 11] = [
    ("files", "files.look"),
    ("files.look", "files.look"),
    ("tmp", "tmp.look"),
    ("tmp.look", "tmp.look"),
    ("mnt", "mnt.look"),
    ("mnt.look", "mnt.look"),
    ("settings.change", "settings"),
    ("settings", "settings"),
    ("windows", "windows"),
    ("packages", "packages"),
    SWAP_NAME,
];

/// What `wallpaper --check` - a decoder's run and nothing more - is given
/// of its manifest's names (round 2c, the shell's `Grant::Checking`): the
/// files, /tmp and /mnt, to read. No windows, settings, packages or swap:
/// a bug in the decoder can read what the person may, and do nothing
/// else.
pub const CHECKING: [(&str, &str); 6] = [
    ("files", "files.look"),
    ("files.look", "files.look"),
    ("tmp", "tmp.look"),
    ("tmp.look", "tmp.look"),
    ("mnt", "mnt.look"),
    ("mnt.look", "mnt.look"),
];

/// A manifest's names as `CHECKING` allows them (as `looking_only`).
pub fn checking_only(names: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    allowed(names, &CHECKING)
}

fn allowed(names: &[(&'static str, &'static str)], table: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    names.iter().filter_map(|&(given, from)| table.iter().find(|&&(asked, _)| asked == from).map(|&(_, look)| (given, look))).collect()
}

/// A manifest's names (each the program's name and the registry's it is
/// given from) as `LOOKING` allows them: the registry's name made its
/// read-only one, or the name left out.
pub fn looking_only(names: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    allowed(names, &LOOKING)
}
