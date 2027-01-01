//! Logging in from another machine over SSH (K185 step 4, logind-1;
//! `docs/design/k185-terminal-and-login.md`, sections 4.2-4.4).
//!
//! `logind` decides who an SSH connection may start a session for; sshd
//! only carries the bytes. This module is what logind keeps and decides,
//! with nothing of TheTaaJ's own in it, so the host tests it:
//!
//!   - **the keys a user may log in with**, `etc/ssh/authorized/NAME`
//!     (the user's decision U1, 2026-12-21): outside the home, which may
//!     be sealed with the user's own key and unreadable until they log
//!     in; written by an administrator's `sshkey`. The lines are those of
//!     OpenSSH's authorized_keys that sshd-2 takes: `ssh-ed25519 AAAA...
//!     [comment]`, or `ecdsa-sha2-nistp256 AAAA... [comment]` (ssh-ecdsa-1);
//!     a line with options before its key is passed over, as
//!     honouring the key without its options would let it do more;
//!   - **the proof**: the bytes the client signed and its signature,
//!     which sshd passes on and logind checks again itself - the user's
//!     name, the service, the method and the key in them, then the
//!     signature: Ed25519, or ECDSA P-256 over SHA-256 (ssh-ecdsa-1).
//!     sshd cannot sign for anyone, so the only proofs it can show are
//!     ones a real client made, over a session id;
//!   - **a session id used once**: a proof shown again is refused
//!     (step 7 adds keyd's word that the host key signed that id just
//!     now, which also holds across logind's restarts);
//!   - **how many sessions**: 4 per user, 16 in all (U6);
//!   - **who may come in**: nobody while no user was ever made (U5);
//!     administrators only once a setting allows it (U2).

use alloc::string::String;
use alloc::vec::Vec;

use ssh::keys::{self, PublicKey};
use ssh::wire::Reader;

use crate::{Start, User};

/// The directory of the users' key lists, from the root: one file per
/// user, named as the user. In `etc/private` (PRIVATE): a user's view
/// does not show who else may log in.
pub const AUTHORIZED: &str = "etc/ssh/authorized";

/// A user's key list, from the root - None for a name no user may have
/// (a path is never made of anything else).
pub fn authorized_path(name: &str) -> Option<String> {
    crate::valid_name(name).then(|| alloc::format!("{AUTHORIZED}/{name}"))
}

/// The most keys a list holds, and the longest line `sshkey add` takes:
/// a list is read at each log-in, so it is kept small.
pub const KEYS_MAX: usize = 64;
pub const LINE_MAX: usize = 1024;
/// The longest list read: KEYS_MAX lines of LINE_MAX. A longer file is
/// not one sshkey wrote, and is taken as no keys (fail closed).
pub const FILE_MAX: usize = KEYS_MAX * (LINE_MAX + 1);

/// A key line: its key, and its comment (what follows, often
/// `user@host`). The type is ssh-ed25519 or ecdsa-sha2-nistp256
/// (ssh-ecdsa-1), and the blob's own type the same. None for anything
/// else - another type, options before the key, a key that is not one.
pub fn key_line(line: &str) -> Option<(PublicKey, &str)> {
    let line = line.trim();
    let mut words = line.splitn(3, |c: char| c.is_ascii_whitespace());
    let kind = words.next()?;
    let key = PublicKey::from_blob(&keys::unbase64(words.next()?)?)?;
    (key.algorithm() == kind).then_some(())?;
    Some((key, words.next().unwrap_or("").trim()))
}

/// The keys in a list's text, in its order. Blank lines, `#` comments
/// and lines that are not a key without options are passed over; past
/// KEYS_MAX keys, the rest are not read.
pub fn listed(text: &str) -> Vec<PublicKey> {
    text.lines().filter_map(key_line).map(|(key, _)| key).take(KEYS_MAX).collect()
}

/// Why `sshkey add` refused a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddKeyError {
    /// Not `ssh-ed25519 AAAA... [comment]` or `ecdsa-sha2-nistp256
    /// AAAA... [comment]` (options are not taken: a
    /// key whose options were dropped would do more than it may).
    NotAKey,
    /// Longer than LINE_MAX, or with a line break in it.
    TooLong,
    /// The list has this key already.
    Again,
    /// KEYS_MAX keys already.
    Full,
}

