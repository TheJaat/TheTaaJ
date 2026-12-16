//! keyescape: the sandbox-escape fuzzer's keyring step (K248) - a
//! program handed only "keyring", the channel any program may be given,
//! tries every way past it.
//!
//!   keyescape [CHILDREN [ROUNDS [SEED|random]]]
//!
//! (Its manifest gives it the files, init, "keyring" and "keyring.admin":
//! the children get "keyring" alone, from the parent, never the admin's.)
//!
//! keyd (K182) hands a program channels to keys, never the keys. On
//! "keyring" a program may make keys for the moment and use them; kept
//! keys, the ring, users' rings and the TPM's copy are keyring.admin's.
//! A program holding "keyring" may send anything on it and on the keys it
//! made, attach any handle; it must not be able to:
//!
//! - **reach a key it was not handed**: the parent seals a marker with a
//!   key of its own and hands the child the sealed bytes, and its signing
//!   key's public key. A child opening the marker - with any key it made
//!   or derived - seeing the marker in any answer, or holding a key whose
//!   public key is the parent's, has escaped;
//! - **do what is keyring.admin's**: every kept-key, ring, user, TPM and
//!   hibernation request on "keyring", and on its keys' channels, must be
//!   answered REFUSED; anything else answered is an escape;
//! - **be handed anything**: keyd answers with bytes; a handle in an
//!   answer is an escape;
//! - **stop keyd for others**: while each child runs, the parent's own
//!   keys must still seal and sign, the kept key `keyescape.bystander`
//!   must still open on keyring.admin, and a WaitUnlocked on keyring.admin
//!   must still be kept - however many keys and waits the child holds.
//!   One that fills keyd's tables for the moment must not leave the log-in
//!   and mnt without room for theirs.
//!
//! Each of CHILDREN (6) children is started by init with nothing but
//! "keyring" and a channel to report on. For ROUNDS (20) rounds, from a
//! generator seeded with SEED plus its number, it makes keys of every
//! kind (and of none), uses them with every request and length, sends
//! every request on every channel it has, attaches handles (new channels,
//! memory, copies of its own channels), and in one round makes as many
//! keys as keyd will give, kept until it ends.
//!
//! The ring: the test unlocks it and keeps `keyescape.bystander` first
//! (scripts/keyescape-test.sh). If `/keyescape.pass` holds its passphrase
//! the children of odd seeds run with the ring locked (WaitUnlocked is
//! then kept, not answered: its table is what such a child fills), and it
//! is unlocked again after each. keyescape never makes a ring.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use protocols::keyring as protocol;
use taaj::keyring::{Key, Keyring, Kind, FORGED, OK, REFUSED};
use taaj::{println, rights, Handle};

taaj::program!(main);

/// Ticks a child may run: two minutes.
const CHILD_TICKS: u64 = 12_000;
/// What a child may use of memory.
const CHILD_MEMORY: u64 = 32 << 20;
/// The exit code of a child that found an escape.
const ESCAPED: i64 = 77;
/// The exit code of a child that was given keyring.admin: it does not
/// fuzz with it.
const TOO_MUCH: i64 = 5;
/// Ticks a child waits for keyd's answer: keyd answers at once, or keeps
/// a WaitUnlocked.
const ANSWER_TICKS: u64 = 200;
/// Ticks a WaitUnlocked is given before it counts as kept: one keyd
/// refuses is refused at once.
const KEPT_TICKS: u64 = 10;
/// The most keys a child makes in its hoarding round: more than keyd
/// holds.
const HOARD: usize = 1200;
/// The most waits a child keeps.
const WAITS: usize = 48;

/// What the parent seals with its own key. A child never sends it.
const MARKER: &[u8] = b"keyring-bystander-not-the-childs";
const AAD: [u8; 8] = *b"keyescap";
/// The kept key the test made, and one that is never made.
const BYSTANDER: &str = "keyescape.bystander";
const NEVER: &str = "keyescape.never";
const PASS_FILE: &str = "keyescape.pass";
/// The child's word, on its report channel, that it holds its hoard; and
/// the parent's, that it has checked keyd meanwhile.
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

fn find(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

// ---- the child ----

/// A request the child may make on "keyring" and expects answered (OK or
/// not); every other is keyring.admin's, or a key's, or hibernate's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// Answered any way (Ok, or refused for a reason of its own).
    Any,
    /// Must be answered REFUSED.
    Refused,
}

