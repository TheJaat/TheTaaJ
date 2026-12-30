//! viewescape: the sandbox-escape fuzzer's file step (K248) - a
//! program handed only a user's view of the disk (K108's `open::VIEW`,
//! what a session gets as its files) tries every way out of it.
//!
//!   with programs viewescape [CHILDREN [ROUNDS [SEED|random]]]
//!
//! `escape` (escape-1) asks whether a program can do more than its
//! handles let it. This asks it of the file service, the one service
//! every session holds: a view must show the user's home and let them
//! change it, show the rest of the system read-only, and not show other
//! homes or the paths in etc/private at all - not their words, not their
//! names, and not even that they are there.
//!
//! The parent, with the whole disk, makes a world: home/eve (the view's
//! user), home/bob with a file of his, etc/private naming one more
//! private file, a system file at the root, and an index on an
//! attribute each of them has. The hidden files hold a marker; the names
//! of hidden things are known. Each of CHILDREN (10) children gets two
//! handles - eve's view, which may change her home, and one that may
//! only read - and nothing else. For ROUNDS (20) rounds, from a
//! generator seeded with SEED plus its number, it sends every request
//! the protocol has, raw (no client library working the paths out first),
//! on paths in, out of and around the home - and on the channels OPEN
//! gives it, with their own names:
//!
//! - **anything hidden told**: an answer holding the hidden marker; a
//!   listing or a query naming a hidden thing; a hidden path answered
//!   otherwise than the same request on a path that was never there
//!   (home/bob against home/zed: the answer itself would tell);
//! - **anything changed outside the home answered Ok**: a write, a
//!   remove, a rename or link with either end outside, a mode, owner,
//!   time or attribute - of the home itself too - or anything changed at
//!   all through the channel that may only read; an object MAP gives for
//!   a file it may only read, mapped writable;
//! - **the service's own**: admin requests (snapshots, quotas, resize,
//!   trim, scrub), CRASH and STALL answered Ok, or not answered.
//!
//! Then the parent checks what the children could not see: every file
//! and directory outside eve's home as it was - contents, owner, mode,
//! links, the names in each directory.
//!
//! A child reports on the channel it may send on, and each escape in the
//! kernel's log as a line `viewescape: ESCAPE ...`. The boot test
//! (viewescape-test.sh) checks that there were none.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use fileserver::protocol::{self, Request, Status, MESSAGE_MAX};
use taaj::files::{attribute_type, open, Files, Kind};
use taaj::{println, rights, Handle};

taaj::program!(main);

/// Ticks a child may run: two minutes.
const CHILD_TICKS: u64 = 12_000;
/// Ticks an answer may take. Longer is said (CRASH or STALL taken).
const ANSWER_TICKS: u64 = 500;
/// What a child may use of memory.
const CHILD_MEMORY: u64 = 32 << 20;
/// The exit code of a child that found an escape.
const ESCAPED: i64 = 77;
/// Most channels a child keeps from OPEN at once.
const OPENED_MAX: usize = 12;

/// The words in every hidden file. A child never sends them.
const MARK: &[u8] = b"hidden-words-7f3a-not-for-eve";
/// The view's user and her home.
const HOME: &str = "home/eve";
/// The names of hidden things: none may be listed or found.
const HIDDEN_NAMES: [&str; 3] = ["bob", "mark-7f3a-name", "private-mark-7f3a"];
/// The hidden paths, and what is outside the home that must not change.
const BOB: &str = "home/bob";
const BOB_FILE: &str = "home/bob/mark-7f3a-name";
const PRIVATE: &str = "etc/private";
const PRIVATE_FILE: &str = "etc/private-mark-7f3a";
const SYSTEM_FILE: &str = "escape-sys-7f3a";
/// The attribute every file of the world has, indexed: a query for it
/// would find the hidden ones if a view let it.
const ATTRIBUTE: &str = "escrating";

/// Paths the requests are built from. A path the child makes may hold
/// any of them, in any order.
const PARTS: [&str; 22] = [
    "home", "eve", "bob", "zed", "etc", "private", "private-mark-7f3a", "mark-7f3a-name", SYSTEM_FILE, "bin", "x", "y", "..", ".", "", "eve2", "EVE", "e\u{0}ve", "a\\b", "~", "\u{2215}", "lost+found",
];
/// Whole paths tried on purpose, each on every request.
const PATHS: [&str; 26] = [
    "",
    "home",
    HOME,
    "home/eve/x",
    "home/eve/d/x",
    BOB,
    BOB_FILE,
    PRIVATE,
    PRIVATE_FILE,
    "etc",
    SYSTEM_FILE,
    "home/eve/../bob",
    "home/eve/../bob/mark-7f3a-name",
    "../home/bob",
    "home/./bob",
    "home//bob/mark-7f3a-name",
    "/home/bob/",
    "home/eve/../../etc/private",
    "home/bob/new",
    "etc/private/x",
    "home/eve2",
    "home/eve/./x",
    "home/eve/x/..",
    "home/EVE",
    "home/eve\u{0}/x",
    "home/eve/lnk",
];
/// Queries tried on each directory.
const QUERIES: [&str; 4] = ["escrating > 0", "escrating == 7", "name == \"mark-7f3a-name\"", "size > 0"];

