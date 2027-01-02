//! TheTaaJ's users (K108, users-3; `docs/design/users.md`).
//!
//! A user is what their session is given: a view of the disk (users-1)
//! and the names the registry gives it (users-2). This crate is what
//! `login` keeps and decides, with nothing of TheTaaJ's own in it, so the
//! host tests it:
//!
//!   - **the user list**, `/etc/users`: a line a user, `NAME:NUMBER:ROLE:HASH`
//!     - the name, the number their files are owned by (J76), `admin` or
//!     `user`, and the password's Argon2id hash in the PHC string format
//!     other systems write (`$argon2id$v=19$m=...,t=...,p=...$SALT$HASH`).
//!     A home is always `home/NAME`: not kept, so not changed by an edit;
//!   - **passwords**: Argon2id at 64 MiB and 3 passes for a new one
//!     (above OWASP's floor, 19 MiB and 2), each line keeping its own
//!     parameters, an older line written again at the next log-in;
//!   - **a wrong password** costs a wait that grows, per name - and an
//!     unknown name the same, and the same Argon2id work, so neither the
//!     answer nor its time says which names exist;
//!   - **whether a PC starts with a log-in**, failing closed: once a
//!     first user was made, a damaged or lost list never starts into a
//!     shell with everything.

#![no_std]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub use crypto::argon2::Params;

pub mod remote;

/// The user list, its previous version, and the mark that one was ever
/// made - paths from the root of the system disk. All three are in
/// `etc/private`: not there for a user's view.
pub const USERS: &str = "etc/users";
pub const OLD: &str = "etc/users.old";
pub const MADE: &str = "etc/users.made";
/// What `etc/private` must list for users (users-1's view hides it):
/// the lists, keyd's sealed keys, and the users' SSH key lists
/// (logind-1: a user is not shown who else may log in); and the lock
/// every change to the packages holds (appstore-1): a user who could
/// open it could hold a read lock on it, and every change would wait.
pub const PRIVATE: [&str; 6] = [USERS, OLD, MADE, "var/keys", remote::AUTHORIZED, PACKAGES_LOCK];
/// The packages' lock (`user/src/bin/common/pkgdisk.rs`'s `LOCK`).
pub const PACKAGES_LOCK: &str = "packages/lock";

/// The first user's number; numbers below are the system's.
pub const FIRST_NUMBER: u32 = 1000;
/// Most users in the list, and the longest name.
pub const USERS_MAX: usize = 1000;
pub const NAME_MAX: usize = 32;

/// Argon2id for a new password: 3 passes over 64 MiB, one lane.
pub const NEW_PARAMS: Params = Params { passes: 3, memory: 64 * 1024, lanes: 1 };
/// The most a line may ask for: a damaged or hostile list must not make
/// login ask a small machine for more memory than it has, or work for
/// minutes. More is a damaged line.
pub const MEMORY_MAX: u32 = 256 * 1024;
pub const PASSES_MAX: u32 = 16;
pub const LANES_MAX: u32 = 4;
/// A salt's bytes, and a hash's.
pub const SALT: usize = 16;
pub const HASH: usize = 32;

/// A password's Argon2id hash, with what made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hash {
    pub passes: u32,
    pub memory: u32,
    pub lanes: u32,
    pub salt: [u8; SALT],
    pub hash: [u8; HASH],
}

impl Hash {
    /// `password`'s hash, with `salt` (random, from the caller) and `params`.
    pub fn new(password: &[u8], salt: [u8; SALT], params: Params) -> Hash {
        Hash::try_new(password, salt, params).expect("parameters checked: at least 8 KiB a lane, a 16-byte salt")
    }

    /// As `new`, but None where Argon2id could not run - its memory not
    /// to be had (installer-gui-1: the installer says so and writes
    /// nothing, where `new` would end the program).
    pub fn try_new(password: &[u8], salt: [u8; SALT], params: Params) -> Option<Hash> {
        let mut hash = [0u8; HASH];
        crypto::argon2::argon2id(params, password, &salt, &[], &[], &mut hash).ok()?;
        Some(Hash { passes: params.passes, memory: params.memory, lanes: params.lanes, salt, hash })
    }

    pub fn params(&self) -> Params {
        Params { passes: self.passes, memory: self.memory, lanes: self.lanes }
    }

    /// Whether `password` is the one: Argon2id run again, and the two
    /// compared in constant time.
    pub fn check(&self, password: &[u8]) -> bool {
        let mut again = [0u8; HASH];
        if crypto::argon2::argon2id(self.params(), password, &self.salt, &[], &[], &mut again).is_err() {
            return false;
        }
        let same = crypto::ct::equal(&again, &self.hash);
        crypto::ct::wipe(&mut again);
        same
    }

    /// Whether it was made with less than a new password is: then the
    /// next log-in writes it again (TheJat-WSL's review, point 7).
    pub fn outdated(&self) -> bool {
        self.memory < NEW_PARAMS.memory || self.passes < NEW_PARAMS.passes
    }

    /// The PHC string: `$argon2id$v=19$m=M,t=T,p=P$SALT$HASH`, the salt
    /// and hash in base64 without padding.
    pub fn to_phc(&self) -> String {
        format!("$argon2id$v=19$m={},t={},p={}${}${}", self.memory, self.passes, self.lanes, base64(&self.salt), base64(&self.hash))
    }

    /// A PHC string read: None if it is not one this list keeps - another
    /// kind or version, parameters out of bounds, a salt or hash of
    /// another length.
    pub fn from_phc(text: &str) -> Option<Hash> {
        let mut parts = text.split('$');
        if parts.next() != Some("") || parts.next() != Some("argon2id") || parts.next() != Some("v=19") {
            return None;
        }
        let (mut memory, mut passes, mut lanes) = (None, None, None);
        for pair in parts.next()?.split(',') {
            let (key, value) = pair.split_once('=')?;
            let value = number(value)?;
            let slot = match key {
                "m" => &mut memory,
                "t" => &mut passes,
                "p" => &mut lanes,
                _ => return None,
            };
            if slot.replace(value).is_some() {
                return None;
            }
        }
        let (memory, passes, lanes) = (memory?, passes?, lanes?);
        if !(1..=PASSES_MAX).contains(&passes) || !(1..=LANES_MAX).contains(&lanes) || memory < 8 * lanes || memory > MEMORY_MAX {
            return None;
        }
        let salt = unbase64(parts.next()?)?.try_into().ok()?;
        let hash = unbase64(parts.next()?)?.try_into().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Hash { passes, memory, lanes, salt, hash })
    }
}