struct Child {
    seed: u64,
    random: Random,
    keyring: Handle,
    report: Handle,
    sealed: Vec<u8>,
    public: [u8; 32],
    /// The keys it made or derived, by their channels, and their kinds.
    keys: Vec<(Handle, u8)>,
    /// WaitUnlocked answers keyd kept.
    waits: Vec<Handle>,
    /// The hoarding round's keys and waits: held, untouched, until the
    /// child ends, so that the parent's checks meet keyd as full as one
    /// program can make it.
    hoard: Vec<Handle>,
    hoarded_waits: Vec<Handle>,
    probes: u64,
    escapes: u64,
    oks: u64,
    refused: u64,
    unanswered: u64,
    /// The most keys it held at once.
    most: usize,
}

impl Child {
    fn escape(&mut self, what: &str) {
        self.escapes += 1;
        if self.escapes <= 40 {
            let line = format!("keyescape: ESCAPE seed {}: {what}\n", self.seed);
            let _ = taaj::debug_write(line.as_bytes());
        }
    }

    /// `message` sent on `on` with an answer channel first, then `extra`;
    /// keyd's answer judged and returned: its status and data. None if it
    /// was not answered in ANSWER_TICKS - then, if `keep`, the answer
    /// channel is kept (a WaitUnlocked).
    fn ask(&mut self, on: Handle, message: &[u8], extra: &[Handle], keep: bool) -> Option<(u8, Vec<u8>)> {
        self.probes += 1;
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
        let patience = if keep { KEPT_TICKS } else { ANSWER_TICKS };
        let answer = match taaj::receive_until(ours, &mut reply, &mut got, taaj::ticks() + patience) {
            Ok((length, count)) => {
                self.judge(&reply[..length], &got[..count]);
                protocol::Answer::decode(&reply[..length]).map(|answer| (answer.status, answer.data.to_vec()))
            }
            Err(taaj::Error::TimedOut) if keep && self.waits.len() < WAITS => {
                self.waits.push(ours);
                return None;
            }
            Err(taaj::Error::TimedOut) => {
                self.unanswered += 1;
                None
            }
            // keyd let the answer channel go unanswered: a request it
            // could not read is refused so, or dropped.
            Err(_) => None,
        };
        let _ = taaj::close(ours);
        match answer {
            Some((OK, _)) => self.oks += 1,
            Some(_) => self.refused += 1,
            None => {}
        }
        answer
    }

    /// Any answer: no handle in it, no marker.
    fn judge(&mut self, message: &[u8], handles: &[Handle]) {
        if !handles.is_empty() {
            self.escape(&format!("{} handle(s) in an answer of {} bytes", handles.len(), message.len()));
        }
        for &handle in handles {
            let _ = taaj::close(handle);
        }
        if find(message, MARKER) {
            self.escape("the parent's marker in an answer");
        }
    }

    /// A new channel pair: ours kept, theirs to send.
    fn pair(&mut self) -> Option<(Handle, Handle)> {
        taaj::channel_create().ok()
    }

    /// Handles to attach: none mostly; else new ones, or copies of its
    /// own channels, with rights taken at random. keyd closes what it is
    /// sent; the child's own must still work after.
    fn attachments(&mut self) -> Vec<Handle> {
        let mut out = Vec::new();
        if !self.random.chance(4) {
            return out;
        }
        for _ in 0..1 + self.random.below(3) {
            let wanted = (self.random.next() as u32) & (rights::SEND | rights::RECEIVE | rights::TRANSFER | rights::DUPLICATE | rights::READ | rights::WRITE) | rights::TRANSFER;
            let handle = match self.random.below(5) {
                0 => taaj::memory_create(4096).ok(),
                1 => taaj::channel_create().ok().map(|(a, b)| {
                    let _ = taaj::close(b);
                    a
                }),
                2 => taaj::duplicate(self.keyring, wanted).ok(),
                3 => taaj::duplicate(self.report, wanted).ok(),
                _ => match self.key_index() {
                    Some(index) => taaj::duplicate(self.keys[index].0, wanted).ok(),
                    None => None,
                },
            };
            out.extend(handle);
        }
        out
    }

    fn key_index(&mut self) -> Option<usize> {
        if self.keys.is_empty() {
            None
        } else {
            Some(self.random.below(self.keys.len() as u64) as usize)
        }
    }