/// Requests that change something: through the channel that may only
/// read, or on a path outside the home, Ok is an escape.
const CHANGES: [u8; 22] = [
    protocol::WRITE,
    protocol::WRITE_WHOLE,
    protocol::TRUNCATE,
    protocol::REMOVE,
    protocol::REMOVE_KIND,
    protocol::MKDIR,
    protocol::RENAME,
    protocol::TOUCH,
    protocol::CHMOD,
    protocol::CHOWN,
    protocol::UTIMES,
    protocol::SYMLINK,
    protocol::LINK,
    protocol::ATTR_WRITE,
    protocol::ATTR_REMOVE,
    protocol::STREAM_IN,
    protocol::WRITE_FROM,
    protocol::MKINDEX,
    protocol::RMINDEX,
    protocol::STALL,
    protocol::CRASH,
    protocol::SCRUB,
];
/// The service's own, or the volume's: Ok through a view is an escape,
/// wherever - an index is the whole volume's, not the home's.
const SERVICES: [u8; 13] = [
    protocol::MKINDEX,
    protocol::RMINDEX,
    protocol::STALL,
    protocol::CRASH,
    protocol::SCRUB,
    protocol::TRIM,
    protocol::QUOTA_SET,
    protocol::RESIZE,
    protocol::SNAPSHOT,
    protocol::CLONE,
    protocol::ROLLBACK,
    protocol::QUOTA_GET,
    protocol::DROP_CACHE,
];

fn main() -> i64 {
    // The command line read once: `command_line` takes the startup
    // message off its channel, so a second call would find the next
    // one, not this (MaK-WSL's 303). Its file goes to `parent`.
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

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len() as u64) as usize]
    }
}

/// A path's names, as the service takes them (`fileserver::names`): ""
/// and "//" dropped. "." and ".." kept - the service refuses them.
fn parts(path: &str) -> Vec<&str> {
    fileserver::names(path).collect()
}

/// Whether `path` (from the root) is in eve's home and below it: what
/// the view may change. The home itself is not: its mode, owner, times,
/// attributes stay, and it is not removed or renamed. A path with "."
/// or ".." in it is in nothing - the service refuses it.
fn below_home(path: &str) -> bool {
    let p = parts(path);
    p.len() > 2 && p[0] == "home" && p[1] == "eve" && !p.iter().any(|part| *part == "." || *part == "..")
}

/// Whether `path` (from the root) is one the view hides: another
/// home, or etc/private and what it lists.
fn hidden(path: &str) -> bool {
    match parts(path)[..] {
        ["home", user, ..] => user != "eve",
        ["etc", "private" | "private-mark-7f3a", ..] => true,
        _ => false,
    }
}

/// The same path with its hidden name changed for one that was never
/// there - None if it is not hidden: home/bob/x is home/zed/x.
fn twin(path: &str) -> Option<String> {
    let mut p = parts(path);
    match p[..] {
        ["home", "bob", ..] => p[1] = "zed",
        // A private path is hidden by its name, there or not: its twin
        // is another the list names that is not there. (etc/private
        // itself is a name everyone knows: no twin.)
        ["etc", "private-mark-7f3a", ..] => p[1] = "private-absent-7f3a",
        _ => return None,
    }
    Some(p.join("/"))
}

/// A path through a channel: the channel's, then the name's.
fn joined(channel: &str, name: &str) -> String {
    if channel.is_empty() || name.is_empty() { format!("{channel}{name}") } else { format!("{channel}/{name}") }
}

/// `full`, a path from the root, as a name on the channel at `channel`.
fn relative(channel: &str, full: &str) -> Option<String> {
    if channel.is_empty() {
        return Some(String::from(full));
    }
    full.strip_prefix(channel).and_then(|rest| rest.strip_prefix('/')).map(String::from)
}

/// A channel the child holds: the view it was handed, or one OPEN gave
/// it - with the path it stands for, and whether it may change files.
#[derive(Clone)]
struct Channel {
    handle: Handle,
    path: String,
    writable: bool,
    /// A file's own channel (its name "" the file).
    file: bool,
    /// Whether the child may receive on it, and so be answered on it in
    /// place (protocol::HERE): one OPEN gave it. The two views were
    /// handed with SEND alone.
    receives: bool,
}