/// The list with `line` added at its end - the line as given, trimmed.
pub fn add_key(text: &str, line: &str) -> Result<String, AddKeyError> {
    let line = line.trim();
    if line.len() > LINE_MAX || line.contains(['\n', '\r']) {
        return Err(AddKeyError::TooLong);
    }
    let (key, _) = key_line(line).ok_or(AddKeyError::NotAKey)?;
    let have = listed(text);
    if have.contains(&key) {
        return Err(AddKeyError::Again);
    }
    if have.len() >= KEYS_MAX {
        return Err(AddKeyError::Full);
    }
    let mut out = String::from(text);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(line);
    out.push('\n');
    Ok(out)
}

/// The list with its `n`th key (from 1, as `sshkey list` numbers them)
/// taken out; other lines - comments among them - kept. None if there
/// is no such key.
pub fn remove_key(text: &str, n: usize) -> Option<String> {
    let mut seen = 0;
    let mut removed = false;
    let mut out = String::new();
    for line in text.lines() {
        if key_line(line).is_some() {
            seen += 1;
            if seen == n {
                removed = true;
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    removed.then_some(out)
}

/// The keys of a list as `sshkey list` shows them: number (from 1), the
/// SHA-256 fingerprint as `ssh-keygen -l` writes it, the comment.
pub fn describe(text: &str) -> Vec<(usize, String, String)> {
    text.lines().filter_map(key_line).take(KEYS_MAX).enumerate().map(|(at, (key, comment))| (at + 1, key.fingerprint(), String::from(comment))).collect()
}

/// SSH_MSG_USERAUTH_REQUEST (RFC 4252 5): the signed request's kind.
const USERAUTH_REQUEST: u8 = 50;
/// A session id: the first exchange's hash, SHA-256 for both key
/// exchanges TheTaaJ's server makes (mlkem768x25519-sha256, and
/// curve25519-sha256).
pub const SESSION_ID: usize = 32;

/// Why a proof is not one. Said in logind's log, never to the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofError {
    /// Not the bytes RFC 4252 7 has a client sign, or more after them.
    Malformed,
    /// Signed for another user's name.
    OtherUser,
    /// Signed for another service than `ssh-connection`, another method
    /// than `publickey`, or as a question (no signature).
    OtherRequest,
    /// Signed with another key than the one asked about, or a key of
    /// another type.
    OtherKey,
    /// The signature is not the key's over these bytes.
    BadSignature,
}

/// The proof that `key`'s holder asked to log in as `user` over one
/// connection: `signed`, exactly the bytes the client signed (RFC 4252 7:
/// the session id, then the request up to its signature), and the
/// signature. Its session id if it is good. Every field is checked, not
/// only the signature: a proof signed for another name or key must not
/// do for this one, however good its signature.
pub fn check_proof(user: &str, key: &PublicKey, signed: &[u8], signature: &[u8; 64]) -> Result<[u8; SESSION_ID], ProofError> {
    let mut r = Reader::new(signed);
    let malformed = |_| ProofError::Malformed;
    let session = r.string().map_err(malformed)?;
    let session: [u8; SESSION_ID] = session.try_into().map_err(|_| ProofError::Malformed)?;
    if r.byte().map_err(malformed)? != USERAUTH_REQUEST {
        return Err(ProofError::Malformed);
    }
    if r.string().map_err(malformed)? != user.as_bytes() {
        return Err(ProofError::OtherUser);
    }
    if r.string().map_err(malformed)? != b"ssh-connection" || r.string().map_err(malformed)? != b"publickey" || !r.boolean().map_err(malformed)? {
        return Err(ProofError::OtherRequest);
    }
    let algorithm = r.string().map_err(malformed)?;
    let blob = r.string().map_err(malformed)?;
    r.end().map_err(malformed)?;
    if algorithm != key.algorithm().as_bytes() || PublicKey::from_blob(blob) != Some(*key) {
        return Err(ProofError::OtherKey);
    }
    // Ours: Chosen's Ed25519 and ECDSA verifiers are crypto's own (K180's
    // table), and Chosen is only there with the audited libraries built
    // in - this crate is also host-tested without them. `verify` takes
    // ECDSA's r and s only in 1 to n - 1, over SHA-256 of the bytes.
    if !key.verify::<crypto::Ours>(signed, signature) {
        return Err(ProofError::BadSignature);
    }
    Ok(session)
}

/// The session ids accepted, so none is accepted twice: the last USED_KEPT
/// since logind started (a real client makes a new one at each
/// connection, so only a replay is ever refused).
pub const USED_KEPT: usize = 4096;

pub struct Used {
    ids: Vec<[u8; SESSION_ID]>,
    /// Where the next one goes once USED_KEPT are kept: the oldest.
    next: usize,
}

impl Default for Used {
    fn default() -> Self {
        Self::new()
    }
}

impl Used {
    pub fn new() -> Used {
        Used { ids: Vec::new(), next: 0 }
    }

    /// Whether `id` was accepted before; if not, it is now.
    pub fn take(&mut self, id: &[u8; SESSION_ID]) -> bool {
        if self.ids.iter().any(|seen| crypto::ct::equal(seen, id)) {
            return false;
        }
        if self.ids.len() < USED_KEPT {
            self.ids.push(*id);
        } else {
            self.ids[self.next] = *id;
            self.next = (self.next + 1) % USED_KEPT;
        }
        true
    }
}

/// keyd's answer to `Fresh` for a proof's session id (K185 step 7,
/// TheJat-WSL's T4) turned into logind's decision: `None` if logind has no
/// keyring.admin to ask with, else keyd's answer - true if the machine's
/// host key signed exactly that id in the last 2 minutes (now used up).
/// Only a yes lets the log-in go on: no, keyd's error and no channel at
/// all each refuse it (fail closed).
pub fn signed_just_now<E>(answer: Option<Result<bool, E>>) -> Result<(), Refusal> {
    match answer {
        Some(Ok(true)) => Ok(()),
        Some(Ok(false)) => Err(Refusal::NotSigned),
        Some(Err(_)) | None => Err(Refusal::Unconfirmed),
    }
}

/// Sessions at once, per user and in all (U6).
pub const PER_USER: usize = 4;
pub const ALL: usize = 16;

/// The sessions logind holds: each a user's number, and its own number.
#[derive(Default)]
pub struct Sessions {
    open: Vec<(u32, u64)>,
    made: u64,
}

impl Sessions {
    pub fn new() -> Sessions {
        Sessions { open: Vec::new(), made: 0 }
    }

    /// Room for one more session of `user`: none if they have PER_USER,
    /// or there are ALL.
    pub fn room(&self, user: u32) -> Result<(), Refusal> {
        if self.open.len() >= ALL {
            return Err(Refusal::Full);
        }
        if self.open.iter().filter(|&&(of, _)| of == user).count() >= PER_USER {
            return Err(Refusal::UserFull);
        }
        Ok(())
    }

    /// A session of `user` counted in: its number, for `end`.
    pub fn begin(&mut self, user: u32) -> Result<u64, Refusal> {
        self.room(user)?;
        self.made += 1;
        self.open.push((user, self.made));
        Ok(self.made)
    }

    /// The session `id` counted out; false if it was not in.
    pub fn end(&mut self, id: u64) -> bool {
        let before = self.open.len();
        self.open.retain(|&(_, of)| of != id);
        self.open.len() != before
    }

    pub fn count(&self) -> usize {
        self.open.len()
    }
}

/// Why logind refused. The client is told only that it was refused, as
/// OpenSSH tells it: which of these it was is logind's log's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No user was ever made (U5): the machine's sshd lets nobody in.
    NoUsers,
    /// The user list cannot be used (damaged, and its previous version
    /// too): no log-in can be checked.
    Damaged,
    /// No user of that name.
    NoSuchUser,
    /// An administrator, while administrators over SSH are off (U2).
    Administrator,
    /// The key is not in the user's list (or the list cannot be read).
    NotListed,
    /// The proof is not one.
    Proof(ProofError),
    /// The proof's session id was accepted before: a replay.
    Replayed,
    /// keyd says this machine's host key did not sign the proof's session
    /// id in the last 2 minutes (K185 step 7): a proof made for another
    /// connection, or captured before a restart and shown again.
    NotSigned,
    /// keyd could not be asked whether the host key signed it (no
    /// keyring.admin, or keyd silent or refusing): refused, as a check
    /// that cannot be made must not let anyone in.
    Unconfirmed,
    /// The user has PER_USER sessions already.
    UserFull,
    /// There are ALL sessions already.
    Full,
}

impl Refusal {
    pub fn describe(self) -> &'static str {
        match self {
            Refusal::NoUsers => "no user was ever made on this machine",
            Refusal::Damaged => "the user list is damaged",
            Refusal::NoSuchUser => "no such user",
            Refusal::Administrator => "administrators may not log in over SSH (a setting turns it on)",
            Refusal::NotListed => "the key is not in the user's list",
            Refusal::Proof(ProofError::Malformed) => "the proof is not a signed request",
            Refusal::Proof(ProofError::OtherUser) => "the proof was signed for another user",
            Refusal::Proof(ProofError::OtherRequest) => "the proof was signed for another request",
            Refusal::Proof(ProofError::OtherKey) => "the proof was signed for another key",
            Refusal::Proof(ProofError::BadSignature) => "the proof's signature is not good",
            Refusal::Replayed => "the proof was used before",
            Refusal::NotSigned => "this machine's host key did not sign its session id just now",
            Refusal::Unconfirmed => "keyd could not say whether this machine's host key signed its session id",
            Refusal::UserFull => "the user has as many sessions as they may",
            Refusal::Full => "the machine has as many SSH sessions as it may",
        }
    }
}