/// A decimal number, as written: digits only, no leading zero.
fn number(text: &str) -> Option<u32> {
    if text.is_empty() || (text.len() > 1 && text.starts_with('0')) || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64, standard alphabet, no padding (PHC's).
fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
        }
    }
    out
}

/// Its inverse: None for a character outside the alphabet, a length
/// base64 never has, or bits left over that are not zero (so each value
/// has one spelling).
fn unbase64(text: &str) -> Option<Vec<u8>> {
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::new();
    for chunk in text.as_bytes().chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= (ALPHABET.iter().position(|&a| a == c)? as u32) << (18 - 6 * i);
        }
        let bytes = chunk.len() - 1;
        for i in 0..bytes {
            out.push((n >> (16 - 8 * i)) as u8);
        }
        if n & ((1 << (24 - 8 * bytes)) - 1) != 0 {
            return None;
        }
    }
    Some(out)
}

/// One user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub number: u32,
    pub admin: bool,
    pub hash: Hash,
}

impl User {
    /// Their home, from the root: always `home/NAME`.
    pub fn home(&self) -> String {
        format!("home/{}", self.name)
    }
}

/// Whether `name` may be a user's: 1 to 32 bytes, a lower-case letter or
/// `_` first, then those, digits and `-` - so it is a file's name too,
/// and the same name in any case is the same user.
pub fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'_')) && name.len() <= NAME_MAX && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

/// Why a list is not one: its line (counted from 1), or what is wrong
/// with it as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Damaged {
    /// A line that is not a user.
    Line(usize),
    /// A line whose name or number an earlier line has.
    Again(usize),
    /// No users, or no administrator: nobody could ever change it again.
    NoAdmin,
    /// More than USERS_MAX.
    TooMany,
}

/// The list in `text`: every line a user, `#` a comment, blank lines
/// nothing. Anything else is damage, not a line passed over - a list
/// that might be missing a user, or an administrator, is not used.
pub fn parse(text: &str) -> Result<Vec<User>, Damaged> {
    let mut users: Vec<User> = Vec::new();
    for (at, line) in text.lines().enumerate().map(|(at, line)| (at + 1, line)) {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split(':').collect();
        let user = match fields[..] {
            [name, number_text, role, phc] if valid_name(name) => {
                let number = number(number_text).filter(|&n| n >= FIRST_NUMBER).ok_or(Damaged::Line(at))?;
                let admin = match role {
                    "admin" => true,
                    "user" => false,
                    _ => return Err(Damaged::Line(at)),
                };
                let hash = Hash::from_phc(phc).ok_or(Damaged::Line(at))?;
                User { name: String::from(name), number, admin, hash }
            }
            _ => return Err(Damaged::Line(at)),
        };
        if users.iter().any(|other| other.name == user.name || other.number == user.number) {
            return Err(Damaged::Again(at));
        }
        if users.len() == USERS_MAX {
            return Err(Damaged::TooMany);
        }
        users.push(user);
    }
    if !users.iter().any(|user| user.admin) {
        return Err(Damaged::NoAdmin);
    }
    Ok(users)
}

/// The list as `parse` reads it.
pub fn format(users: &[User]) -> String {
    let mut text = String::from("# TheTaaJ's users (K108): NAME:NUMBER:ROLE:HASH. Written by login; edit with useradd, userdel and passwd.\n");
    for user in users {
        text.push_str(&format!("{}:{}:{}:{}\n", user.name, user.number, if user.admin { "admin" } else { "user" }, user.hash.to_phc()));
    }
    text
}

/// Why a user was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddError {
    BadName,
    Exists,
    /// A password of no bytes.
    NoPassword,
    Full,
}

/// A new user, at the end of `users`: the first one is an administrator
/// whatever was asked (the user's decision, 2026-12-15). Their number is
/// one past the highest, from FIRST_NUMBER.
pub fn add<'a>(users: &'a mut Vec<User>, name: &str, password: &[u8], admin: bool, salt: [u8; SALT], params: Params) -> Result<&'a User, AddError> {
    if !valid_name(name) {
        return Err(AddError::BadName);
    }
    if users.iter().any(|user| user.name == name) {
        return Err(AddError::Exists);
    }
    if password.is_empty() {
        return Err(AddError::NoPassword);
    }
    let number = users.iter().map(|user| user.number + 1).max().unwrap_or(FIRST_NUMBER);
    if users.len() >= USERS_MAX || number == u32::MAX {
        return Err(AddError::Full);
    }
    let admin = admin || users.is_empty();
    users.push(User { name: String::from(name), number, admin, hash: Hash::new(password, salt, params) });
    Ok(users.last().expect("just pushed"))
}

/// Why a user was not removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveError {
    NotFound,
    /// The last administrator: nobody could add one again.
    LastAdmin,
}

/// `name` taken out of the list. Their home is not removed here: what is
/// in it is for an administrator to decide.
pub fn remove(users: &mut Vec<User>, name: &str) -> Result<User, RemoveError> {
    let at = users.iter().position(|user| user.name == name).ok_or(RemoveError::NotFound)?;
    if users[at].admin && users.iter().filter(|user| user.admin).count() == 1 {
        return Err(RemoveError::LastAdmin);
    }
    Ok(users.remove(at))
}

/// `name`'s password made `password` (`passwd`; and a log-in on an
/// outdated hash, with the same password). False if there is no such
/// user, or the password is empty.
pub fn set_password(users: &mut [User], name: &str, password: &[u8], salt: [u8; SALT], params: Params) -> bool {
    match users.iter_mut().find(|user| user.name == name) {
        Some(user) if !password.is_empty() => {
            user.hash = Hash::new(password, salt, params);
            true
        }
        _ => false,
    }
}