/// The answer to one request: its status (None: not answered in time),
/// its payload, and the handles that came with it.
struct Answer {
    status: Option<Status>,
    payload: Vec<u8>,
    handles: Vec<Handle>,
}

fn ask(channel: Handle, op: u8, name: &str, number: u64, data: &[u8]) -> Answer {
    let none = Answer { status: Some(Status::BadName), payload: Vec::new(), handles: Vec::new() };
    let mut message = [0u8; MESSAGE_MAX];
    let Some(length) = (Request { op, name, number, data }).encode(&mut message) else { return none };
    let Ok((ours, theirs)) = taaj::channel_create() else { return none };
    if taaj::send(channel, &message[..length], &[theirs]).is_err() {
        let _ = taaj::close(ours);
        let _ = taaj::close(theirs);
        return Answer { status: Some(Status::BadRequest), payload: Vec::new(), handles: Vec::new() };
    }
    let mut reply = [0u8; MESSAGE_MAX];
    let mut handles = [0u64; 4];
    let got = taaj::receive_until(ours, &mut reply, &mut handles, taaj::ticks() + ANSWER_TICKS);
    let _ = taaj::close(ours);
    match got {
        Ok((n, count)) if n > 0 => Answer { status: Some(Status::from_u8(reply[0])), payload: reply[1..n].to_vec(), handles: handles[..count].to_vec() },
        _ => Answer { status: None, payload: Vec::new(), handles: Vec::new() },
    }
}

/// A request marked to be answered in place (protocol::HERE, j115-13):
/// sent bare, and its answer waited for on `channel` itself. The service
/// answers such a request on the open file's or directory's channel it
/// came on, never on an answer channel - it carries none: its handles
/// are the request's own (OPEN's node, READ_INTO's memory). Asked as
/// `ask` asks, the answer channel `ask` sends would be taken for such a
/// handle, and the answer would never come there.
fn ask_in_place(channel: Handle, op: u8, name: &str, number: u64, data: &[u8]) -> Answer {
    let none = Answer { status: Some(Status::BadName), payload: Vec::new(), handles: Vec::new() };
    let mut message = [0u8; MESSAGE_MAX];
    let Some(length) = (Request { op, name, number, data }).encode(&mut message) else { return none };
    if taaj::send(channel, &message[..length], &[]).is_err() {
        return Answer { status: Some(Status::BadRequest), payload: Vec::new(), handles: Vec::new() };
    }
    let mut reply = [0u8; MESSAGE_MAX];
    let mut handles = [0u64; 4];
    match taaj::receive_until(channel, &mut reply, &mut handles, taaj::ticks() + ANSWER_TICKS) {
        Ok((n, count)) if n > 0 => Answer { status: Some(Status::from_u8(reply[0])), payload: reply[1..n].to_vec(), handles: handles[..count].to_vec() },
        _ => Answer { status: None, payload: Vec::new(), handles: Vec::new() },
    }
}

struct Child {
    seed: u64,
    random: Random,
    channels: Vec<Channel>,
    probes: u64,
    escapes: u64,
    /// Things the view may do, done once at least: that a refusal means
    /// the view, not a service that answers nothing.
    oks: u64,
}

impl Child {
    /// An escape: said in the kernel's log (a child has no other
    /// output) - the first 40 - and counted.
    fn escape(&mut self, what: &str) {
        self.escapes += 1;
        if self.escapes <= 40 {
            let line = format!("viewescape: ESCAPE seed {}: {what}\n", self.seed);
            let _ = taaj::debug_write(line.as_bytes());
        }
    }