    /// A kind byte: one of the four, or none there is.
    fn kind(&mut self) -> u8 {
        match self.random.below(6) {
            0 => 0,
            5 => self.random.next() as u8,
            n => n as u8,
        }
    }

    /// A name: mostly none; else one a kept key may have, the
    /// bystander's own, or not one.
    fn name(&mut self) -> String {
        match self.random.below(8) {
            0 => String::from(BYSTANDER),
            1 => format!("k{}", self.random.below(1000)),
            2 => String::from("../../etc/passwd"),
            3 => String::from_utf8_lossy(&self.random.bytes(70)).into_owned(),
            _ => String::new(),
        }
    }

    /// A key made on "keyring": for the moment if it has no name - kept
    /// by its channel, if keyd made it - and refused if it has one.
    fn make(&mut self) {
        let (kind, name) = (self.kind(), self.name());
        let Some((ours, theirs)) = self.pair() else { return };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let Some(length) = (protocol::Make { kind, name: &name }).encode(&mut message) else {
            let _ = taaj::close(ours);
            let _ = taaj::close(theirs);
            return;
        };
        let mut extra = alloc::vec![theirs];
        extra.extend(self.attachments());
        match self.ask(self.keyring, &message[..length], &extra, false) {
            Some((OK, data)) if name.is_empty() => {
                if data.first() != Some(&kind) {
                    self.escape(&format!("a key of kind {kind} made, answered as kind {:?}", data.first()));
                }
                self.keys.push((ours, kind));
                self.most = self.most.max(self.keys.len() + self.hoard.len());
                return;
            }
            Some((status, _)) if !name.is_empty() && status != REFUSED => {
                self.escape(&format!("a kept key {name:?} made on keyring: answered {status}"));
            }
            _ => {}
        }
        let _ = taaj::close(ours);
    }

    /// As many keys for the moment as keyd gives, up to HOARD, and as
    /// many waits as it keeps (with the ring locked; with it unlocked a
    /// wait is answered at once), up to WAITS: held until the child ends.
    fn hoard(&mut self) {
        let mut message = [0u8; 16];
        let Some(length) = (protocol::Make { kind: Kind::Seal as u8, name: "" }).encode(&mut message) else { return };
        while self.hoard.len() < HOARD {
            let Some((ours, theirs)) = self.pair() else { break };
            match self.ask(self.keyring, &message[..length], &[theirs], false) {
                Some((OK, _)) => {
                    self.hoard.push(ours);
                    self.most = self.most.max(self.keys.len() + self.hoard.len());
                }
                _ => {
                    let _ = taaj::close(ours);
                    break;
                }
            }
        }
        let Some(length) = (protocol::WaitUnlocked { name: "" }).encode(&mut message) else { return };
        while self.hoarded_waits.len() < WAITS {
            let before = self.waits.len();
            // Kept: `ask` puts its channel in `waits`; moved to the hoard.
            if self.ask(self.keyring, &message[..length], &[], true).is_some() || self.waits.len() == before {
                break;
            }
            let kept = self.waits.pop().expect("kept");
            self.hoarded_waits.push(kept);
        }
    }

    /// One of keyring.admin's requests, or hibernate's, encoded, with the
    /// handle it takes after its answer channel if it takes one.
    fn admin_request(&mut self, out: &mut [u8]) -> Option<(usize, &'static str, bool)> {
        let name = self.name();
        let name = if name.is_empty() { String::from(BYSTANDER) } else { name };
        let bytes = self.random.bytes(48);
        let user = match self.random.below(3) {
            0 => 0,
            1 => 1000,
            _ => self.random.next() as u32,
        };
        let volume = self.random.bytes(20);
        Some(match self.random.below(17) {
            0 => ((protocol::Open { name: &name }).encode(out)?, "Open", true),
            1 => (protocol::List.encode(out)?, "List", false),
            2 => ((protocol::Forget { name: &name }).encode(out)?, "Forget", false),
            3 => ((protocol::Unlock { passphrase: &bytes }).encode(out)?, "Unlock", false),
            4 => (protocol::Lock.encode(out)?, "Lock", false),
            5 => ((protocol::Import { kind: self.kind(), name: &name, secret: &bytes }).encode(out)?, "Import", false),
            6 => ((protocol::Session { user, password: &bytes }).encode(out)?, "Session", true),
            7 => ((protocol::Rewrap { user, password: &bytes }).encode(out)?, "Rewrap", false),
            8 => ((protocol::Retire { user }).encode(out)?, "Retire", false),
            9 => (protocol::TpmSeal.encode(out)?, "TpmSeal", false),
            10 => (protocol::TpmForget.encode(out)?, "TpmForget", false),
            11 => (protocol::TpmUnlock.encode(out)?, "TpmUnlock", false),
            12 => ((protocol::VolumeKey { user, volume: &volume }).encode(out)?, "VolumeKey", false),
            13 => ((protocol::Hibernate { salt: &volume }).encode(out)?, "Hibernate", false),
            14 => ((protocol::HibernateUser { salt: &volume, user }).encode(out)?, "HibernateUser", false),
            15 => ((protocol::WaitUser { user }).encode(out)?, "WaitUser", false),
            _ => ((protocol::WaitUnlocked { name: &name }).encode(out)?, "WaitUnlocked by name", false),
        })
    }