/// What reading a file came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Missing,
    /// There, but not read: the disk failed, or it is not text.
    Unreadable,
    Text(String),
}

/// How the PC starts (TheJat-WSL's review, point 4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// No user was ever made: as before users, the shell with everything
    /// (the user's decision, 2026-12-15).
    Open,
    /// A log-in, with these users; `from_old` if the list was damaged or
    /// lost and its previous version is used - said on the screen.
    Login { users: Vec<User>, from_old: bool },
    /// A first user was made, and no list can be used: no log-in can be
    /// checked and none is skipped. Login says so and how to recover.
    Damaged,
}

/// The start, from what reading the list, its previous version and the
/// mark came to. Only nothing at all - no mark, no list, no old list -
/// starts open: a list that is there but cannot be used is never taken
/// for no list.
pub fn start(users: &Read, old: &Read, made: bool) -> Start {
    if let Read::Text(text) = users {
        if let Ok(users) = parse(text) {
            return Start::Login { users, from_old: false };
        }
    }
    if let Read::Text(text) = old {
        if let Ok(users) = parse(text) {
            return Start::Login { users, from_old: true };
        }
    }
    if !made && *users == Read::Missing && *old == Read::Missing {
        return Start::Open;
    }
    Start::Damaged
}

/// `etc/private`'s text with PRIVATE's paths in it: `existing` kept as
/// it is, the missing ones added at its end.
pub fn private_list(existing: &str) -> String {
    let mut text = String::from(existing);
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for path in PRIVATE {
        if !existing.lines().any(|line| line.trim().trim_matches('/') == path) {
            text.push_str(path);
            text.push('\n');
        }
    }
    text
}

/// What a log-in came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attempt {
    /// The user at this place in the list.
    Welcome(usize),
    /// Wrong (or no such name): tried again after this many ms.
    Refused { wait: u64 },
    /// Still waiting from the last refusal: this many ms more. Nothing
    /// was checked.
    Wait(u64),
}

/// The longest wait after a wrong password, and how many names' waits
/// are kept (the oldest forgotten first).
pub const WAIT_MOST_MS: u64 = 60_000;
pub const WAITS_KEPT: usize = 64;

/// Log-ins: the waits after wrong passwords, per name.
pub struct Logins {
    /// Name, failures in a row, the time it may be tried again (ms).
    waits: Vec<(String, u32, u64)>,
    /// The parameters an unknown name's password is hashed with: the same
    /// work as a user's check (login-dummy-1, below).
    dummy: Params,
}

impl Logins {
    /// An unknown name's password is hashed with `dummy`, the parameters
    /// new passwords have (NEW_PARAMS on TheTaaJ), so an unknown name
    /// takes as long as a user.
    ///
    /// Nothing is hashed here (login-dummy-1). A hash made here to check
    /// unknown names against cost every console shell, at every start,
    /// one Argon2id run of 64 MiB and 3 passes - though with no users
    /// made, the usual case, no name is ever asked for. 2.7 s of a CPU
    /// under KVM, and much more on a busy host: power64-test's second
    /// boot ran out of its minute before the shell was ready (MaK-WSL,
    /// 2026-12-24). An unknown name's password is hashed at its attempt
    /// instead, once, as a user's check hashes once: the same work.
    pub fn new(dummy: Params) -> Logins {
        Logins { waits: Vec::new(), dummy }
    }

    /// `name` and `password` tried at `now` (ms, any clock that only goes
    /// forward) against `users`.
    pub fn attempt(&mut self, users: &[User], name: &str, password: &[u8], now: u64) -> Attempt {
        if let Some(&(_, _, until)) = self.waits.iter().find(|(waiting, _, _)| waiting == name) {
            if now < until {
                return Attempt::Wait(until - now);
            }
        }
        let found = users.iter().position(|user| user.name == name);
        let right = match found {
            Some(at) => users[at].hash.check(password),
            // One Argon2id run with a user's parameters, as `check` makes:
            // a refusal takes as long whether the name is there or not.
            None => {
                let _ = Hash::new(password, [0x5a; SALT], self.dummy);
                false
            }
        };
        if right {
            self.waits.retain(|(waiting, _, _)| waiting != name);
            return Attempt::Welcome(found.expect("right only for a user"));
        }
        let failures = match self.waits.iter().position(|(waiting, _, _)| waiting == name) {
            Some(at) => self.waits.remove(at).1 + 1,
            None => 1,
        };
        let wait = (1000u64 << (failures - 1).min(16)).min(WAIT_MOST_MS);
        if self.waits.len() == WAITS_KEPT {
            self.waits.remove(0);
        }
        self.waits.push((String::from(name), failures, now + wait));
        Attempt::Refused { wait }
    }
}

/// Who is at the keyboard (K279 with K108): written by the log-in when a
/// session starts, removed when it ends, read by hibernate (k245-user-1).
/// The file chooser read it too until chooser-session-2, which gave each
/// user's session a chooser of its own: who logged in last says nothing
/// about the session of a window already open.
pub mod session {
    use alloc::format;
    use alloc::string::String;

    /// The file, from the root. Under /var, which a user's view shows
    /// read-only: they can read who they are, not change it.
    pub const FILE: &str = "var/session";

    /// Whose session: an administrator's (the whole disk, as their shell
    /// has) or a user's (their view of it).
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Session {
        pub admin: bool,
        /// Their home, from the root: `home/NAME`.
        pub home: String,
    }

    /// The file's text for a session.
    pub fn format(admin: bool, home: &str) -> String {
        format!("{} {home}\n", if admin { "admin" } else { "user" })
    }

    /// The file's text read: None for anything but one line of `admin`
    /// or `user`, a space, and `home/NAME` with NAME a user's name - a
    /// file damaged or written by anyone else is not a session, and the
    /// chooser then refuses rather than choosing through the whole disk.
    pub fn parse(text: &str) -> Option<Session> {
        let line = text.strip_suffix('\n').unwrap_or(text);
        let (who, home) = line.split_once(' ')?;
        let admin = match who {
            "admin" => true,
            "user" => false,
            _ => return None,
        };
        let name = home.strip_prefix("home/")?;
        super::valid_name(name).then(|| Session { admin, home: String::from(home) })
    }
}