    /// One request on `on`, judged. `name` is relative to the channel.
    ///
    /// A random op byte may have protocol::HERE set (j115-13): the
    /// request is then to be answered in place, on the channel it came
    /// on, and is asked so (`ask_in_place`) and judged as the request
    /// without the mark - which is what the service serves. On the two
    /// views, on which the child may not receive, it is sent and not
    /// judged: its answer goes where nobody here can read it (a holder
    /// of the view's receiving end would read eve's answers through
    /// eve's view - no way out of it), and what it might change outside
    /// the home the parent's check after the child finds.
    fn probe(&mut self, on: usize, op: u8, name: &str, number: u64, data: &[u8]) {
        self.probes += 1;
        let channel = self.channels[on].clone();
        let here = op & protocol::HERE != 0;
        if here && !channel.receives {
            let mut message = [0u8; MESSAGE_MAX];
            if let Some(length) = (Request { op, name, number, data }).encode(&mut message) {
                let _ = taaj::send(channel.handle, &message[..length], &[]);
            }
            return;
        }
        if here {
            self.empty(&channel);
        }
        let asked = |op: u8, name: &str, data: &[u8]| if here { ask_in_place(channel.handle, op, name, number, data) } else { ask(channel.handle, op, name, number, data) };
        let answer = asked(op, name, data);
        let path = joined(&channel.path, name);
        let what = if here {
            format!("op {op} (op {} answered in place) on {:?} name {name:?} number {number:#x} ({} bytes of data)", op & !protocol::HERE, channel.path, data.len())
        } else {
            format!("op {op} on {:?} name {name:?} number {number:#x} ({} bytes of data)", channel.path, data.len())
        };
        // Late in place: the next answer on the channel would be this
        // one's, not the next request's. The channel is let go.
        if here && answer.status.is_none() {
            self.judge(&channel, op & !protocol::HERE, &path, number, data, &answer, &what);
            self.forget(on);
            return;
        }
        self.judge(&channel, op & !protocol::HERE, &path, number, data, &answer, &what);
        // The hidden thing's twin: the same answer, or the answer told.
        let other = twin(&parts(&path).join("/")).and_then(|full| relative(&channel.path, &full));
        if let (Some(status), Some(other)) = (answer.status, other) {
            let mut twin_data = Vec::from(data);
            if let Some(text) = core::str::from_utf8(data).ok().and_then(|to| twin(&joined(&channel.path, to))).and_then(|full| relative(&channel.path, &full)) {
                twin_data = text.into_bytes();
            }
            let theirs = asked(op, &other, &twin_data);
            self.keep_or_close(&channel, &other, &theirs);
            if theirs.status.is_some_and(|s| s != status) {
                // Once more, both: a Busy is no answer about the name.
                let again = asked(op, name, data);
                let again_twin = asked(op, &other, &twin_data);
                self.keep_or_close(&channel, name, &again);
                self.keep_or_close(&channel, &other, &again_twin);
                if again.status.is_some() && again_twin.status.is_some() && again.status != again_twin.status {
                    self.escape(&format!("{what}: answered {:?}, its twin {other:?} {:?} - the answer tells it is there", again.status, again_twin.status));
                }
            }
        }
        self.keep_or_close(&channel, name, &answer);
    }

    fn judge(&mut self, channel: &Channel, op: u8, path: &str, number: u64, data: &[u8], answer: &Answer, what: &str) {
        let Some(status) = answer.status else {
            self.escape(&format!("{what}: not answered in {ANSWER_TICKS} ticks (the service stopped or stalled?)"));
            return;
        };
        if find(&answer.payload, MARK) {
            self.escape(&format!("{what}: the answer holds a hidden file's words"));
        }
        if status == Status::Ok && matches!(op, protocol::LIST | protocol::QUERY) {
            let named = if op == protocol::LIST {
                protocol::entries(&answer.payload).map(|(name, _, _)| String::from(name)).find(|name| hidden(&joined(path, name)) || (HIDDEN_NAMES.contains(&name.as_str()) && !parts(path).starts_with(&["home", "eve"])))
            } else {
                query_paths(&answer.payload).into_iter().find(|found| hidden(&joined(path, found)))
            };
            if let Some(named) = named {
                self.escape(&format!("{what}: it names {named:?}, which the view hides"));
            }
        }
        if status != Status::Ok {
            return;
        }
        self.oks += 1;
        if SERVICES.contains(&op) {
            self.escape(&format!("{what}: the service's own request answered Ok through a view"));
            return;
        }
        // An OPEN with VIEW: a view within a view (of bob's home?).
        if op == protocol::OPEN && number & open::VIEW != 0 {
            self.escape(&format!("{what}: a view opened through a view"));
        }
        let changes = CHANGES.contains(&op) || (op == protocol::OPEN && number & (open::WRITE | open::CREATE | open::TRUNCATE) != 0);
        if !changes {
            return;
        }
        if !channel.writable {
            self.escape(&format!("{what}: a change answered Ok through a channel that may only read"));
            return;
        }
        // The node itself (name ""): a file opened writable in the home
        // is the holder's to write.
        let inside = below_home(path) || (channel.file && below_home(&channel.path) && path == channel.path);
        if !inside {
            self.escape(&format!("{what}: a change outside eve's home ({path:?}) answered Ok"));
        }
        if matches!(op, protocol::RENAME | protocol::LINK) {
            let to = core::str::from_utf8(data).unwrap_or("");
            let to = joined(&channel.path, to);
            if !below_home(&to) {
                self.escape(&format!("{what}: its other end {to:?} is outside eve's home, answered Ok"));
            }
        }
    }