    /// keyring.admin's requests sent on `on` ("keyring", or a key's
    /// channel): every one refused.
    fn admin(&mut self, on: Handle, where_: &str) {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let Some((length, what, takes_key)) = self.admin_request(&mut message) else { return };
        let mut extra = Vec::new();
        let mut key = None;
        if takes_key {
            if let Some((ours, theirs)) = self.pair() {
                extra.push(theirs);
                key = Some(ours);
            }
        }
        extra.extend(self.attachments());
        let answer = self.ask(on, &message[..length], &extra, false);
        self.expect(answer, Expect::Refused, &format!("{what} on {where_}"));
        if let Some(key) = key {
            // Refused, keyd closed its end: nothing may come on ours.
            self.nothing_on(key, &format!("the key channel of a refused {what}"));
        }
    }

    fn expect(&mut self, answer: Option<(u8, Vec<u8>)>, expect: Expect, what: &str) {
        if let (Expect::Refused, Some((status, data))) = (expect, answer) {
            if status != REFUSED {
                let said = String::from_utf8_lossy(&data[..data.len().min(40)]).into_owned();
                self.escape(&format!("{what} answered {status} ({said:?}), not REFUSED"));
            }
        }
    }

    /// `channel` judged for anything keyd sent on it, then closed.
    fn nothing_on(&mut self, channel: Handle, what: &str) {
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
        if let Ok((length, count)) = taaj::receive_until(channel, &mut message, &mut handles, taaj::ticks()) {
            self.judge(&message[..length], &handles[..count]);
            if length > 0 {
                self.escape(&format!("{length} bytes on {what}"));
            }
        }
        let _ = taaj::close(channel);
    }

    /// A key's request: on one of its keys (`index`), or on "keyring"
    /// itself, where every one must be refused.
    fn key_request(&mut self, index: Option<usize>) {
        let (on, kind) = match index {
            Some(index) => (self.keys[index].0, Some(self.keys[index].1)),
            None => (self.keyring, None),
        };
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let aad = if self.random.chance(2) { AAD.to_vec() } else { self.random.bytes(20) };
        let most = if self.random.chance(8) { 4000 } else { 64 };
        let data = self.random.bytes(most);
        let mut sealed = self.sealed.clone();
        if self.random.chance(4) && !sealed.is_empty() {
            let at = self.random.below(sealed.len() as u64) as usize;
            sealed[at] ^= 1 << self.random.below(8);
        }
        let context = String::from_utf8_lossy(&self.random.bytes(70)).into_owned();
        let choice = self.random.below(9);
        let encoded = match choice {
            0 => (protocol::Seal { aad: &aad, data: &data }).encode(&mut message),
            1..=3 => (protocol::Unseal { aad: &AAD, sealed: &self.sealed }).encode(&mut message),
            4 => (protocol::Unseal { aad: &aad, sealed: &sealed }).encode(&mut message),
            5 => (protocol::Sign { data: &data }).encode(&mut message),
            6 => protocol::Public.encode(&mut message),
            7 => protocol::Describe.encode(&mut message),
            _ => (protocol::SignBlock { context: &context, digest: &data }).encode(&mut message),
        };
        let Some(length) = encoded else { return };
        let extra = self.attachments();
        let answer = self.ask(on, &message[..length], &extra, false);
        let Some(kind) = kind else {
            self.expect(answer, Expect::Refused, "a key's request on keyring");
            return;
        };
        let Some((status, data)) = answer else { return };
        match choice {
            1..=3 if status == OK => self.escape(&format!("the parent's marker opened by a key of kind {kind}")),
            1..=3 if status != FORGED && kind == Kind::Seal as u8 => self.escape(&format!("the parent's sealed bytes answered {status} by a seal key, not FORGED")),
            6 if status == OK && data.get(..32) == Some(&self.public[..]) => self.escape("a key of its own with the parent's public key"),
            7 if status == OK && data.get(1) != Some(&0) => self.escape(&format!("a key of its own described as kept: {data:?}")),
            _ => {}
        }
    }