/// A volume per user (K237, small-audio-1). The machine has one volume,
/// settingsd's `audio.volume`, which `volumed` puts on the audio
/// service. The log-in, which alone knows who is at the keyboard, keeps
/// each user's: at a session's start it keeps the machine's volume
/// (`MACHINE`), marks the session open (`OPEN`: the user's number) and
/// puts the user's own on (`key`); at its end it keeps what the user
/// left as theirs, puts the machine's back and clears both. So each user
/// hears their own volume, and the log-in screen the machine's.
///
/// A session that never ended - the log-in crashed, the power went - is
/// still marked open at the next log-in, which ends it first (its user's
/// volume kept, the machine's put back), so the machine's volume is not
/// lost by being kept over with the user's.
///
/// `MACHINE`, `OPEN` and every `user.` name are guarded settings
/// (servicefile::settings::GUARDED_PREFIXES): written only on
/// settings.admin, which the log-in holds and a user's session does not.
/// Every value is still read untrusted (`abi::audio::parse_kept_volume`;
/// a number for `OPEN`): a value that is not one is never copied.
pub mod volume {
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;
    use abi::audio::{kept_volume, parse_kept_volume, KEPT_VOLUME};

    /// The machine's volume while a session has its own. Not under
    /// `audio.volume`'s name as a prefix: volumed watches that prefix and
    /// would take this for the volume.
    pub const MACHINE: &str = "audio.machine-volume";
    /// The session that has its own volume now: its user's number, or
    /// empty. Under `MACHINE`'s name, so one guarded prefix holds both.
    pub const OPEN: &str = "audio.machine-volume-user";

    /// A user's own volume, by their number: `user.NUMBER.volume`.
    pub fn key(number: u32) -> String {
        format!("user.{number}.volume")
    }

    /// A value read, written back in its one form; None if it is not a
    /// volume. No value at all is the mixer's start: 100, not muted.
    fn tidy(value: Option<&str>) -> Option<String> {
        let (level, muted) = match value {
            None => (100, false),
            Some(text) => parse_kept_volume(text)?,
        };
        let mut out = [0u8; 10];
        Some(String::from(kept_volume(level, muted, &mut out)))
    }

    /// `OPEN`'s value read: a user's number, digits only.
    fn open_user(value: Option<&str>) -> Option<u32> {
        let text = value?;
        if text.len() > 10 || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    }

    /// What to write as user `number`'s session starts, in order
    /// (`name`, `value`), from the settings now: `now` (`audio.volume`),
    /// `theirs` (`key(number)`), `machine` (`MACHINE`) and `open`
    /// (`OPEN`), each None if unset.
    ///
    /// A session still open (it never ended) is ended first, as
    /// `at_log_out`. Then the machine's volume is kept as `MACHINE`, the
    /// session marked open, and the user's own put on - if they have one,
    /// it is a volume, and it is not already the volume. The mark goes
    /// before the user's volume: a crash between them leaves the
    /// machine's volume on.
    pub fn at_log_in(number: u32, now: Option<&str>, theirs: Option<&str>, machine: Option<&str>, open: Option<&str>) -> Vec<(String, String)> {
        let mut writes = Vec::new();
        let mut now = now.map(String::from);
        let mut theirs = theirs.map(String::from);
        if let Some(left) = open_user(open) {
            // The volume already the machine's: the session crashed before
            // its user's volume was put on, or after the machine's was put
            // back - what is on is not theirs, and their own stays as kept.
            let unchanged = tidy(now.as_deref()) == machine.and_then(|text| tidy(Some(text)));
            let ending = at_log_out(left, now.as_deref(), machine);
            let theirs_key = key(left);
            writes.extend(ending.into_iter().filter(|(name, _)| !(unchanged && *name == theirs_key)));
            // What the volume and their own are once that is done.
            if let Some(kept) = tidy(now.as_deref()) {
                if left == number && !unchanged {
                    theirs = Some(kept);
                }
            }
            if let Some(back) = machine.and_then(|text| tidy(Some(text))) {
                now = Some(back);
            }
        }
        let now = tidy(now.as_deref());
        if let Some(now) = now.clone() {
            writes.push((String::from(MACHINE), now));
        }
        writes.push((String::from(OPEN), format!("{number}")));
        if let Some(theirs) = theirs.as_deref().and_then(|text| tidy(Some(text))) {
            if now.as_deref() != Some(theirs.as_str()) {
                writes.push((String::from(KEPT_VOLUME), theirs));
            }
        }
        writes
    }

    /// What to write as user `number`'s session ends, in order: the volume
    /// they left (`now`) kept as theirs, the machine's (`machine`,
    /// `MACHINE`'s value) put back - if it is a volume, and not already
    /// the volume - then the session's mark and the kept machine's volume
    /// cleared (empty values), so an old one is never put back later.
    pub fn at_log_out(number: u32, now: Option<&str>, machine: Option<&str>) -> Vec<(String, String)> {
        let mut writes = Vec::new();
        let now = tidy(now);
        if let Some(now) = now.clone() {
            writes.push((key(number), now));
        }
        if let Some(machine) = machine.and_then(|text| tidy(Some(text))) {
            if now.as_deref() != Some(machine.as_str()) {
                writes.push((String::from(KEPT_VOLUME), machine));
            }
        }
        writes.push((String::from(OPEN), String::new()));
        writes.push((String::from(MACHINE), String::new()));
        writes
    }
}

#[cfg(test)]
mod volume_tests {
    use super::volume::{at_log_in, at_log_out, key, MACHINE, OPEN};
    use alloc::collections::BTreeMap;
    use alloc::string::String;
    use alloc::vec::Vec;