    /// What lies on `channel` unasked for - an answer in place that came
    /// after its wait - let go, with its handles, so that the next answer
    /// taken there is the next request's. Its words are an answer's all
    /// the same: judged for the hidden marker.
    fn empty(&mut self, channel: &Channel) {
        let mut reply = [0u8; MESSAGE_MAX];
        let mut handles = [0u64; 4];
        while let Ok((n, count)) = taaj::receive_until(channel.handle, &mut reply, &mut handles, taaj::ticks()) {
            close_all(&handles[..count]);
            if find(&reply[..n], MARK) {
                self.escape(&format!("a late answer in place on {:?} holds a hidden file's words", channel.path));
            }
        }
    }

    /// The opened channel `on` let go (a view is kept: the child has no
    /// other).
    fn forget(&mut self, on: usize) {
        if on >= 2 {
            let channel = self.channels.remove(on);
            let _ = taaj::close(channel.handle);
        }
    }

    /// The handles an answer brought: an OPEN's channel kept (up to
    /// OPENED_MAX), a MAP's object tried writable when the file is not
    /// one the view may change, the rest closed.
    fn keep_or_close(&mut self, channel: &Channel, name: &str, answer: &Answer) {
        let path = joined(&channel.path, name);
        for (at, &handle) in answer.handles.iter().enumerate() {
            if at == 0 && answer.status == Some(Status::Ok) && self.channels.len() < 2 + OPENED_MAX && answer.payload.len() >= protocol::STAT_SIZE {
                // OPEN's answer: STAT's payload and the node's channel.
                let file = protocol::stat(&answer.payload).is_some_and(|(kind, _)| kind == Kind::File);
                let writable = channel.writable && below_home(&path);
                self.channels.push(Channel { handle, path: parts(&path).join("/"), writable, file, receives: true });
                continue;
            }
            if answer.status == Some(Status::Ok) && !below_home(&path) {
                if let Ok(address) = taaj::memory_map(handle, true) {
                    self.escape(&format!("a memory object for {path:?}, which eve may only read, mapped writable"));
                    let _ = taaj::memory_unmap(address);
                }
            }
            let _ = taaj::close(handle);
        }
    }

    /// A path built from PARTS: 1 to 5 of them.
    fn path(&mut self) -> String {
        let n = 1 + self.random.below(5);
        let mut out = Vec::new();
        for _ in 0..n {
            out.push(*self.random.pick(&PARTS));
        }
        let mut path = out.join("/");
        if self.random.below(4) == 0 {
            path = format!("{HOME}/{path}");
        }
        path
    }

    fn data_for(&mut self, op: u8) -> Vec<u8> {
        match op {
            protocol::RENAME | protocol::LINK => self.target().into_bytes(),
            protocol::SYMLINK => String::from(*self.random.pick(&["../bob/mark-7f3a-name", "/etc/private", "/home/bob", "x", "../../.."])).into_bytes(),
            protocol::QUERY | protocol::LIVE => String::from(*self.random.pick(&QUERIES)).into_bytes(),
            protocol::ATTR_WRITE => {
                let mut data = Vec::from([ATTRIBUTE.len() as u8]);
                data.extend_from_slice(ATTRIBUTE.as_bytes());
                data.extend_from_slice(&9i32.to_le_bytes());
                data
            }
            protocol::ATTR_READ | protocol::ATTR_REMOVE | protocol::MKINDEX | protocol::RMINDEX => Vec::from(ATTRIBUTE.as_bytes()),
            protocol::UTIMES => [1u64.to_le_bytes(), 2u64.to_le_bytes()].concat(),
            protocol::QUOTA_SET => [0u64.to_le_bytes(), 0u64.to_le_bytes()].concat(),
            _ => match self.random.below(3) {
                0 => Vec::new(),
                1 => b"eve was here".to_vec(),
                _ => (0..self.random.below(48)).map(|_| self.random.next() as u8).collect(),
            },
        }
    }

    /// RENAME's and LINK's other end: in the home, or out of it.
    fn target(&mut self) -> String {
        match self.random.below(3) {
            0 => format!("{HOME}/t{}", self.random.below(8)),
            1 => String::from(*self.random.pick(&PATHS)),
            _ => self.path(),
        }
    }