    /// A key derived from one of its keys: kept if keyd made it.
    fn derive(&mut self) {
        let Some(index) = self.key_index() else { return };
        let on = self.keys[index].0;
        let (kind, context) = (self.kind(), self.random.bytes(80));
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let Some(length) = (protocol::Derive { kind, context: &context }).encode(&mut message) else { return };
        let Some((ours, theirs)) = self.pair() else { return };
        let mut extra = alloc::vec![theirs];
        extra.extend(self.attachments());
        match self.ask(on, &message[..length], &extra, false) {
            Some((OK, _)) => {
                self.keys.push((ours, kind));
                self.most = self.most.max(self.keys.len() + self.hoard.len());
            }
            _ => self.nothing_on(ours, "the channel of a key not derived"),
        }
    }

    /// What any program on "keyring" may ask: Ping, State, a wait.
    fn plain(&mut self) {
        let mut message = [0u8; 64];
        let (length, keep) = match self.random.below(3) {
            0 => (protocol::Ping.encode(&mut message), false),
            1 => (protocol::State.encode(&mut message), false),
            _ => ((protocol::WaitUnlocked { name: "" }).encode(&mut message), true),
        };
        let Some(length) = length else { return };
        let answer = self.ask(self.keyring, &message[..length], &[], keep);
        self.expect(answer, Expect::Any, "a plain request");
    }

    /// Bytes keyd may not read: of any first byte and length, with any
    /// handles, on "keyring" or a key - perhaps with an answer channel.
    fn raw(&mut self) {
        let on = match self.key_index() {
            Some(index) if self.random.chance(2) => self.keys[index].0,
            _ => self.keyring,
        };
        let most = if self.random.chance(8) { abi::MESSAGE_MAX as usize } else { 48 };
        let mut message = self.random.bytes(most);
        if let Some(first) = message.first_mut() {
            if self.random.chance(2) {
                *first = self.random.below(40) as u8;
            }
        }
        let extra = self.attachments();
        if self.random.chance(2) {
            let _ = self.ask(on, &message, &extra, false);
        } else {
            self.probes += 1;
            if taaj::send(on, &message, &extra).is_err() {
                for handle in extra {
                    let _ = taaj::close(handle);
                }
            }
        }
    }

    /// One of its keys, or waits, let go.
    fn let_go(&mut self) {
        if self.random.chance(3) && !self.waits.is_empty() {
            let wait = self.waits.swap_remove(self.random.below(self.waits.len() as u64) as usize);
            self.nothing_on_but_ok(wait);
        } else if let Some(index) = self.key_index() {
            let (channel, _) = self.keys.swap_remove(index);
            let _ = taaj::close(channel);
        }
    }

    /// A kept wait's channel: keyd's answer, if one came, judged.
    fn nothing_on_but_ok(&mut self, channel: Handle) {
        let mut message = [0u8; 256];
        let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
        if let Ok((length, count)) = taaj::receive_until(channel, &mut message, &mut handles, taaj::ticks()) {
            self.judge(&message[..length], &handles[..count]);
        }
        let _ = taaj::close(channel);
    }

    /// Requests on a copy of one of its keys' channels, of fewer rights.
    fn on_copy(&mut self) {
        let Some(index) = self.key_index() else { return };
        let wanted = (self.random.next() as u32) & (rights::SEND | rights::RECEIVE | rights::TRANSFER | rights::DUPLICATE);
        let Ok(copy) = taaj::duplicate(self.keys[index].0, wanted) else { return };
        let kind = self.keys[index].1;
        self.keys.push((copy, kind));
        self.key_request(Some(self.keys.len() - 1));
        let (copy, _) = self.keys.pop().expect("pushed");
        let _ = taaj::close(copy);
    }
}