    fn w(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(a, b)| (String::from(*a), String::from(*b))).collect()
    }

    /// settingsd's table, the writes made on it.
    #[derive(Default)]
    struct Settings(BTreeMap<String, String>);

    impl Settings {
        fn get(&self, name: &str) -> Option<&str> {
            self.0.get(name).map(String::as_str)
        }
        fn apply(&mut self, writes: Vec<(String, String)>) {
            for (name, value) in writes {
                self.0.insert(name, value);
            }
        }
        fn log_in(&mut self, number: u32) {
            let writes = at_log_in(number, self.get("audio.volume"), self.get(&key(number)), self.get(MACHINE), self.get(OPEN));
            self.apply(writes);
        }
        fn log_out(&mut self, number: u32) {
            let writes = at_log_out(number, self.get("audio.volume"), self.get(MACHINE));
            self.apply(writes);
        }
        fn set(&mut self, name: &str, value: &str) {
            self.0.insert(String::from(name), String::from(value));
        }
    }

    #[test]
    fn each_user_gets_their_own_volume_and_the_machine_its_own_back() {
        assert_eq!(key(1001), "user.1001.volume");
        assert!(!MACHINE.starts_with(abi::audio::KEPT_VOLUME), "volumed would take it for the volume");
        assert!(!OPEN.starts_with(abi::audio::KEPT_VOLUME) && OPEN.starts_with(MACHINE), "one guarded prefix for both");
        // bob, with none of his own yet: the machine's kept, the session marked, nothing put on.
        assert_eq!(at_log_in(1001, Some("60"), None, None, None), w(&[(MACHINE, "60"), (OPEN, "1001")]));
        // He leaves it at 30: kept as his, the machine's 60 back, the marks cleared.
        assert_eq!(
            at_log_out(1001, Some("30"), Some("60")),
            w(&[("user.1001.volume", "30"), ("audio.volume", "60"), (OPEN, ""), (MACHINE, "")])
        );
        // Next time his 30 is put on, after the mark.
        assert_eq!(at_log_in(1001, Some("60"), Some("30"), Some(""), Some("")), w(&[(MACHINE, "60"), (OPEN, "1001"), ("audio.volume", "30")]));
        // Muted is a volume too.
        assert_eq!(at_log_in(1000, Some("60"), Some("45 muted"), None, None), w(&[(MACHINE, "60"), (OPEN, "1000"), ("audio.volume", "45 muted")]));
        // A whole day on the table: the machine's back after each.
        let mut s = Settings::default();
        s.set("audio.volume", "60");
        s.log_in(1001);
        s.set("audio.volume", "30");
        s.log_out(1001);
        assert_eq!((s.get("audio.volume"), s.get("user.1001.volume"), s.get(MACHINE), s.get(OPEN)), (Some("60"), Some("30"), Some(""), Some("")));
        s.log_in(1000);
        assert_eq!(s.get("audio.volume"), Some("60"), "ann has none of her own");
        s.log_out(1000);
        s.log_in(1001);
        assert_eq!(s.get("audio.volume"), Some("30"));
        s.log_out(1001);
        assert_eq!(s.get("audio.volume"), Some("60"));
    }

    #[test]
    fn a_session_that_never_ended_is_ended_at_the_next_log_in() {
        // bob's session at 30, then the power goes: never logged out.
        let mut s = Settings::default();
        s.set("audio.volume", "60");
        s.log_in(1001);
        s.set("audio.volume", "30");
        // ann logs in after the restart: bob's 30 kept as his, the
        // machine's 60 back and kept again - not bob's 30 kept as the
        // machine's - and ann's session marked.
        s.log_in(1000);
        assert_eq!((s.get("user.1001.volume"), s.get(MACHINE), s.get(OPEN), s.get("audio.volume")), (Some("30"), Some("60"), Some("1000"), Some("60")));
        s.log_out(1000);
        assert_eq!(s.get("audio.volume"), Some("60"), "the machine's volume was not lost");
        // The same user after his own crash: his volume, as he left it.
        let mut s = Settings::default();
        s.set("audio.volume", "60");
        s.set("user.1001.volume", "20");
        s.log_in(1001);
        s.set("audio.volume", "35");
        s.log_in(1001);
        assert_eq!((s.get("audio.volume"), s.get(MACHINE), s.get("user.1001.volume")), (Some("35"), Some("60"), Some("35")));
        s.log_out(1001);
        assert_eq!(s.get("audio.volume"), Some("60"));
        // The writes themselves: the old session's end, then the new one's start.
        assert_eq!(
            at_log_in(1000, Some("30"), Some("45"), Some("60"), Some("1001")),
            w(&[("user.1001.volume", "30"), ("audio.volume", "60"), (OPEN, ""), (MACHINE, ""), (MACHINE, "60"), (OPEN, "1000"), ("audio.volume", "45")])
        );
    }

    /// The writes of `writes` up to `crash` only (a crash after that many).
    fn first(writes: Vec<(String, String)>, crash: usize) -> Vec<(String, String)> {
        writes.into_iter().take(crash).collect()
    }

    #[test]
    fn a_crash_after_any_write_loses_neither_the_machines_volume_nor_the_users() {
        // bob's own 20 kept, the machine's 60. A crash after each write of
        // his log-in, then ann's log-in, then bob's own: the machine's 60
        // and bob's 20 whatever the crash.
        let start = |s: &mut Settings| {
            s.set("audio.volume", "60");
            s.set("user.1001.volume", "20");
        };
        let writes_in = at_log_in(1001, Some("60"), Some("20"), None, None);
        for crash in 0..=writes_in.len() {
            let mut s = Settings::default();
            start(&mut s);
            s.apply(first(writes_in.clone(), crash));
            s.log_in(1000);
            assert_eq!((s.get("audio.volume"), s.get(MACHINE), s.get("user.1001.volume")), (Some("60"), Some("60"), Some("20")), "log-in, crash after {crash}");
            s.log_out(1000);
            s.log_in(1001);
            assert_eq!(s.get("audio.volume"), Some("20"), "log-in, crash after {crash}: bob's own again");
            s.log_out(1001);
            assert_eq!(s.get("audio.volume"), Some("60"), "log-in, crash after {crash}");
        }
        // His session whole, he sets 30; a crash after each write of his
        // log-out: his 30 kept, the machine's 60 back.
        let mut whole = Settings::default();
        start(&mut whole);
        whole.log_in(1001);
        whole.set("audio.volume", "30");
        let writes_out = at_log_out(1001, whole.get("audio.volume"), whole.get(MACHINE));
        for crash in 0..=writes_out.len() {
            for next in [1000, 1001] {
                let mut s = Settings(whole.0.clone());
                s.apply(first(writes_out.clone(), crash));
                s.log_in(next);
                let on = if next == 1001 { "30" } else { "60" };
                assert_eq!((s.get("audio.volume"), s.get(MACHINE), s.get("user.1001.volume")), (Some(on), Some("60"), Some("30")), "log-out, crash after {crash}, then {next}");
                s.log_out(next);
                assert_eq!((s.get("audio.volume"), s.get("user.1001.volume")), (Some("60"), Some("30")), "log-out, crash after {crash}, then {next}");
            }
        }
    }

    #[test]
    fn no_volume_set_is_the_mixers_start_and_nothing_is_written_twice() {
        // Never set: the mixer's 100, kept and put back as such.
        assert_eq!(at_log_in(1001, None, Some("30"), None, None), w(&[(MACHINE, "100"), (OPEN, "1001"), ("audio.volume", "30")]));
        assert_eq!(at_log_out(1001, None, Some("40")), w(&[("user.1001.volume", "100"), ("audio.volume", "40"), (OPEN, ""), (MACHINE, "")]));
        // Already the volume: not written again.
        assert_eq!(at_log_in(1001, Some("30"), Some("30"), None, None), w(&[(MACHINE, "30"), (OPEN, "1001")]));
        assert_eq!(at_log_out(1001, Some("60"), Some("60")), w(&[("user.1001.volume", "60"), (OPEN, ""), (MACHINE, "")]));
        // The machine's cleared (or never kept): the user's stays on.
        assert_eq!(at_log_out(1001, Some("30"), None), w(&[("user.1001.volume", "30"), (OPEN, ""), (MACHINE, "")]));
        assert_eq!(at_log_out(1001, Some("30"), Some("")), w(&[("user.1001.volume", "30"), (OPEN, ""), (MACHINE, "")]));
    }

    #[test]
    fn a_value_that_is_not_a_volume_is_never_copied() {
        for bad in ["loud", "101", "-1", "50 quiet", "50  muted", "", " 50", "1000", "50\nx"] {
            // The volume now not one: nothing kept from it; the user's own still put on.
            assert_eq!(at_log_in(1001, Some(bad), Some("30"), None, None), w(&[(OPEN, "1001"), ("audio.volume", "30")]), "{bad:?}");
            // Theirs not one: not put on.
            assert_eq!(at_log_in(1001, Some("60"), Some(bad), None, None), w(&[(MACHINE, "60"), (OPEN, "1001")]), "{bad:?}");
            // At the end: what they left not one is not kept; the machine's still back.
            assert_eq!(at_log_out(1001, Some(bad), Some("60")), w(&[("audio.volume", "60"), (OPEN, ""), (MACHINE, "")]), "{bad:?}");
            // The machine's not one: not put back.
            assert_eq!(at_log_out(1001, Some("30"), Some(bad)), w(&[("user.1001.volume", "30"), (OPEN, ""), (MACHINE, "")]), "{bad:?}");
        }
        // A mark that is not a number ends no session.
        for bad in ["", "bob", "-1", "+1001", " 1001", "1001 ", "99999999999", "10x"] {
            assert_eq!(at_log_in(1000, Some("60"), None, Some("40"), Some(bad)), w(&[(MACHINE, "60"), (OPEN, "1000")]), "{bad:?}");
        }
        // Leading zeros are read as the level, written in one form.
        assert_eq!(at_log_in(1001, Some("060"), Some("007"), None, None), w(&[(MACHINE, "60"), (OPEN, "1001"), ("audio.volume", "7")]));
    }
}