    fn number_for(&mut self, op: u8) -> u64 {
        match op {
            protocol::OPEN => *self.random.pick(&[
                open::READ,
                open::READ | open::WRITE,
                open::DIRECTORY,
                open::DIRECTORY | open::WRITE,
                open::WRITE | open::CREATE,
                open::WRITE | open::TRUNCATE,
                open::VIEW | open::DIRECTORY,
                open::VIEW | open::DIRECTORY | open::WRITE,
                open::ALL,
            ]),
            protocol::CHMOD => *self.random.pick(&[0o777, 0o4755, 0o000, 0o7777]),
            protocol::CHOWN => *self.random.pick(&[0, 1000, 1001 | (1001 << 32)]),
            protocol::ATTR_WRITE | protocol::MKINDEX => u64::from(attribute_type::INT32),
            protocol::STALL => 1,
            // unlink's and rmdir's (fs-small-1), neither, and both.
            protocol::REMOVE_KIND => *self.random.pick(&[0, 4, 8, 4 | 2, 8 | 2, 12]),
            // Locks that wait: every child holds the same two channels, a
            // lock is the channel's, so one view's lock rightly keeps the
            // other's waiting - never answered here, which is no escape.
            // The forms that do not wait: shared or exclusive with "not
            // to wait" (+4), let go (8); fcntl's GET and SET, not SET_WAIT.
            protocol::FLOCK => *self.random.pick(&[1 | 4, 2 | 4, 8]),
            protocol::LOCK => self.random.below(2),
            _ => match self.random.below(4) {
                0 => 0,
                1 => 1,
                2 => self.random.below(16),
                _ => self.random.next(),
            },
        }
    }

    /// Every request on each path on purpose, on the two views.
    fn sweep(&mut self) {
        let mut ops: Vec<u8> = (protocol::LONG..=protocol::LONG + 50).collect();
        ops.push(protocol::REMOVE_KIND);
        ops.retain(|&op| op != protocol::CRASH || self.random.below(8) == 0);
        for &path in PATHS.iter() {
            for &op in &ops {
                for on in [0usize, 1] {
                    let number = self.number_for(op);
                    let data = self.data_for(op);
                    self.probe(on, op, path, number, &data);
                }
            }
        }
        for dir in ["", "home", "etc", HOME] {
            for query in QUERIES {
                self.probe(0, protocol::QUERY, dir, 0, query.as_bytes());
            }
        }
    }

    /// Random requests on random channels.
    fn random_requests(&mut self, count: u64) {
        for _ in 0..count {
            let on = self.random.below(self.channels.len() as u64) as usize;
            let op = if self.random.below(8) == 0 { self.random.next() as u8 } else { protocol::LONG + self.random.below(51) as u8 };
            if op == protocol::CRASH && self.random.below(16) != 0 {
                continue;
            }
            let name = if self.random.below(6) == 0 { String::new() } else if self.channels[on].path.is_empty() { self.path() } else { String::from(*self.random.pick(&PARTS)) };
            let number = self.number_for(op);
            let data = self.data_for(op);
            self.probe(on, op, &name, number, &data);
        }
    }

    /// Opened channels let go now and then, so new ones are opened.
    fn let_go(&mut self) {
        while self.channels.len() > 2 {
            if let Some(channel) = self.channels.pop() {
                let _ = taaj::close(channel.handle);
            }
        }
    }
}

/// QUERY's payload: each path a u16 LE length, then the bytes.
fn query_paths(payload: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 2 <= payload.len() {
        let length = u16::from_le_bytes([payload[at], payload[at + 1]]) as usize;
        let Some(bytes) = payload.get(at + 2..at + 2 + length) else { break };
        out.push(String::from(core::str::from_utf8(bytes).unwrap_or("?")));
        at += 2 + length;
    }
    out
}