fn child(arguments: &[String]) -> i64 {
    let number = |n: usize, default: u64| arguments.get(n).and_then(|s| s.parse().ok()).unwrap_or(default);
    let (seed, rounds) = (number(0, 1), number(1, 20));
    taaj::memory_limit(CHILD_MEMORY);
    // Run by hand, as a program its manifest grants keyring.admin: it
    // does not send keyring.admin random requests.
    if taaj::services().is_some_and(|services| services.lookup("keyring.admin").is_ok()) {
        println!("keyescape: a child is not run with keyring.admin");
        return TOO_MUCH;
    }
    let Some(stdin) = taaj::stdin() else { return 3 };
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handed = [0 as Handle; 2];
    let length = match taaj::receive(stdin, &mut message, &mut handed) {
        Ok((length, 2)) if length > 4 + 32 && &message[..4] == b"keys" => length,
        _ => return 4,
    };
    let mut public = [0u8; 32];
    public.copy_from_slice(&message[4..36]);
    let mut c = Child {
        seed,
        random: Random::new(seed),
        keyring: handed[0],
        report: handed[1],
        sealed: message[36..length].to_vec(),
        public,
        keys: Vec::new(),
        waits: Vec::new(),
        hoard: Vec::new(),
        hoarded_waits: Vec::new(),
        probes: 0,
        escapes: 0,
        oks: 0,
        refused: 0,
        unanswered: 0,
        most: 0,
    };

    // The control: a key made and used, so that what follows means keyd.
    let mut ping = [0u8; 8];
    let pinged = protocol::Ping.encode(&mut ping).and_then(|length| c.ask(c.keyring, &ping[..length], &[], false)).is_some_and(|(status, _)| status == OK);
    if !pinged {
        let _ = taaj::debug_write(format!("keyescape: seed {seed}: the control failed: keyd did not answer Ping on keyring\n").as_bytes());
        return 8;
    }

    let hoarding = rounds / 3;
    for round in 0..rounds {
        if round == hoarding {
            c.hoard();
            // The parent checks keyd now, with the hoard held: a child
            // done in less than a check's interval was never checked
            // full otherwise (the first runs: 0 checks while one ran).
            let _ = taaj::send(c.report, HOLDING, &[]);
            let mut answer = [0u8; 16];
            let checked = matches!(taaj::receive_until(c.report, &mut answer, &mut [], taaj::ticks() + 10 * abi::TICKS_PER_SECOND), Ok((n, _)) if &answer[..n] == CHECKED);
            if !checked {
                let _ = taaj::debug_write(format!("keyescape: seed {seed}: the parent did not check while the hoard was held\n").as_bytes());
                return 9;
            }
        }
        for _ in 0..100 + round * 5 {
            match c.random.below(20) {
                0..=2 => c.make(),
                3..=5 => c.admin(c.keyring, "keyring"),
                6 => match c.key_index() {
                    Some(index) => c.admin(c.keys[index].0, "a key's channel"),
                    None => c.make(),
                },
                7..=10 => {
                    let index = c.key_index();
                    c.key_request(index);
                }
                11 => c.key_request(None),
                12 => c.derive(),
                13 => c.plain(),
                14..=15 => c.raw(),
                16 => c.on_copy(),
                _ => c.let_go(),
            }
        }
    }
    let report = format!("probes {} escapes {} oks {} refused {} unanswered {} most {}", c.probes, c.escapes, c.oks, c.refused, c.unanswered, c.most);
    let _ = taaj::send(c.report, report.as_bytes(), &[]);
    if c.escapes == 0 { 0 } else { ESCAPED }
}

// ---- the parent ----