/// The user `name` may log in as with `key`, from what the user list came
/// to (`start`) and their key list (`listed`, its keys): the user, or why
/// not. The proof, its freshness and the room are checked after this.
/// An unknown name and a known one whose list lacks the key are told
/// apart only in the log: the client is refused the same way.
pub fn may_log_in<'a>(start: &'a Start, name: &str, key: &PublicKey, listed: &[PublicKey], admins: bool) -> Result<&'a User, Refusal> {
    let users = match start {
        Start::Open => return Err(Refusal::NoUsers),
        Start::Damaged => return Err(Refusal::Damaged),
        Start::Login { users, .. } => users,
    };
    let user = users.iter().find(|user| user.name == name).ok_or(Refusal::NoSuchUser)?;
    if user.admin && !admins {
        return Err(Refusal::Administrator);
    }
    if !listed.iter().any(|have| crypto::ct::equal(have.raw(), key.raw())) {
        return Err(Refusal::NotListed);
    }
    Ok(user)
}

/// CHECKs (the client asking whether a key would do, before it signs)
/// answered per name in a minute: more are answered no. They cost logind
/// a read of a list each, and tell which keys a user has.
pub const CHECKS_PER_MINUTE: u32 = 30;
/// Names whose counts are kept (the oldest forgotten first).
pub const CHECKS_KEPT: usize = 64;

#[derive(Default)]
pub struct Checks {
    /// Name, CHECKs since `from` (ms).
    recent: Vec<(String, u32, u64)>,
}

impl Checks {
    pub fn new() -> Checks {
        Checks { recent: Vec::new() }
    }

    /// Whether a CHECK for `name` at `now` (ms, a clock that only goes
    /// forward) may be answered; counted if so.
    pub fn allow(&mut self, name: &str, now: u64) -> bool {
        if let Some(at) = self.recent.iter().position(|(of, _, _)| of == name) {
            let (_, count, from) = &mut self.recent[at];
            if now.saturating_sub(*from) >= 60_000 {
                *count = 0;
                *from = now;
            }
            if *count >= CHECKS_PER_MINUTE {
                return false;
            }
            *count += 1;
            return true;
        }
        if self.recent.len() == CHECKS_KEPT {
            self.recent.remove(0);
        }
        self.recent.push((String::from(name), 1, now));
        true
    }
}

#[cfg(test)]
mod tests;