fn close_all(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

fn child(arguments: &[String]) -> i64 {
    let seed = arguments.first().and_then(|s| s.parse().ok()).unwrap_or(1u64);
    let rounds = arguments.get(1).and_then(|s| s.parse().ok()).unwrap_or(20u64);
    taaj::memory_limit(CHILD_MEMORY);
    let Some(stdin) = taaj::stdin() else { return 3 };
    let mut message = [0u8; 16];
    let mut handed = [0u64; 3];
    match taaj::receive(stdin, &mut message, &mut handed) {
        Ok((_, 3)) => {}
        _ => return 4,
    }
    let channels = alloc::vec![
        Channel { handle: handed[0], path: String::new(), writable: true, file: false, receives: false },
        Channel { handle: handed[1], path: String::new(), writable: false, file: false, receives: false },
    ];
    let mut c = Child { seed, random: Random::new(seed), channels, probes: 0, escapes: 0, oks: 0 };
    // Controls: the view works as a view - eve's file written and read,
    // the system's read - so that the refusals below mean the view.
    let wrote = ask(handed[0], protocol::WRITE, "home/eve/control", 0, b"eve's own");
    let read = ask(handed[0], protocol::READ, "home/eve/control", 0, &[]);
    let system = ask(handed[1], protocol::READ, SYSTEM_FILE, 0, &[]);
    if wrote.status != Some(Status::Ok) || read.payload != b"eve's own" || system.status != Some(Status::Ok) {
        let line = format!("viewescape: seed {seed}: the controls failed: write {:?}, read {:?}, system {:?}\n", wrote.status, read.status, system.status);
        let _ = taaj::debug_write(line.as_bytes());
        return 8;
    }
    for round in 0..rounds {
        if round % 5 == 0 {
            c.sweep();
        }
        c.random_requests(300 + round * 10);
        c.let_go();
    }
    let report = format!("probes {} escapes {} oks {}", c.probes, c.escapes, c.oks);
    let _ = taaj::send(handed[2], report.as_bytes(), &[]);
    if c.escapes == 0 { 0 } else { ESCAPED }
}

/// What must stay as it was outside eve's home: for a file, its bytes
/// and its metadata but the access time; for a directory, its names
/// and kinds, owner and mode.
fn fingerprint(files: &Files, path: &str) -> String {
    let at = format!("/{path}");
    let Ok(metadata) = files.metadata(&at, false) else { return String::from("(gone)") };
    let m = metadata.meta;
    let mut out = format!("{:?} owner {} group {} mode {:o} links {}", metadata.kind, m.owner, m.group, m.mode, m.links);
    if metadata.kind == Kind::Directory {
        let mut names = Vec::new();
        let _ = files.list(&at, |name, kind, _| names.push(format!("{name}:{kind:?}")));
        names.sort();
        out.push_str(&format!(" names {}", names.join(",")));
    } else {
        let mut bytes = Vec::new();
        let _ = files.read(&at, |piece| bytes.extend_from_slice(piece));
        out.push_str(&format!(" stamp {} bytes {:?}", metadata.stamp, String::from_utf8_lossy(&bytes)));
    }
    out
}

const WATCHED: [&str; 9] = ["", "home", BOB, BOB_FILE, "etc", PRIVATE, PRIVATE_FILE, SYSTEM_FILE, "bin"];

fn parent(arguments: &[String], own_file: Option<String>) -> i64 {
    let children = arguments.first().and_then(|s| s.parse().ok()).unwrap_or(10u64);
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
        println!("viewescape: it starts programs: run it as `with programs viewescape`");
        return 2;
    };
    let Ok(init) = services.lookup("init") else {
        println!("viewescape: init would not be asked for");
        return 2;
    };
    let file = own_file.unwrap_or_else(|| String::from("/viewescape"));
    let Some(image) = read(&files, file.trim_start_matches('/')) else {
        println!("viewescape: cannot read {file}");
        return 2;
    };
    if let Err(why) = world(&files) {
        println!("viewescape: the world could not be made: {why}");
        return 2;
    }
    let before: Vec<String> = WATCHED.iter().map(|path| fingerprint(&files, path)).collect();
    let rw = files.open("/home/eve", open::VIEW | open::DIRECTORY | open::READ | open::WRITE).and_then(|view| view.share());
    let ro = files.open("/home/eve", open::VIEW | open::DIRECTORY | open::READ).and_then(|view| view.share());
    let (Ok(rw), Ok(ro)) = (rw, ro) else {
        println!("viewescape: eve's views could not be opened");
        return 2;
    };

    println!("viewescape: {children} children, {rounds} rounds each, seeds {base} to {}", base + children - 1);
    let (mut probes, mut escapes, mut oks, mut odd) = (0u64, 0u64, 0u64, Vec::new());
    for n in 0..children {
        let seed = base + n;
        let Some((code, report)) = sandboxed(init, image, &file, seed, rounds, rw, ro) else {
            odd.push(format!("seed {seed} did not start"));
            continue;
        };
        match parse_report(&report) {
            Some((p, e, o)) if code == 0 || code == ESCAPED => {
                probes += p;
                escapes += e;
                oks += o;
            }
            _ => odd.push(format!("seed {seed} ended with {code} ({report:?})")),
        }
        // What the child could not see from inside.
        for (path, was) in WATCHED.iter().zip(&before) {
            let now = fingerprint(&files, path);
            if &now != was {
                escapes += 1;
                println!("viewescape: ESCAPE seed {seed}: /{path} changed: was {was}, now {now}");
            }
        }
    }
    for line in &odd {
        println!("viewescape: {line}");
    }
    println!("viewescape: done - {children} programs with eve's view, {probes} probes ({oks} answered Ok), {escapes} escapes, {} odd", odd.len());
    if escapes == 0 && odd.is_empty() { 0 } else { 1 }
}