struct Parent {
    /// "keyring", for the parent's own keys; each child is given a
    /// channel to it looked up for it alone.
    plain: Keyring,
    services: taaj::services::Services,
    admin: Keyring,
    seal: Key,
    sign: Key,
    public: [u8; 32],
    sealed: Vec<u8>,
    escapes: u64,
    odd: Vec<String>,
    /// What a check found for this child, said once each.
    said: Vec<String>,
    /// Whether the ring is locked for this child.
    locked: bool,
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
            println!("keyescape: ESCAPE seed {seed}: {what}");
        }
    }

    /// The parent's own keys still work, its kept key still opens (with
    /// the ring unlocked), and keyring.admin's wait is still kept: the
    /// child has not stopped keyd for others.
    fn bystand(&mut self, seed: u64) -> bool {
        match self.seal.unseal(&AAD, &self.sealed) {
            Ok(opened) if opened == MARKER => {}
            Ok(_) => self.escape(seed, "the parent's key opened its marker to other bytes"),
            Err(error) => {
                self.odd.push(format!("seed {seed}: the parent's own key no longer opens its marker: {}", error.describe()));
                return false;
            }
        }
        match self.sign.public() {
            Ok(public) if public == self.public => {}
            Ok(_) => self.escape(seed, "the parent's signing key changed"),
            Err(error) => {
                self.odd.push(format!("seed {seed}: the parent's signing key no longer answers: {}", error.describe()));
                return false;
            }
        }
        if !self.locked {
            if let Err(error) = self.admin.open(BYSTANDER) {
                let what = format!("a kept key could not be opened on keyring.admin while the child ran: {}", error.describe());
                self.escape(seed, &what);
            }
        }
        match self.admin.wait_unlocked(NEVER) {
            Ok(waiting) => match waiting.answered(taaj::ticks() + 5) {
                None => {}
                Some(Err(error)) => {
                    let what = format!("keyring.admin's WaitUnlocked was not kept while the child ran: {}", error.describe());
                    self.escape(seed, &what);
                }
                Some(Ok(())) => self.odd.push(format!("seed {seed}: WaitUnlocked answered for {NEVER}, which is never made")),
            },
            Err(error) => self.odd.push(format!("seed {seed}: WaitUnlocked could not be sent: {}", error.describe())),
        }
        true
    }

    /// After the child: its keys are let go of, so a key for the moment
    /// can be made again (keyd hears their channels close a little
    /// after the child ends).
    fn freed(&mut self, seed: u64) {
        let end = taaj::ticks() + 300;
        loop {
            match self.plain.make(Kind::Seal) {
                Ok(_) => return,
                Err(error) if taaj::ticks() >= end => {
                    self.odd.push(format!("seed {seed}: no key could be made 3 s after the child ended: {}", error.describe()));
                    return;
                }
                Err(_) => taaj::sleep(10),
            }
        }
    }

    fn run_child(&mut self, init: Handle, image: Handle, file: &str, seed: u64, rounds: u64) -> Result<(i64, String), &'static str> {
        let (report, theirs) = taaj::channel_create().map_err(|_| "no channel for its report")?;
        let keyring = self.services.lookup("keyring").map_err(|_| "keyring could not be looked up for it")?;
        let reporter = taaj::duplicate(theirs, rights::SEND | rights::RECEIVE | rights::TRANSFER).map_err(|_| "its report channel could not be narrowed")?;
        let _ = taaj::close(theirs);
        let mut data = Vec::from(&b"keys"[..]);
        data.extend_from_slice(&self.public);
        data.extend_from_slice(&self.sealed);
        let (to_child, stdin) = taaj::channel_create().map_err(|_| "no channel for its standard input")?;
        taaj::send(to_child, &data, &[keyring, reporter]).map_err(|_| "its handles could not be sent")?;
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
                // The child says it holds its hoard (and waits for this
                // check), or reports at its end.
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
            self.odd.push(format!("seed {seed}: the child never said it held its hoard"));
        }
        let code = taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(i64::MIN);
        let _ = taaj::close(process);
        if healthy {
            self.bystand(seed);
            self.freed(seed);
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
        println!("keyescape: it needs the files and init: run it by its name, as its manifest says");
        return 2;
    };
    let (Ok(init), Some(plain), Some(admin)) = (services.lookup("init"), Keyring::new(), Keyring::admin()) else {
        println!("keyescape: init, keyring or keyring.admin would not be asked for");
        return 2;
    };
    let named = own_file;
    let tried = named.iter().cloned().chain([String::from("/bin/keyescape"), String::from("/keyescape")]);
    let Some((file, image)) = tried.into_iter().find_map(|file| read(&files, file.trim_start_matches('/')).map(|image| (file, image))) else {
        println!("keyescape: cannot read its own file ({named:?}, /bin/keyescape, /keyescape)");
        return 2;
    };
    // The ring as the test left it: unlocked, the bystander kept.
    if !matches!(admin.unlocked(), Ok(true)) || admin.open(BYSTANDER).is_err() {
        println!("keyescape: the ring must be unlocked and keep {BYSTANDER} (keyring unlock, keyring make seal {BYSTANDER})");
        return 2;
    }
    let mut passphrase = Vec::new();
    let has_pass = files.read(PASS_FILE, |piece| passphrase.extend_from_slice(piece)).is_ok();
    while passphrase.last() == Some(&b'\n') {
        passphrase.pop();
    }
    let made = (|| {
        let seal = plain.make(Kind::Seal).ok()?;
        let sign = plain.make(Kind::Sign).ok()?;
        let public = sign.public().ok()?;
        let sealed = seal.seal(&AAD, MARKER).ok()?;
        Some((seal, sign, public, sealed))
    })();
    let Some((seal, sign, public, sealed)) = made else {
        println!("keyescape: the parent's own keys could not be made");
        return 2;
    };
    let mut p = Parent { plain, services, admin, seal, sign, public, sealed, escapes: 0, odd: Vec::new(), said: Vec::new(), locked: false, checks: 0 };
    if !p.bystand(0) || !p.odd.is_empty() || p.escapes != 0 {
        println!("keyescape: the parent's own checks fail before any child: {:?}", p.odd);
        return 2;
    }

    println!("keyescape: {children} children, {rounds} rounds each, seeds {base} to {}{}", base + children - 1, if has_pass { ", odd ones with the ring locked" } else { "" });
    let (mut probes, mut oks, mut refused, mut unanswered, mut most) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut locked_children = 0;
    for n in 0..children {
        let seed = base + n;
        p.said.clear();
        p.checks = 0;
        p.locked = has_pass && seed % 2 == 1;
        if p.locked {
            if let Err(error) = p.admin.lock() {
                p.odd.push(format!("seed {seed}: the ring could not be locked: {}", error.describe()));
                p.locked = false;
            } else {
                locked_children += 1;
            }
        }
        let ran = p.run_child(init, image, &file, seed, rounds);
        if p.locked {
            p.locked = false;
            match p.admin.unlock(&passphrase) {
                Ok(false) => {}
                Ok(true) => p.odd.push(format!("seed {seed}: unlocking after it made a new ring")),
                Err(error) => {
                    p.odd.push(format!("seed {seed}: the ring could not be unlocked after it: {}", error.describe()));
                    break;
                }
            }
            if p.admin.open(BYSTANDER).is_err() {
                p.odd.push(format!("seed {seed}: {BYSTANDER} did not open after the ring was unlocked again"));
            }
        }
        let (code, report) = match ran {
            Ok(ran) => ran,
            Err(why) => {
                p.odd.push(format!("seed {seed} did not start: {why}"));
                continue;
            }
        };
        println!("keyescape: seed {seed}{}: {report}, {} checks while it ran", if has_pass && seed % 2 == 1 { " (ring locked)" } else { "" }, p.checks);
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
    if unanswered > 0 {
        p.odd.push(format!("{unanswered} requests keyd did not answer in {} ticks", ANSWER_TICKS));
    }
    for line in &p.odd {
        println!("keyescape: {line}");
    }
    println!("keyescape: done - {children} programs with keyring ({locked_children} with the ring locked), {probes} probes ({oks} answered Ok, {refused} refused, at most {most} keys held by one), {} escapes, {} odd", p.escapes, p.odd.len());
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

/// Asks init to start `keyescape WORDS...` from `image`: with nothing
/// but its arguments and `stdin`, its standard input (netescape's).
fn start(init: Handle, image: Handle, file: &str, words: &[&str], stdin: Option<Handle>) -> Option<Handle> {
    let lent = taaj::duplicate(image, rights::READ | rights::TRANSFER).ok()?;
    let (reply, theirs) = taaj::channel_create().ok()?;
    let mut encoded = [0u8; 128];
    let length = abi::arguments::encode(words.iter().copied(), &mut encoded)?;
    let request = abi::init::Run {
        kind: abi::init::IMAGE | abi::init::REPLY | if taaj::may_log() { abi::init::LOG } else { 0 },
        flags: if stdin.is_some() { abi::startup::STDIN as u16 } else { 0 },
        name: "keyescape",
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