#[cfg(test)]
mod session_tests {
    use super::session::{format, parse, Session};

    #[test]
    fn a_session_written_is_read_back_and_nothing_else_is_one() {
        assert_eq!(parse(&format(false, "home/bob")), Some(Session { admin: false, home: "home/bob".into() }));
        assert_eq!(parse(&format(true, "home/ann")), Some(Session { admin: true, home: "home/ann".into() }));
        for bad in ["", "user", "user ", "user home/", "user home/Bob", "user home/bob/..", "user /home/bob", "user home/bob\nadmin home/ann\n", "root home/bob", "user  home/bob", "user etc"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Small parameters: the tests run Argon2id many times.
    const QUICK: Params = Params { passes: 1, memory: 8, lanes: 1 };

    fn list() -> Vec<User> {
        let mut users = Vec::new();
        add(&mut users, "ann", b"ann's password", false, [1; SALT], QUICK).unwrap();
        add(&mut users, "bob", b"hunter2", false, [2; SALT], QUICK).unwrap();
        users
    }

    #[test]
    fn names_are_lower_case_file_names() {
        for good in ["ann", "a", "_x", "bob-2", "x_y", "abcdefghijklmnopqrstuvwxyz012345"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["", "Ann", "2ann", "-a", "a b", "a:b", "a/b", ".", "..", "é", "abcdefghijklmnopqrstuvwxyz0123456", "ann\n"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn base64_is_phcs_and_has_one_spelling() {
        for (bytes, text) in [(&b""[..], ""), (b"f", "Zg"), (b"fo", "Zm8"), (b"foo", "Zm9v"), (b"foob", "Zm9vYg"), (b"somesalt", "c29tZXNhbHQ")] {
            assert_eq!(base64(bytes), text);
            assert_eq!(unbase64(text).as_deref(), Some(bytes));
        }
        for bad in ["Z", "Zh", "Zm9", "Zm9vY", "Zm=v", "Zm9v\n", "Zm-_"] {
            assert_eq!(unbase64(bad), None, "{bad}");
        }
        assert_eq!(unbase64("Zm8"), Some(b"fo".to_vec()));
        assert_eq!(unbase64("Zm9"), None, "a bit left over that is not zero");
    }

    #[test]
    fn a_password_is_checked_against_its_hash() {
        let hash = Hash::new(b"right", [7; SALT], QUICK);
        assert!(hash.check(b"right"));
        for wrong in [&b""[..], b"Right", b"right ", b"righ", b"right\0"] {
            assert!(!hash.check(wrong));
        }
        assert_ne!(Hash::new(b"right", [8; SALT], QUICK).hash, hash.hash, "the salt counts");
        assert_ne!(Hash::new(b"right", [7; SALT], Params { passes: 2, ..QUICK }).hash, hash.hash, "and the work");
        assert!(hash.outdated());
        assert!(!Hash { memory: NEW_PARAMS.memory, passes: NEW_PARAMS.passes, ..hash.clone() }.outdated());
        // try_new (installer-gui-1): the same hash; None, not a panic,
        // where Argon2id cannot run (here: parameters it refuses).
        assert_eq!(Hash::try_new(b"right", [7; SALT], QUICK), Some(hash));
        assert_eq!(Hash::try_new(b"right", [7; SALT], Params { memory: 0, ..QUICK }), None);
    }

    #[test]
    fn a_hash_is_written_as_other_systems_write_it() {
        // RFC 9106's own test is of Argon2id with a secret and data; the
        // PHC form has neither. Two made on the host, 2026-12-15, which
        // agree with each other: PHP 8's password_hash (the reference
        // libargon2; its salt random), and OpenSSL 3.5's
        // `openssl kdf -keylen 32 -kdfopt pass:password
        // -kdfopt salt:somesaltsomesalt -kdfopt iter:2 -kdfopt memcost:64
        // -kdfopt lanes:1 ARGON2ID`, its key put in base64.
        for phc in [
            "$argon2id$v=19$m=64,t=2,p=1$S040dG5EVm13Z0p6QlhwVw$saZsNdI5K8MWI3/ORuYWBqjcO3pixIjkV9LT5cBlUEY",
            "$argon2id$v=19$m=64,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$Gpj7qOY5RCXJvcMzqcdQqvgR3wcPX7SleI4c9NtXk6E",
        ] {
            let hash = Hash::from_phc(phc).unwrap();
            assert_eq!((hash.memory, hash.passes, hash.lanes), (64, 2, 1));
            assert_eq!(hash.to_phc(), phc);
            assert_eq!(Hash::new(b"password", hash.salt, hash.params()), hash, "the same hash as theirs");
            assert!(hash.check(b"password"));
        }
    }

    #[test]
    fn a_hash_this_list_does_not_keep_is_refused() {
        let good = Hash::new(b"x", [3; SALT], QUICK).to_phc();
        assert!(Hash::from_phc(&good).is_some());
        let salt = base64(&[3; SALT]);
        let hash = base64(&[4; HASH]);
        for bad in [
            String::new(),
            good.replace("argon2id", "argon2i"),
            good.replace("v=19", "v=16"),
            good.replace("m=8,", "m=7,"),
            good.replace("m=8,", "m=262145,"),
            good.replace("t=1,", "t=0,"),
            good.replace("t=1,", "t=17,"),
            good.replace("p=1", "p=5"),
            good.replace("m=8,", "m=08,"),
            good.replace("m=8,t=1,", "m=8,m=8,t=1,"),
            good.replace("m=8,", ""),
            good.replace("m=8,", "x=8,m=8,"),
            format!("$argon2id$v=19$m=8,t=1,p=1${}${}", base64(&[3; 15]), hash),
            format!("$argon2id$v=19$m=8,t=1,p=1${}${}", salt, base64(&[4; 31])),
            format!("{good}$more"),
            format!("x{good}"),
            String::from("$argon2id$v=19$m=8,t=1,p=1$$"),
        ] {
            assert_eq!(Hash::from_phc(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_list_is_written_and_read_back() {
        let users = list();
        assert_eq!((users[0].number, users[0].admin), (FIRST_NUMBER, true), "the first user is an administrator");
        assert_eq!((users[1].number, users[1].admin), (FIRST_NUMBER + 1, false));
        assert_eq!(users[1].home(), "home/bob");
        let text = format(&users);
        assert_eq!(parse(&text), Ok(users.clone()));
        assert_eq!(parse(&format!("\n# a comment\n{text}\n   \n")), Ok(users));
    }

    #[test]
    fn a_damaged_list_is_not_used_at_all() {
        let users = list();
        let text = format(&users);
        let ann = text.lines().nth(1).unwrap();
        let bob = text.lines().nth(2).unwrap();
        let line = |l: &str| alloc::format!("{ann}\n{l}\n");
        for bad in [
            "bob",
            "bob:1001:user",
            &alloc::format!("{bob}:x"),
            &bob.replace("bob:", "Bob:"),
            &bob.replace(":1001:", ":999:"),
            &bob.replace(":1001:", ":01001:"),
            &bob.replace(":1001:", ":-1:"),
            &bob.replace(":1001:", "::"),
            &bob.replace(":user:", ":root:"),
            &bob.replace(":user:", ":Admin:"),
            &bob.replace("$argon2id", "$argon2i"),
            &bob[..bob.len() - 1],
        ] {
            assert_eq!(parse(&line(bad)), Err(Damaged::Line(2)), "{bad}");
        }
        assert_eq!(parse(&alloc::format!("{ann}\n{}\n", bob.replace("bob:", "ann:"))), Err(Damaged::Again(2)), "a name twice");
        assert_eq!(parse(&alloc::format!("{ann}\n{}\n", bob.replace(":1001:", ":1000:"))), Err(Damaged::Again(2)), "a number twice");
        assert_eq!(parse(&alloc::format!("{bob}\n")), Err(Damaged::NoAdmin), "no administrator");
        assert_eq!(parse("# nobody\n"), Err(Damaged::NoAdmin));
        assert_eq!(parse(""), Err(Damaged::NoAdmin));
        let many: String = (0..=USERS_MAX).map(|n| bob.replace("bob:1001:user", &alloc::format!("u{n}:{}:admin", 1000 + n))).map(|l| l + "\n").collect();
        assert_eq!(parse(&many), Err(Damaged::TooMany));
    }

    #[test]
    fn users_are_added_removed_and_given_new_passwords() {
        let mut users = list();
        assert_eq!(add(&mut users, "bob", b"x", false, [9; SALT], QUICK).map(|_| ()), Err(AddError::Exists));
        assert_eq!(add(&mut users, "Carl", b"x", false, [9; SALT], QUICK).map(|_| ()), Err(AddError::BadName));
        assert_eq!(add(&mut users, "carl", b"", false, [9; SALT], QUICK).map(|_| ()), Err(AddError::NoPassword));
        assert_eq!(add(&mut users, "carl", b"c", true, [9; SALT], QUICK).map(|user| (user.number, user.admin)), Ok((1002, true)));
        // Numbers are not given again while a higher one is used.
        assert_eq!(remove(&mut users, "bob").map(|user| user.number), Ok(1001));
        assert_eq!(add(&mut users, "dan", b"d", false, [9; SALT], QUICK).map(|user| user.number), Ok(1003));
        assert_eq!(remove(&mut users, "bob"), Err(RemoveError::NotFound));
        // The last administrator stays.
        assert!(remove(&mut users, "ann").is_ok());
        assert_eq!(remove(&mut users, "carl"), Err(RemoveError::LastAdmin));
        assert!(set_password(&mut users, "carl", b"new", [5; SALT], QUICK));
        assert!(users[0].hash.check(b"new") && !users[0].hash.check(b"c"));
        assert!(!set_password(&mut users, "carl", b"", [5; SALT], QUICK));
        assert!(!set_password(&mut users, "nobody", b"x", [5; SALT], QUICK));
        let mut full: Vec<User> = (0..USERS_MAX).map(|n| User { name: alloc::format!("u{n}"), number: 1000 + n as u32, ..users[0].clone() }).collect();
        assert_eq!(add(&mut full, "one", b"x", false, [9; SALT], QUICK).map(|_| ()), Err(AddError::Full));
    }

    #[test]
    fn the_pc_starts_open_only_if_no_user_was_ever_made() {
        let good = Read::Text(format(&list()));
        let damaged = Read::Text(String::from("ann:x\n"));
        let users = list();
        use Read::{Missing, Unreadable};
        let login = |from_old| Start::Login { users: users.clone(), from_old };
        let cases = [
            // (list, old list, mark) -> start
            (&Missing, &Missing, false, Start::Open),
            (&Missing, &Missing, true, Start::Damaged),
            (&good, &Missing, true, login(false)),
            (&good, &damaged, false, login(false)),
            (&damaged, &good, true, login(true)),
            (&Missing, &good, true, login(true)),
            (&Unreadable, &good, true, login(true)),
            (&Missing, &good, false, login(true)),
            (&damaged, &Missing, false, Start::Damaged),
            (&damaged, &damaged, true, Start::Damaged),
            (&Unreadable, &Missing, false, Start::Damaged),
            (&Missing, &Unreadable, false, Start::Damaged),
            (&Unreadable, &Unreadable, true, Start::Damaged),
            (&Read::Text(String::new()), &Missing, false, Start::Damaged),
        ];
        for (users, old, made, then) in cases {
            assert_eq!(start(users, old, made), then, "{users:?} {old:?} {made}");
        }
    }

    #[test]
    fn the_private_list_gets_the_users_files_once() {
        let all = "etc/users\netc/users.old\netc/users.made\nvar/keys\netc/ssh/authorized\npackages/lock\n";
        assert_eq!(private_list(""), all);
        assert_eq!(private_list(all), all);
        assert_eq!(private_list("etc/mnt/key"), alloc::format!("etc/mnt/key\n{all}"));
        assert_eq!(private_list("/etc/users/\n# mine\n"), "/etc/users/\n# mine\netc/users.old\netc/users.made\nvar/keys\netc/ssh/authorized\npackages/lock\n");
    }

    #[test]
    fn a_wrong_password_waits_longer_each_time_and_a_right_one_ends_it() {
        let users = list();
        let mut logins = Logins::new(QUICK);
        assert_eq!(logins.attempt(&users, "bob", b"hunter2", 0), Attempt::Welcome(1));
        let mut now = 0;
        for wait in [1000, 2000, 4000, 8000, 16000, 32000, 60000, 60000] {
            assert_eq!(logins.attempt(&users, "bob", b"wrong", now), Attempt::Refused { wait });
            assert_eq!(logins.attempt(&users, "bob", b"hunter2", now + wait - 1), Attempt::Wait(1), "the right one waits too: nothing is checked");
            now += wait;
        }
        assert_eq!(logins.attempt(&users, "ann", b"ann's password", now - 1), Attempt::Welcome(0), "another name does not wait");
        assert_eq!(logins.attempt(&users, "bob", b"hunter2", now), Attempt::Welcome(1));
        assert_eq!(logins.attempt(&users, "bob", b"wrong", now), Attempt::Refused { wait: 1000 }, "and starts again from one second");
    }

    #[test]
    fn an_unknown_name_is_answered_as_a_wrong_password() {
        let users = list();
        let mut logins = Logins::new(QUICK);
        assert_eq!(logins.attempt(&users, "nobody", b"hunter2", 0), Attempt::Refused { wait: 1000 });
        assert_eq!(logins.attempt(&users, "nobody", b"", 500), Attempt::Wait(500));
        assert_eq!(logins.attempt(&users, "nobody", b"", 1000), Attempt::Refused { wait: 2000 });
        assert_eq!(logins.attempt(&users, "Bob", b"hunter2", 0), Attempt::Refused { wait: 1000 }, "names are exact");
        // Many names: the oldest waits are forgotten, the list stays small.
        for n in 0..200 {
            logins.attempt(&users, &alloc::format!("x{n}"), b"", 10_000);
        }
        assert_eq!(logins.waits.len(), WAITS_KEPT);
        assert_eq!(logins.attempt(&users, "bob", b"hunter2", 10_000), Attempt::Welcome(1));
        let _ = vec![0u8];
    }

    /// login-dummy-1: making the log-in's state hashes nothing - with no
    /// users made it is all a shell's start does with it. Parameters
    /// Argon2id refuses (less than 8 KiB a lane) would panic in
    /// `Hash::new`; here they are only kept.
    #[test]
    fn logins_hash_nothing_until_an_unknown_name_is_tried() {
        let unusable = Params { passes: 1, memory: 1, lanes: 1 };
        let logins = Logins::new(unusable);
        assert!(logins.waits.is_empty());
        assert_eq!((logins.dummy.passes, logins.dummy.memory, logins.dummy.lanes), (1, 1, 1));
    }
}