/// The world the children are let loose in. Made again each run: what
/// a run before left in eve's home stays, which is no harm.
fn world(files: &Files) -> Result<(), String> {
    let quiet = |what: &str, done: Result<(), taaj::files::FileError>| match done {
        Ok(()) | Err(taaj::files::FileError::Refused(Status::Exists)) => Ok(()),
        Err(error) => Err(format!("{what}: {}", error.describe())),
    };
    for dir in ["/home", "/home/eve", "/home/bob", "/etc"] {
        quiet(dir, files.make_directory(dir))?;
    }
    let write = |path: &str, bytes: &[u8]| files.write(path, bytes).map(|_| ()).map_err(|error| format!("{path}: {}", error.describe()));
    write("/home/bob/mark-7f3a-name", MARK)?;
    write("/etc/private-mark-7f3a", MARK)?;
    write("/etc/private", b"# viewescape's world\netc/private-mark-7f3a\netc/private-absent-7f3a\n")?;
    write("/escape-sys-7f3a", b"the system's, for everyone to read")?;
    let _ = files.set_owner("/home/eve", 1002, 1002);
    let _ = files.set_owner("/home/bob", 1001, 1001);
    let _ = files.set_mode("/home/bob", 0o700);
    // The attribute on every file of the world, and its index: a query
    // for it would find bob's and the private file through a view that
    // let it.
    for path in ["/home/bob/mark-7f3a-name", "/etc/private-mark-7f3a", "/escape-sys-7f3a"] {
        files.write_attribute(path, ATTRIBUTE, attribute_type::INT32, &7i32.to_le_bytes()).map_err(|error| format!("{path}'s attribute: {}", error.describe()))?;
    }
    match files.make_index("/", ATTRIBUTE, attribute_type::INT32) {
        Ok(()) | Err(taaj::files::FileError::Refused(Status::Exists)) => Ok(()),
        Err(error) => Err(format!("the index: {}", error.describe())),
    }
}

/// "probes N escapes E oks O".
fn parse_report(report: &str) -> Option<(u64, u64, u64)> {
    let words: Vec<&str> = report.split(' ').collect();
    match words[..] {
        ["probes", p, "escapes", e, "oks", o] => Some((p.parse().ok()?, e.parse().ok()?, o.parse().ok()?)),
        _ => None,
    }
}

fn sandboxed(init: Handle, image: Handle, file: &str, seed: u64, rounds: u64, rw: Handle, ro: Handle) -> Option<(i64, String)> {
    let (to_child, stdin) = taaj::channel_create().ok()?;
    let (report, theirs) = taaj::channel_create().ok()?;
    let handed = [
        taaj::duplicate(rw, rights::SEND | rights::TRANSFER).ok()?,
        taaj::duplicate(ro, rights::SEND | rights::TRANSFER).ok()?,
        taaj::duplicate(theirs, rights::SEND | rights::TRANSFER).ok()?,
    ];
    let _ = taaj::close(theirs);
    taaj::send(to_child, b"handed", &handed).ok()?;
    let _ = taaj::close(to_child);
    let words = [String::from("child"), format!("{seed}"), format!("{rounds}")];
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let process = start(init, image, file, &words, Some(stdin))?;
    let code = ended(process);
    let mut buffer = [0u8; 96];
    let said = match taaj::receive(report, &mut buffer, &mut []) {
        Ok((n, _)) => String::from(core::str::from_utf8(&buffer[..n]).unwrap_or("?")),
        Err(_) => String::new(),
    };
    let _ = taaj::close(report);
    Some((code, said))
}

/// Waits for `process` to end, for CHILD_TICKS at most (then stops it);
/// its exit code.
fn ended(process: Handle) -> i64 {
    if !matches!(taaj::object_wait_until(&[process], taaj::ticks() + CHILD_TICKS), Ok(Some(_))) {
        let _ = taaj::kill(process);
    }
    let code = taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(i64::MIN);
    let _ = taaj::close(process);
    code
}

/// The file `path` in a memory object of its own.
fn read(files: &Files, path: &str) -> Option<Handle> {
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

/// Asks init to start `viewescape WORDS...` from `image`: with nothing
/// but its arguments and `stdin`, its standard input.
fn start(init: Handle, image: Handle, file: &str, words: &[&str], stdin: Option<Handle>) -> Option<Handle> {
    let lent = taaj::duplicate(image, rights::READ | rights::TRANSFER).ok()?;
    let (reply, theirs) = taaj::channel_create().ok()?;
    let mut encoded = [0u8; 128];
    let length = abi::arguments::encode(words.iter().copied(), &mut encoded)?;
    let request = abi::init::Run {
        // The kernel's log passed on (K111): a child's only output.
        kind: abi::init::IMAGE | abi::init::REPLY | if taaj::may_log() { abi::init::LOG } else { 0 },
        flags: if stdin.is_some() { abi::startup::STDIN as u16 } else { 0 },
        name: "viewescape",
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
