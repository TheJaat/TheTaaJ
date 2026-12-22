//! keyd - the keyring (K182): a program is given a channel to a key, never
//! the key itself, and asks keyd to seal, open, sign or derive with it.
//! A signing key is Ed25519 alone, or hybrid (Ed25519 and ML-DSA-65,
//! keyring-pq-1), which signs only signature blocks, as packages are
//! signed (`keyring::sign_block`, `docs/signatures.md`).
//!
//! Two request channels: "keyring", on which keys are made for the moment,
//! and "keyring.admin", on which kept keys are also made, opened, listed
//! and forgotten, and the ring unlocked and locked. The system ring's kept
//! keys are keyring.admin's alone - a program given "keyring" could
//! otherwise open, or take first, another's kept key by its name (K182's
//! review). Each key a program holds is a channel of its own, whose other
//! end keyd reads (`idl/keyring.idl`).
//!
//! **A ring per user** (users-4, K108): the log-in asks keyring.admin for
//! a `Session` with the user's number and password, and gets a channel
//! that is "keyring" for that user's session - their own ring, in
//! /var/keys/users/NUMBER, and nothing else: kept keys made, opened,
//! listed and forgotten there, the system's ring and other users' out of
//! reach. The ring stays unlocked while any channel to it is held, and is
//! locked - every channel to a key from it closed - when the last one is
//! let go of (the session ended). `Rewrap` follows a password changed;
//! `Retire` sets a ring aside when its user goes.
//!
//! **keyring.volumes** (k184-rest-1, K184): what mounting an encrypted
//! volume needs, and nothing else - for mnt, which held keyring.admin and
//! so could also unlock, lock, list, forget and import. On it a kept key
//! of the system ring is opened only if it is a sealing key, and the key
//! so opened only unseals a volume's wrapped master key (the AAD
//! `taaj::sealed::aad` makes: WRAP_AAD and a volume id) - not whatever
//! else was sealed with it. WaitUnlocked and State are answered as on
//! keyring.admin, every other request refused.
//!
//! Kept keys are sealed under a ring's master key, which nothing keeps but
//! keyd's memory, while unlocked. Everything but the channels is the
//! `keyring` crate, host-tested. Real secrets, through `crypto::Chosen`
//! (Era 29's rule, K180).
//!
//! **The TPM's copy** (k182-3, K182): where there is a TPM (tpmd's "tpm",
//! startup handle 4) and keyring.admin asks (TpmSeal), the system ring's
//! master key is kept a second time, in /var/keys/ring.tpm, wrapped under
//! a random key the TPM seals to PCRs 0, 7 and 9 - the firmware, Secure
//! Boot's state, TheTaaJ's kernel. At its start keyd asks tpmd for random
//! bytes, without waiting; when tpmd answers, it unseals the copy and the
//! ring is unlocked with no passphrase. If those PCRs changed - a new
//! kernel - the TPM refuses, the passphrase unlocks the ring, and the copy
//! is sealed again to the PCRs as they are. Users' rings are never kept
//! by the TPM.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use crypto::Chosen;
use keyring::{Error, Kind, Random, Ring, Secret, Storage, Unlocked};
use protocols::keyring as protocol;
use taaj::files::{FileError, Files, Kind as FileKind, Status};
use taaj::{println, Handle};
use tpm2::Tpm;

#[path = "common/tpm_service.rs"]
mod tpm_service;
use tpm_service::{no_tpm, Service};

taaj::program!(main);

/// The answers' statuses (idl/keyring.idl).
const OK: u8 = 0;
const REFUSED: u8 = 1;
const LOCKED: u8 = 9;
const NO_SUCH: u8 = 7;
const STORAGE: u8 = 10;
const MADE: u8 = 12;

/// The most keys open at once: a program that leaks its channels runs
/// into this, not keyd into the end of its memory - nor of its handles
/// (below).
const KEYS_MAX: usize = 768;
/// Of them, the most for the moment - made on "keyring", or derived from
/// one that was. Any program may be given "keyring"; one that makes all
/// it can must leave room for the kept keys the log-in and mnt open
/// (keyescape-1, K248: it took all 1024, then keyd's every handle).
const MOMENT_MAX: usize = 512;
/// WaitUnlocked answers keyd keeps at once (K184): mnt's, a few more.
const WAITERS_MAX: usize = 32;
/// Of them, the most asked on "keyring": the rest are keyring.admin's
/// and the sessions' (mnt's, the log-in's) however many a program asks.
const PLAIN_WAITERS_MAX: usize = 16;
/// Users' session channels held open at once (users-4), and the users
/// keyd keeps a ring or a wrong-password count for.
const SESSIONS_MAX: usize = 64;
const USERS_MAX: usize = 64;
/// Handles keyd holds besides those: its startup handles, its port, the
/// files it has open, tpmd's answer, a key being handed.
const OWN_HANDLES_MAX: usize = 64;
// A process holds at most HANDLES_MAX handles; past them a message with
// handles in it cannot be received - it stays at the head of the queue -
// and every request after it waits behind it. keyd never comes near:
// each key, wait and session is a handle, and a request brings up to
// MESSAGE_HANDLES_MAX more.
const _: () = assert!(KEYS_MAX + WAITERS_MAX + SESSIONS_MAX + abi::MESSAGE_HANDLES_MAX as usize + OWN_HANDLES_MAX <= abi::HANDLES_MAX);
const _: () = assert!(MOMENT_MAX < KEYS_MAX && PLAIN_WAITERS_MAX < WAITERS_MAX);
/// A session channel's port key: this bit, with its slot's index and
/// generation as a key's (`port_key`, which never reaches it).
const SESSION_BIT: u64 = 1 << 56;
/// The port's keys for the two request channels. A key's channel is its
/// slot's index, with the slot's generation above it: a slot freed and
/// given to a new key while the port still held the old one's readiness
/// must not be read for it - `receive` waits, and the new key's holder
/// may never send (K182's review).
const REQUESTS: u64 = u64::MAX;
const ADMIN: u64 = u64::MAX - 1;
/// keyring.hibernate's (keyd-hibernate-1): the hibernation image's key,
/// and nothing else, asked by the one `hibernate` run init starts.
const HIBERNATE: u64 = u64::MAX - 2;
/// tpmd's answer to the random bytes asked at the start (k182-3): it is
/// there, and the TPM's copy can be unsealed.
const TPM_PROBE: u64 = u64::MAX - 3;
/// keyring.volumes's (k184-rest-1). Like the others above, it has
/// SESSION_BIT set: the loop names it before it asks for that bit.
const VOLUMES: u64 = u64::MAX - 4;
/// keyring.host's (hostkey-1, K185 step 7): the machine's host keys, for
/// its sshd. SESSION_BIT set too, as the others above.
const HOST: u64 = u64::MAX - 5;
/// The PCRs the TPM's copy is sealed to: the firmware (0), Secure Boot's
/// state (7), TheTaaJ's kernel as boot-4 measures it (9).
const TPM_PCRS: [u8; 3] = [0, 7, 9];
/// How long keyd waits for each TPM command: within init's patience for
/// keyd (keyd.service's watch, 10 s), as keyd answers nothing meanwhile.
/// The primary key is an ECC one: fast, even on a real TPM.
const TPM_WAIT: u64 = 8 * abi::TICKS_PER_SECOND;
/// TPM2_GetRandom of 8 bytes, as tpm2 would write it: the start's probe,
/// sent without waiting for the answer.
const TPM_PROBE_COMMAND: [u8; 12] = [0x80, 0x01, 0, 0, 0, 12, 0, 0, 0x01, 0x7B, 0, 8];
const INDEX_BITS: u32 = 16;

fn port_key(index: usize, generation: u32) -> u64 {
    (u64::from(generation) << INDEX_BITS) | index as u64
}
/// After a wrong passphrase, unlocking is refused for this many ticks,
/// doubled for each wrong one after it (at most 2^6 times: about a
/// minute) - without keyd stopping to wait: it serves everything else.
const BACKOFF: u64 = 100;
const BACKOFF_DOUBLINGS: u32 = 6;

fn status(error: Error) -> u8 {
    match error {
        Error::Forged => 2,
        Error::WrongKind => 3,
        Error::Length => 4,
        Error::BadName => 5,
        Error::Damaged => 6,
        Error::NoSuch => 7,
        Error::Exists => 8,
        Error::Locked => 9,
        Error::Storage => 10,
        Error::Random => 11,
        Error::Full => 13,
    }
}

struct TaajRandom;

impl Random for TaajRandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error> {
        taaj::random(out).map_err(|_| Error::Random)
    }
}

/// The ring's files, through the file service.
struct Disk(Files);

impl Storage for Disk {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, Error> {
        let mut bytes = Vec::new();
        match self.0.read(path, |piece| bytes.extend_from_slice(piece)) {
            Ok(_) => Ok(Some(bytes)),
            Err(FileError::Refused(Status::NotFound)) => Ok(None),
            Err(_) => Err(Error::Storage),
        }
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        self.0.write(path, bytes).map(|_| ()).map_err(|_| Error::Storage)
    }

    fn remove(&mut self, path: &str) -> Result<(), Error> {
        match self.0.remove(path) {
            Ok(()) | Err(FileError::Refused(Status::NotFound)) => Ok(()),
            Err(_) => Err(Error::Storage),
        }
    }

    fn list(&mut self, directory: &str) -> Result<Vec<String>, Error> {
        let mut names = Vec::new();
        match self.0.list(directory, |name, kind, _| {
            if kind == FileKind::File {
                names.push(String::from(name));
            }
        }) {
            Ok(_) | Err(FileError::Refused(Status::NotFound)) => Ok(names),
            Err(_) => Err(Error::Storage),
        }
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Error> {
        match self.0.make_directory(path) {
            Ok(()) | Err(FileError::Refused(Status::Exists)) => Ok(()),
            Err(_) => Err(Error::Storage),
        }
    }
}

impl Disk {
    /// A user's ring's directory set aside as `NUMBER.retired` (users-4):
    /// an older one removed first (its files, then it). Ok(false) if the
    /// user has no ring.
    fn retire(&mut self, number: u32) -> Result<bool, Error> {
        let directory = keyring::user_directory(number);
        let retired = alloc::format!("{directory}.retired");
        let mut there = false;
        match self.0.list(&directory, |_, _, _| ()) {
            Ok(_) => there = true,
            Err(FileError::Refused(Status::NotFound)) => {}
            Err(_) => return Err(Error::Storage),
        }
        if !there {
            return Ok(false);
        }
        let old = Storage::list(self, &retired)?;
        for name in old {
            Storage::remove(self, &alloc::format!("{retired}/{name}"))?;
        }
        Storage::remove(self, &retired)?;
        self.0.rename(&directory, &retired).map_err(|_| Error::Storage)?;
        Ok(true)
    }
}

/// Which ring a key came from: none (made for the moment), the system's,
/// or a user's (users-4) - closed when that ring is locked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Moment,
    System,
    User(u32),
}

/// What a request channel reaches: "keyring" (keys for the moment),
/// "keyring.admin" (the system ring, and users' sessions made), or a
/// user's session channel (their own ring, users-4).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Plain,
    Admin,
    User(u32),
    /// keyring.volumes (k184-rest-1): the system ring's sealing keys, for
    /// a volume's master key alone.
    Volumes,
    /// keyring.host (hostkey-1, K185 step 7): the system ring's `host.`
    /// signing keys, made the first time, for the machine's sshd.
    Host,
}

/// What a key's channel answers beyond its kind's rule.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Limit {
    /// Everything its kind does.
    None,
    /// Opened on keyring.volumes (k184-rest-1): it unseals a volume's
    /// wrapped master key and nothing else.
    Volume,
    /// Opened on keyring.host (hostkey-1): Sign, Public and Describe, each
    /// thing signed recorded for Fresh.
    Host,
}

/// A user's ring (users-4) and what keyd keeps for it: how many session
/// channels hold it unlocked, and their wrong passwords.
struct UserRing {
    number: u32,
    ring: Ring,
    channels: u32,
    failures: u32,
    not_before: u64,
}

/// A user's session channel: "keyring", for that user's ring alone.
struct Session {
    channel: Handle,
    user: u32,
    generation: u32,
}

/// A key a program holds a channel to.
struct Key {
    channel: Handle,
    kind: Kind,
    secret: Secret,
    /// Its ring, if it is kept or derived from one kept: closed when that
    /// ring is locked.
    origin: Origin,
    /// Which of its slot's keys this is (`port_key`).
    generation: u32,
    /// What its channel answers (keyring.volumes's, keyring.host's).
    limit: Limit,
}

/// Why the TPM's copy did not do what was asked (k182-3).
enum TpmFailed {
    /// The ring's part: locked, no copy (NO_SUCH), a copy damaged or not
    /// this ring's (FORGED).
    Ring(Error),
    /// No TPM: no "tpm" granted, or tpmd silent.
    NoTpm,
    /// The TPM refused, or tpmd could not carry a command: why.
    Tpm(String),
}

impl TpmFailed {
    fn of(error: tpm2::Error) -> TpmFailed {
        if no_tpm(&error) {
            TpmFailed::NoTpm
        } else {
            TpmFailed::Tpm(error.describe())
        }
    }

    /// The answer: the ring's status; FORGED with why for the TPM's
    /// refusal (the PCRs are not what they were); REFUSED for no TPM.
    fn reply(&self, reply: &mut Vec<u8>) {
        match self {
            TpmFailed::Ring(error) => reply.push(status(*error)),
            TpmFailed::NoTpm => {
                reply.push(REFUSED);
                reply.extend_from_slice(b"no TPM answers");
            }
            TpmFailed::Tpm(why) => {
                reply.push(status(Error::Forged));
                reply.extend_from_slice(why.as_bytes());
            }
        }
    }

    fn log(&self, when: &str) {
        match self {
            TpmFailed::Ring(Error::NoSuch) => {}
            TpmFailed::Ring(error) => println!("[keyd] the TPM's copy ({when}): {}", error.describe()),
            TpmFailed::NoTpm => println!("[keyd] the TPM's copy ({when}): no TPM answers"),
            TpmFailed::Tpm(why) => println!("[keyd] the TPM would not unseal the ring's copy ({when}: {why}): the passphrase unlocks it"),
        }
    }
}

struct Keyd {
    port: Handle,
    /// tpmd's "tpm" (startup handle 4), if keyd.service grants it.
    tpm: Option<Handle>,
    ring: Ring,
    disk: Disk,
    /// Room for KEYS_MAX from the start: a Vec that grew would move the
    /// secrets and free the old buffer unwiped.
    keys: Vec<Option<Key>>,
    generation: u32,
    /// Wrong passphrases in a row, and the tick before which unlocking is
    /// refused.
    failures: u32,
    not_before: u64,
    /// The WaitUnlocked not answered yet (K184): each one's answer
    /// channel, the kept key it waits for ("" for none), and whose ring.
    waiters: Vec<(Handle, String, Scope)>,
    /// Users' rings (users-4), and their session channels.
    users: Vec<UserRing>,
    sessions: Vec<Option<Session>>,
    /// What keys opened on keyring.host signed lately, for Fresh
    /// (hostkey-1).
    signed: keyring::fresh::Signed,
}

impl Keyd {
    fn bind(&self, channel: Handle, key: u64) {
        let _ = taaj::port_bind(self.port, channel, key, abi::wait::READY);
    }

    /// `secret` handed out on `channel`; or `channel` closed, if keyd
    /// holds as many keys as it may, or cannot listen to it.
    fn add(&mut self, channel: Handle, kind: Kind, secret: Secret, origin: Origin, limit: Limit) -> Result<(), &'static str> {
        if origin == Origin::Moment && self.keys.iter().flatten().filter(|key| key.origin == Origin::Moment).count() >= MOMENT_MAX {
            let _ = taaj::close(channel);
            return Err("keyd holds as many keys for the moment as it may");
        }
        let index = match self.keys.iter().position(Option::is_none) {
            Some(index) => index,
            None if self.keys.len() < KEYS_MAX => {
                self.keys.push(None);
                self.keys.len() - 1
            }
            None => {
                let _ = taaj::close(channel);
                return Err("keyd holds as many keys as it may");
            }
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        if taaj::port_bind(self.port, channel, port_key(index, generation), abi::wait::READY).is_err() {
            // Unheard, its closing would never be noticed: not handed out.
            let _ = taaj::close(channel);
            return Err("keyd cannot listen to another key's channel");
        }
        self.keys[index] = Some(Key { channel, kind, secret, origin, generation, limit });
        Ok(())
    }

    /// The key in slot `index` let go of: its channel closed, its secret
    /// wiped (Secret's drop).
    fn drop_key(&mut self, index: usize) {
        if let Some(key) = self.keys[index].take() {
            let _ = taaj::port_unbind(self.port, port_key(index, key.generation));
            let _ = taaj::close(key.channel);
        }
    }

    /// Every channel to a key from `origin`'s ring closed: how many.
    fn drop_keys_of(&mut self, origin: Origin) -> usize {
        let mut closed = 0;
        for index in 0..self.keys.len() {
            if self.keys[index].as_ref().is_some_and(|key| key.origin == origin) {
                self.drop_key(index);
                closed += 1;
            }
        }
        closed
    }

    /// The ring a request on `scope` is about - the system's, or the
    /// user's whose session channel it came on - and the disk. None only
    /// if that user has no entry, which a session channel held never
    /// lets happen; the system's ring is never given instead.
    fn parts(&mut self, scope: Scope) -> Option<(&mut Ring, &mut Disk)> {
        let ring = match scope {
            Scope::User(number) => &mut self.users.iter_mut().find(|user| user.number == number)?.ring,
            _ => &mut self.ring,
        };
        Some((ring, &mut self.disk))
    }

    fn origin_of(scope: Scope) -> Origin {
        match scope {
            Scope::User(number) => Origin::User(number),
            _ => Origin::System,
        }
    }

    /// User `number`'s entry, made if there is none - room made by
    /// forgetting one that holds nothing (no channel, no wait running).
    fn user(&mut self, number: u32) -> Option<usize> {
        if let Some(at) = self.users.iter().position(|user| user.number == number) {
            return Some(at);
        }
        if self.users.len() >= USERS_MAX {
            let now = taaj::ticks();
            let idle = self.users.iter().position(|user| user.channels == 0 && user.not_before <= now)?;
            self.users.swap_remove(idle);
        }
        self.users.push(UserRing { number, ring: Ring::of_user(number), channels: 0, failures: 0, not_before: 0 });
        Some(self.users.len() - 1)
    }

    /// `channel` made user `number`'s session channel; or closed, if
    /// keyd holds as many as it may or cannot listen to it.
    fn add_session(&mut self, channel: Handle, number: u32) -> Result<(), &'static str> {
        let index = match self.sessions.iter().position(Option::is_none) {
            Some(index) => index,
            None if self.sessions.len() < SESSIONS_MAX => {
                self.sessions.push(None);
                self.sessions.len() - 1
            }
            None => {
                let _ = taaj::close(channel);
                return Err("keyd holds as many sessions as it may");
            }
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        if taaj::port_bind(self.port, channel, SESSION_BIT | port_key(index, generation), abi::wait::READY).is_err() {
            let _ = taaj::close(channel);
            return Err("keyd cannot listen to another session's channel");
        }
        self.sessions[index] = Some(Session { channel, user: number, generation });
        if let Some(user) = self.users.iter_mut().find(|user| user.number == number) {
            user.channels += 1;
        }
        Ok(())
    }

    /// Session channel `index` let go of: and, if it was its user's last,
    /// their ring locked and every channel to a key from it closed.
    fn drop_session(&mut self, index: usize) {
        let Some(session) = self.sessions[index].take() else { return };
        let _ = taaj::port_unbind(self.port, SESSION_BIT | port_key(index, session.generation));
        let _ = taaj::close(session.channel);
        let Some(at) = self.users.iter().position(|user| user.number == session.user) else { return };
        self.users[at].channels = self.users[at].channels.saturating_sub(1);
        if self.users[at].channels == 0 {
            self.users[at].ring.lock();
            let closed = self.drop_keys_of(Origin::User(session.user));
            println!("[keyd] user {}'s ring locked: their last session let go of it; {closed} channels to its keys closed", session.user);
            self.forget_waiters_of(Scope::User(session.user));
        }
    }

    /// The waits on a user's ring (users-4) let go of: it is locked.
    fn forget_waiters_of(&mut self, scope: Scope) {
        self.waiters.retain(|&(answer, _, of)| {
            if of == scope {
                let _ = taaj::close(answer);
            }
            of != scope
        });
    }

    /// A request on keyring.hibernate (keyd-hibernate-1, K245). Init
    /// holds this channel's sending end alone and hands a copy to the
    /// one `hibernate` run it starts, so whoever asks here is that run:
    /// - Hibernate: the image's key for its salt, from the system ring,
    ///   while unlocked;
    /// - HibernateUser (k245-keyd-1): the same from user N's own ring,
    ///   while they have a session - an image of their session, which
    ///   only their log-in opens;
    /// - WaitUser (k245-keyd-1): answered when user N's ring is unlocked,
    ///   at their log-in - `answer` kept until then (true returned).
    /// A key is put in the answer only, wiped from it after the send (the
    /// loop below), and never logged.
    fn hibernate(&mut self, message: &[u8], answer: Option<Handle>, reply: &mut Vec<u8>) -> bool {
        match protocol::Request::decode(message) {
            Some(protocol::Request::Hibernate(protocol::Hibernate { salt })) => match self.ring.hibernate_key::<Chosen>(salt) {
                Ok(key) => {
                    reply.push(OK);
                    reply.extend_from_slice(key.bytes());
                }
                Err(error) => reply.push(status(error)),
            },
            Some(protocol::Request::HibernateUser(protocol::HibernateUser { salt, user })) => {
                // A user with no entry has no session: their ring is locked.
                let key = match self.parts(Scope::User(user)) {
                    Some((ring, _)) => ring.hibernate_key::<Chosen>(salt),
                    None => Err(Error::Locked),
                };
                match key {
                    Ok(key) => {
                        reply.push(OK);
                        reply.extend_from_slice(key.bytes());
                    }
                    Err(error) => reply.push(status(error)),
                }
            }
            Some(protocol::Request::WaitUser(protocol::WaitUser { user })) => {
                if self.waited_for("", Scope::User(user)) {
                    reply.push(OK);
                } else {
                    self.waiters.retain(|&(waiting, _, _)| {
                        let gone = gone(waiting);
                        if gone {
                            let _ = taaj::close(waiting);
                        }
                        !gone
                    });
                    match answer {
                        Some(answer) if self.waiters.len() < WAITERS_MAX => {
                            println!("[keyd] a resume waits for user {user}'s log-in");
                            self.waiters.push((answer, String::new(), Scope::User(user)));
                            return true;
                        }
                        _ => {
                            reply.push(REFUSED);
                            reply.extend_from_slice(b"as many waiting as keyd keeps");
                        }
                    }
                }
            }
            _ => {
                reply.push(REFUSED);
                reply.extend_from_slice(b"only hibernation keys, and waiting for a user, are asked on this channel");
            }
        }
        false
    }

    /// Whether a WaitUnlocked for `name` is answered now: the ring
    /// unlocked, and a key kept by that name if one is named.
    fn waited_for(&mut self, name: &str, scope: Scope) -> bool {
        let Some((ring, disk)) = self.parts(scope) else { return false };
        ring.is_unlocked() && (name.is_empty() || ring.names(disk).is_ok_and(|names| names.iter().any(|kept| kept == name)))
    }

    /// The waiters whose wait is over answered OK (after an unlock, or a
    /// key kept); those whose client let go of the answer forgotten.
    fn wake(&mut self) {
        let waiters = core::mem::take(&mut self.waiters);
        for (answer, name, scope) in waiters {
            if self.waited_for(&name, scope) {
                let _ = taaj::send(answer, &[OK], &[]);
                let _ = taaj::close(answer);
            } else if gone(answer) {
                let _ = taaj::close(answer);
            } else {
                self.waiters.push((answer, name, scope));
            }
        }
    }

    /// A request on "keyring", "keyring.admin" or a user's session channel
    /// (`scope`): true if its answer channel was kept, to be answered
    /// later (WaitUnlocked).
    fn request(&mut self, scope: Scope, message: &[u8], handles: &[Handle], reply: &mut Vec<u8>) -> bool {
        let admin = scope == Scope::Admin;
        // Kept keys: the system ring's on keyring.admin, the user's own on
        // their session channel; none on "keyring".
        let keeps = scope != Scope::Plain;
        let origin = Self::origin_of(scope);
        let key_channel = handles.get(1).copied();
        let mut used_key = false;
        let mut kept_answer = false;
        let mut woken = false;
        if scope == Scope::Volumes
            && !matches!(
                protocol::Request::decode(message),
                Some(
                    protocol::Request::Ping(_)
                        | protocol::Request::Version(_)
                        | protocol::Request::State(_)
                        | protocol::Request::WaitUnlocked(_)
                        | protocol::Request::Open(_)
                        | protocol::Request::UnwrapVolume(_)
                )
            )
        {
            reply.push(REFUSED);
            reply.extend_from_slice(b"not a request on keyring.volumes: it opens a volume's sealing key or keyd-volume slot, and waits for the ring, alone");
            if let Some(channel) = key_channel {
                let _ = taaj::close(channel);
            }
            return false;
        }
        // keyring.host (hostkey-1): a host key opened, and the wait for the
        // ring; nothing else - not Make, List, Forget or the rest of
        // keyring.admin's.
        if scope == Scope::Host
            && !matches!(
                protocol::Request::decode(message),
                Some(protocol::Request::Ping(_) | protocol::Request::Version(_) | protocol::Request::State(_) | protocol::Request::WaitUnlocked(_) | protocol::Request::Open(_))
            )
        {
            reply.push(REFUSED);
            reply.extend_from_slice(b"not a request on keyring.host: it opens the machine's host keys, and waits for the ring, alone");
            if let Some(channel) = key_channel {
                let _ = taaj::close(channel);
            }
            return false;
        }
        match protocol::Request::decode(message) {
            Some(protocol::Request::Ping(_)) => reply.push(OK),
            Some(protocol::Request::Version(_)) => {
                reply.push(OK);
                reply.extend_from_slice(&protocol::VERSION.to_le_bytes());
            }
            Some(protocol::Request::State(_)) => {
                let unlocked = self.parts(scope).is_some_and(|(ring, _)| ring.is_unlocked());
                reply.push(OK);
                reply.extend_from_slice(if unlocked { b"unlocked" } else { b"locked" });
            }
            Some(protocol::Request::Make(protocol::Make { kind, name })) if key_channel.is_some() && (keeps || name.is_empty()) => {
                let made = match (Kind::from_u8(kind), self.parts(scope)) {
                    (None, _) => Err(Error::WrongKind),
                    (Some(kind), _) if name.is_empty() => keyring::make_for(kind, &mut TaajRandom).map(|secret| (kind, secret, Origin::Moment)),
                    (Some(_), None) => Err(Error::Locked),
                    (Some(kind), Some((ring, disk))) => ring.make_kept::<Chosen>(name, kind, disk, &mut TaajRandom).map(|secret| (kind, secret, origin)),
                };
                used_key = self.handed(made, key_channel, reply);
                if used_key && !name.is_empty() {
                    println!("[keyd] made {}, a {} key{}", name, Kind::from_u8(kind).map_or("?", Kind::name), Self::whose(scope));
                    woken = true;
                }
            }
            Some(protocol::Request::Import(protocol::Import { kind, name, secret })) if keeps => {
                let imported = match (Kind::from_u8(kind), <[u8; 32]>::try_from(secret), self.parts(scope)) {
                    (None, _, _) => Err(Error::WrongKind),
                    (_, Err(_), _) => Err(Error::Length),
                    (_, _, None) => Err(Error::Locked),
                    (Some(kind), Ok(bytes), Some((ring, disk))) => {
                        let secret = Secret::new(bytes);
                        ring.import_kept::<Chosen>(name, kind, &secret, disk, &mut TaajRandom)
                    }
                };
                match imported {
                    Ok(()) => {
                        println!("[keyd] imported {}, a {} key{}", name, Kind::from_u8(kind).map_or("?", Kind::name), Self::whose(scope));
                        reply.push(OK);
                        woken = true;
                    }
                    Err(error) => reply.push(status(error)),
                }
            }
            Some(protocol::Request::WaitUnlocked(protocol::WaitUnlocked { name })) => {
                if !keeps && !name.is_empty() {
                    reply.push(REFUSED);
                    reply.extend_from_slice(b"waiting for a kept key by name is keyring.admin's");
                } else if self.waited_for(name, scope) {
                    reply.push(OK);
                } else {
                    // Room made by forgetting those whose client let go.
                    self.waiters.retain(|&(answer, _, _)| {
                        let gone = gone(answer);
                        if gone {
                            let _ = taaj::close(answer);
                        }
                        !gone
                    });
                    let plain = self.waiters.iter().filter(|&&(_, _, scope)| scope == Scope::Plain).count();
                    match handles.first() {
                        Some(&answer) if self.waiters.len() < WAITERS_MAX && (scope != Scope::Plain || plain < PLAIN_WAITERS_MAX) => {
                            self.waiters.push((answer, String::from(name), scope));
                            kept_answer = true;
                        }
                        _ => {
                            reply.push(REFUSED);
                            reply.extend_from_slice(b"as many waiting as keyd keeps");
                        }
                    }
                }
            }
            Some(protocol::Request::Open(protocol::Open { name })) if key_channel.is_some() && scope == Scope::Host => {
                used_key = self.open_host_key(name, key_channel, reply);
            }
            Some(protocol::Request::Open(protocol::Open { name })) if key_channel.is_some() && keeps => {
                let volumes = scope == Scope::Volumes;
                let opened = match self.parts(scope) {
                    Some((ring, disk)) => ring.open_kept::<Chosen>(name, disk).map(|(kind, secret)| (kind, secret, origin)),
                    None => Err(Error::Locked),
                };
                // keyring.volumes: a sealing key alone - a volume's slot is
                // wrapped by one (the secret wiped by its drop).
                let opened = opened.and_then(|(kind, secret, origin)| if volumes && kind != Kind::Seal { Err(Error::WrongKind) } else { Ok((kind, secret, origin)) });
                used_key = self.handed_as(opened, key_channel, reply, if volumes { Limit::Volume } else { Limit::None });
            }
            Some(protocol::Request::List(_)) if keeps => match self.parts(scope).map(|(ring, disk)| ring.names(disk)) {
                Some(Ok(names)) => {
                    reply.push(OK);
                    for name in names {
                        reply.extend_from_slice(name.as_bytes());
                        reply.push(b'\n');
                    }
                }
                Some(Err(error)) => reply.push(status(error)),
                None => reply.push(LOCKED),
            },
            Some(protocol::Request::Forget(protocol::Forget { name })) if keeps => match self.parts(scope).map(|(ring, disk)| ring.forget(name, disk)) {
                Some(Ok(())) => {
                    println!("[keyd] forgot {}{}", name, Self::whose(scope));
                    reply.push(OK);
                }
                Some(Err(error)) => reply.push(status(error)),
                None => reply.push(LOCKED),
            },
            Some(protocol::Request::Unlock(protocol::Unlock { passphrase })) if admin => {
                let now = taaj::ticks();
                if now < self.not_before {
                    reply.push(REFUSED);
                    reply.extend_from_slice(b"too soon after a wrong passphrase");
                } else {
                    match self.ring.unlock::<Chosen>(passphrase, &mut self.disk, &mut TaajRandom) {
                        Ok(how) => {
                            self.failures = 0;
                            reply.push(if how == Unlocked::Made { MADE } else { OK });
                            println!("[keyd] unlocked{}", if how == Unlocked::Made { ": a new ring made" } else { "" });
                            woken = true;
                            self.tpm_check_copy();
                        }
                        Err(error) => {
                            if error == Error::Forged {
                                self.not_before = taaj::ticks() + (BACKOFF << self.failures.min(BACKOFF_DOUBLINGS));
                                self.failures = self.failures.saturating_add(1);
                                println!("[keyd] a wrong passphrase ({} in a row)", self.failures);
                            }
                            reply.push(status(error));
                        }
                    }
                }
            }
            Some(protocol::Request::Lock(_)) if admin => {
                self.ring.lock();
                let closed = self.drop_keys_of(Origin::System);
                println!("[keyd] locked: {closed} channels to kept keys closed");
                reply.push(OK);
            }
            Some(protocol::Request::Session(protocol::Session { user, password })) if admin => {
                match key_channel {
                    Some(channel) => {
                        used_key = true;
                        woken = self.session(user, password, channel, reply);
                    }
                    None => reply.push(REFUSED),
                }
            }
            Some(protocol::Request::TpmSeal(_)) if admin => match self.tpm_seal() {
                Ok(()) => {
                    println!("[keyd] the ring's master key sealed to the TPM (PCRs 0, 7, 9)");
                    reply.push(OK);
                }
                Err(failed) => {
                    failed.log("sealing");
                    failed.reply(reply);
                }
            },
            Some(protocol::Request::TpmForget(_)) if admin => match self.ring.forget_tpm_copy(&mut self.disk) {
                Ok(true) => {
                    println!("[keyd] the TPM's copy forgotten: the passphrase alone unlocks the ring");
                    reply.push(OK);
                }
                Ok(false) => reply.push(NO_SUCH),
                Err(error) => reply.push(status(error)),
            },
            Some(protocol::Request::TpmUnlock(_)) if admin => match self.tpm_unlock() {
                Ok(()) => {
                    println!("[keyd] unlocked by the TPM");
                    reply.push(OK);
                    woken = true;
                }
                Err(failed) => {
                    failed.log("asked");
                    failed.reply(reply);
                }
            },
            Some(protocol::Request::Rewrap(protocol::Rewrap { user, password })) if admin => self.rewrap(user, password, reply),
            Some(protocol::Request::VolumeKey(protocol::VolumeKey { user, volume })) if admin => self.volume_key(user, volume, reply),
            Some(protocol::Request::Retire(protocol::Retire { user })) if admin => self.retire(user, reply),
            Some(protocol::Request::WrapVolume(protocol::WrapVolume { volume, master })) if admin => self.wrap_volume(volume, master, reply),
            Some(protocol::Request::UnwrapVolume(protocol::UnwrapVolume { volume, wrapped })) if admin || scope == Scope::Volumes => self.unwrap_volume(volume, wrapped, reply),
            Some(protocol::Request::Fresh(protocol::Fresh { hash })) if admin => {
                if hash.is_empty() || hash.len() > keyring::fresh::HASH_MAX {
                    reply.push(status(Error::Length));
                } else if self.signed.fresh(hash, taaj::ticks()) {
                    reply.push(OK);
                } else {
                    reply.push(NO_SUCH);
                }
            }
            Some(_) => {
                reply.push(REFUSED);
                reply.extend_from_slice(match scope {
                    Scope::Admin => b"not a request on keyring.admin",
                    Scope::Plain => b"not a request on keyring: kept keys, and the ring, are keyring.admin's",
                    Scope::User(_) => b"not a request on a session's keyring: its ring is unlocked and locked with the session",
                    // Refused above already.
                    Scope::Volumes => b"not a request on keyring.volumes",
                    Scope::Host => b"not a request on keyring.host",
                });
            }
            None => reply.push(REFUSED),
        }
        if !used_key {
            if let Some(channel) = key_channel {
                let _ = taaj::close(channel);
            }
        }
        if woken {
            self.wake();
        }
        kept_answer
    }

    /// The TPM, through tpmd, if keyd.service grants "tpm".
    fn tpm(&self) -> Result<Tpm<Service>, TpmFailed> {
        let handle = self.tpm.ok_or(TpmFailed::NoTpm)?;
        Ok(Tpm::new(Service { handle, wait: TPM_WAIT }))
    }

    /// The system ring unlocked by the TPM's copy (k182-3).
    fn tpm_unlock(&mut self) -> Result<(), TpmFailed> {
        let copy = self.ring.tpm_copy(&mut self.disk).map_err(TpmFailed::Ring)?.ok_or(TpmFailed::Ring(Error::NoSuch))?;
        let sealed = tpm2::Sealed::from_bytes(&copy.sealed).map_err(|_| TpmFailed::Ring(Error::Damaged))?;
        let mut bytes = self.tpm()?.unseal(&sealed).map_err(TpmFailed::of)?;
        let key = if bytes.len() == 32 { Secret::of(&bytes) } else { None };
        crypto::ct::wipe(&mut bytes);
        let key = key.ok_or(TpmFailed::Ring(Error::Damaged))?;
        self.ring.unlock_by_tpm::<Chosen>(&key, &copy, &mut self.disk).map_err(TpmFailed::Ring)
    }

    /// The unlocked system ring's master key kept by the TPM: a new random
    /// key sealed to TPM_PCRS as they are, the master key wrapped under it.
    fn tpm_seal(&mut self) -> Result<(), TpmFailed> {
        if !self.ring.is_unlocked() {
            return Err(TpmFailed::Ring(Error::Locked));
        }
        let mut tpm = self.tpm()?;
        let key = keyring::make_for(Kind::Seal, &mut TaajRandom).map_err(TpmFailed::Ring)?;
        let sealed = tpm.seal(key.bytes(), &TPM_PCRS).map_err(TpmFailed::of)?;
        self.ring.keep_tpm_copy::<Chosen>(&key, &sealed.to_bytes(), &mut self.disk, &mut TaajRandom).map_err(TpmFailed::Ring)
    }

    /// After a passphrase unlock of the system ring: if there is a TPM
    /// copy and a TPM, the copy must unseal to this ring's master key -
    /// if the PCRs changed (a new kernel), or the copy is not this ring's,
    /// it is sealed again to the PCRs as they are now.
    fn tpm_check_copy(&mut self) {
        let Ok(Some(copy)) = self.ring.tpm_copy(&mut self.disk) else { return };
        let Ok(mut tpm) = self.tpm() else { return };
        let why = match tpm2::Sealed::from_bytes(&copy.sealed).map_err(|_| TpmFailed::Ring(Error::Damaged)).and_then(|sealed| tpm.unseal(&sealed).map_err(TpmFailed::of)) {
            Ok(mut bytes) => {
                let key = if bytes.len() == 32 { Secret::of(&bytes) } else { None };
                crypto::ct::wipe(&mut bytes);
                match key.map(|key| self.ring.tpm_copy_matches::<Chosen>(&key, &copy, &mut self.disk)) {
                    Some(Ok(true)) => return,
                    _ => "it is not this ring's",
                }
            }
            // No TPM answering: the copy is left for when there is.
            Err(TpmFailed::NoTpm) => return,
            Err(TpmFailed::Tpm(_)) => "the TPM would not unseal it: the PCRs changed",
            Err(TpmFailed::Ring(_)) => "it is damaged",
        };
        match self.tpm_seal() {
            Ok(()) => println!("[keyd] the TPM's copy sealed again ({why}), to PCRs 0, 7, 9 as they are now"),
            Err(failed) => failed.log("sealed again"),
        }
    }

    /// For the log: whose ring, if a user's. The number, never a name.
    fn whose(scope: Scope) -> String {
        match scope {
            Scope::User(number) => alloc::format!(", in user {number}'s ring"),
            _ => String::new(),
        }
    }

    /// Session (users-4): user `number`'s ring unlocked with `password`, or
    /// made with it, and `channel` made their session channel - else
    /// closed. Their own backoff after a wrong password, as Unlock's.
    /// True if a ring was unlocked (waiters to wake).
    fn session(&mut self, number: u32, password: &[u8], channel: Handle, reply: &mut Vec<u8>) -> bool {
        let Some(at) = self.user(number) else {
            let _ = taaj::close(channel);
            reply.push(REFUSED);
            reply.extend_from_slice(b"keyd keeps as many users' rings as it may");
            return false;
        };
        let now = taaj::ticks();
        if now < self.users[at].not_before {
            let _ = taaj::close(channel);
            reply.push(REFUSED);
            reply.extend_from_slice(b"too soon after a wrong password");
            return false;
        }
        let user = &mut self.users[at];
        match user.ring.unlock::<Chosen>(password, &mut self.disk, &mut TaajRandom) {
            Ok(how) => {
                user.failures = 0;
                match self.add_session(channel, number) {
                    Ok(()) => {
                        reply.push(if how == Unlocked::Made { MADE } else { OK });
                        println!("[keyd] user {number}'s session: their ring {}", if how == Unlocked::Made { "made" } else { "unlocked" });
                        true
                    }
                    Err(why) => {
                        // add_session closed it. A ring no channel holds
                        // is not left unlocked.
                        if let Some(user) = self.users.iter_mut().find(|user| user.number == number) {
                            if user.channels == 0 {
                                user.ring.lock();
                            }
                        }
                        reply.push(REFUSED);
                        reply.extend_from_slice(why.as_bytes());
                        false
                    }
                }
            }
            Err(error) => {
                let _ = taaj::close(channel);
                if error == Error::Forged {
                    user.not_before = now + (BACKOFF << user.failures.min(BACKOFF_DOUBLINGS));
                    user.failures = user.failures.saturating_add(1);
                    println!("[keyd] user {number}'s session: a wrong password ({} in a row)", user.failures);
                }
                reply.push(status(error));
                false
            }
        }
    }

    /// Rewrap (users-4): user `number`'s ring wrapped under `password`,
    /// while a session of theirs holds it unlocked.
    fn rewrap(&mut self, number: u32, password: &[u8], reply: &mut Vec<u8>) {
        let at = self.users.iter().position(|user| user.number == number);
        match at.map(|at| &self.users[at].ring) {
            Some(ring) if ring.is_unlocked() => match ring.rewrap::<Chosen>(password, &mut self.disk, &mut TaajRandom) {
                Ok(()) => {
                    println!("[keyd] user {number}'s ring wrapped under their new password");
                    reply.push(OK);
                }
                Err(error) => reply.push(status(error)),
            },
            _ => match Ring::of_user(number).exists(&mut self.disk) {
                Ok(true) => reply.push(LOCKED),
                Ok(false) => reply.push(NO_SUCH),
                Err(error) => reply.push(status(error)),
            },
        }
    }

    /// VolumeKey (k184-2): the key user `number`'s files on the TaajFS
    /// volume `volume` are sealed with, while their ring is unlocked. In
    /// the answer only (wiped after the send), never logged.
    fn volume_key(&mut self, number: u32, volume: &[u8], reply: &mut Vec<u8>) {
        let at = self.users.iter().position(|user| user.number == number);
        match at.map(|at| &self.users[at].ring) {
            Some(ring) if ring.is_unlocked() => match ring.volume_key::<Chosen>(volume) {
                Ok(key) => {
                    reply.push(OK);
                    reply.extend_from_slice(key.bytes());
                }
                Err(error) => reply.push(status(error)),
            },
            _ => match Ring::of_user(number).exists(&mut self.disk) {
                Ok(true) => reply.push(LOCKED),
                Ok(false) => reply.push(NO_SUCH),
                Err(error) => reply.push(status(error)),
            },
        }
    }

    /// WrapVolume (k184-rest-2): a new volume's `master` key wrapped for
    /// the volume `volume` under the system ring's key derived for it - a
    /// `keyd-volume` slot. The derived key lives for this request alone
    /// (a Secret, wiped when dropped); the request's bytes are wiped by
    /// the loop after.
    fn wrap_volume(&mut self, volume: &[u8], master: &[u8], reply: &mut Vec<u8>) {
        if master.len() != 32 {
            reply.push(status(Error::Length));
            return;
        }
        let wrapped = self.ring.volume_wrap_key::<Chosen>(volume).and_then(|key| keyring::seal::<Chosen>(&key, &[taaj::sealed::WRAP_AAD, volume].concat(), master, &mut TaajRandom));
        match wrapped {
            Ok(wrapped) => {
                println!("[keyd] a keyd-volume slot wrapped for a new volume");
                reply.push(OK);
                reply.extend_from_slice(&wrapped);
            }
            Err(error) => reply.push(status(error)),
        }
    }

    /// UnwrapVolume (k184-rest-2): a `keyd-volume` slot's master key, for
    /// mnt to mount the volume. FORGED if this ring did not wrap it for
    /// this volume. Never logged; wiped from the reply after the send.
    fn unwrap_volume(&mut self, volume: &[u8], wrapped: &[u8], reply: &mut Vec<u8>) {
        if wrapped.len() != taajfs::seal::WRAPPED_SIZE {
            reply.push(status(Error::Length));
            return;
        }
        let opened = self.ring.volume_wrap_key::<Chosen>(volume).and_then(|key| keyring::open::<Chosen>(&key, &[taaj::sealed::WRAP_AAD, volume].concat(), wrapped));
        match opened {
            Ok(mut master) if master.len() == 32 => {
                reply.push(OK);
                reply.extend_from_slice(&master);
                crypto::ct::wipe(&mut master);
            }
            Ok(mut other) => {
                crypto::ct::wipe(&mut other);
                reply.push(status(Error::Length));
            }
            Err(error) => reply.push(status(error)),
        }
    }

    /// Retire (users-4): user `number`'s sessions and keys closed, their
    /// ring locked and forgotten here, and its directory set aside.
    fn retire(&mut self, number: u32, reply: &mut Vec<u8>) {
        for index in 0..self.sessions.len() {
            if self.sessions[index].as_ref().is_some_and(|session| session.user == number) {
                self.drop_session(index);
            }
        }
        if let Some(at) = self.users.iter().position(|user| user.number == number) {
            self.users[at].ring.lock();
            self.users.swap_remove(at);
        }
        self.drop_keys_of(Origin::User(number));
        self.forget_waiters_of(Scope::User(number));
        match self.disk.retire(number) {
            Ok(true) => {
                println!("[keyd] user {number}'s ring set aside, as /var/keys/users/{number}.retired");
                reply.push(OK);
            }
            Ok(false) => reply.push(NO_SUCH),
            Err(_) => reply.push(STORAGE),
        }
    }

    /// A made, opened or derived key handed out on `channel`, and the
    /// answer said: whether the channel is now the key's.
    /// keyring.host's Open (hostkey-1): the system ring's signing key
    /// `name`, which must start "host.", made the first time it is asked
    /// for - the machine's host key, kept from then on. Its channel signs,
    /// gives its public key and says what it is, and nothing else; each
    /// thing it signs is kept for Fresh. Whether the key was handed out
    /// (its channel used).
    fn open_host_key(&mut self, name: &str, channel: Option<Handle>, reply: &mut Vec<u8>) -> bool {
        if !name.starts_with("host.") || !keyring::valid_name(name) {
            reply.push(status(Error::BadName));
            reply.extend_from_slice(b"keyring.host opens only keys named host. and more");
            return false;
        }
        let Some((ring, disk)) = self.parts(Scope::Host) else {
            reply.push(LOCKED);
            return false;
        };
        let mut made = false;
        let opened = match ring.open_kept::<Chosen>(name, disk) {
            Err(Error::NoSuch) => {
                made = true;
                ring.make_kept::<Chosen>(name, Kind::Sign, disk, &mut TaajRandom).map(|secret| (Kind::Sign, secret))
            }
            other => other,
        };
        // A host key signs SSH key exchanges alone: Ed25519.
        let opened = opened.and_then(|(kind, secret)| if kind == Kind::Sign { Ok((kind, secret, Origin::System)) } else { Err(Error::WrongKind) });
        let handed = self.handed_as(opened, channel, reply, Limit::Host);
        if handed && made {
            println!("[keyd] made {name}, the machine's host key");
        }
        handed
    }

    fn handed(&mut self, made: Result<(Kind, Secret, Origin), Error>, channel: Option<Handle>, reply: &mut Vec<u8>) -> bool {
        self.handed_as(made, channel, reply, Limit::None)
    }

    /// As `handed`, the key's channel limited by `limit` (opened on
    /// keyring.volumes or keyring.host).
    fn handed_as(&mut self, made: Result<(Kind, Secret, Origin), Error>, channel: Option<Handle>, reply: &mut Vec<u8>, limit: Limit) -> bool {
        let Some(channel) = channel else {
            reply.push(REFUSED);
            return false;
        };
        match made {
            Ok((kind, secret, origin)) => match self.add(channel, kind, secret, origin, limit) {
                Ok(()) => {
                    reply.push(OK);
                    reply.push(kind as u8);
                    true
                }
                Err(why) => {
                    // add closed it already.
                    reply.push(REFUSED);
                    reply.extend_from_slice(why.as_bytes());
                    true
                }
            },
            Err(error) => {
                reply.push(status(error));
                false
            }
        }
    }

    /// A request on the channel of the key in slot `index`.
    fn use_key(&mut self, index: usize, message: &[u8], handles: &[Handle], reply: &mut Vec<u8>) {
        let Some(key) = self.keys[index].as_ref() else { return };
        let (kind, origin, limit) = (key.kind, key.origin, key.limit);
        let new_channel = handles.get(1).copied();
        // Opened on keyring.volumes (k184-rest-1): Unseal with a volume's
        // AAD, and Describe; nothing else, so mnt cannot open what else
        // the key sealed, or seal with it.
        if limit == Limit::Volume {
            let allowed = match protocol::Request::decode(message) {
                Some(protocol::Request::Unseal(protocol::Unseal { aad, .. })) => is_volume_aad(aad),
                Some(protocol::Request::Describe(_)) => true,
                _ => false,
            };
            if !allowed {
                reply.push(REFUSED);
                reply.extend_from_slice(b"a key opened on keyring.volumes unseals a volume's master key alone");
                if let Some(channel) = new_channel {
                    let _ = taaj::close(channel);
                }
                return;
            }
        }
        // Opened on keyring.host (hostkey-1): Sign, Public and Describe;
        // what it signs kept for Fresh.
        if limit == Limit::Host {
            match protocol::Request::decode(message) {
                Some(protocol::Request::Sign(protocol::Sign { data })) => self.signed.record(data, taaj::ticks()),
                Some(protocol::Request::Public(_) | protocol::Request::Describe(_)) => {}
                _ => {
                    reply.push(REFUSED);
                    reply.extend_from_slice(b"a key opened on keyring.host signs, and says its public key, alone");
                    if let Some(channel) = new_channel {
                        let _ = taaj::close(channel);
                    }
                    return;
                }
            }
        }
        let Some(key) = self.keys[index].as_ref() else { return };
        let result: Result<Vec<u8>, Error> = match protocol::Request::decode(message) {
            Some(protocol::Request::Seal(protocol::Seal { aad, data })) if kind == Kind::Seal => keyring::seal::<Chosen>(&key.secret, aad, data, &mut TaajRandom),
            Some(protocol::Request::Unseal(protocol::Unseal { aad, sealed })) if kind == Kind::Seal => keyring::open::<Chosen>(&key.secret, aad, sealed),
            Some(protocol::Request::Sign(protocol::Sign { data })) if kind == Kind::Sign => Ok(keyring::sign::<Chosen>(&key.secret, data).to_vec()),
            Some(protocol::Request::Public(_)) if matches!(kind, Kind::Sign | Kind::SignHybrid) => keyring::public_key::<Chosen>(&key.secret, kind),
            // keyring-pq-1: a block of docs/signatures.md, by either kind
            // of signing key - a sign-hybrid key signs only these.
            Some(protocol::Request::SignBlock(protocol::SignBlock { context, digest })) if matches!(kind, Kind::Sign | Kind::SignHybrid) => {
                keyring::sign_block::<Chosen>(&key.secret, kind, context.as_bytes(), digest, &mut TaajRandom)
            }
            Some(protocol::Request::Describe(_)) => Ok([kind as u8, (origin != Origin::Moment) as u8].to_vec()),
            Some(protocol::Request::Derive(protocol::Derive { kind: wanted, context })) if kind == Kind::Derive && new_channel.is_some() => {
                let derived = Kind::from_u8(wanted)
                    .ok_or(Error::WrongKind)
                    .and_then(|wanted| keyring::derive::<Chosen>(&key.secret, wanted, context).map(|secret| (wanted, secret, origin)));
                // `handed` answers, and closes the channel if it is not
                // the new key's.
                if !self.handed(derived, new_channel, reply) {
                    if let Some(channel) = new_channel {
                        let _ = taaj::close(channel);
                    }
                }
                return;
            }
            Some(
                protocol::Request::Seal(_) | protocol::Request::Unseal(_) | protocol::Request::Sign(_) | protocol::Request::Public(_) | protocol::Request::Derive(_) | protocol::Request::SignBlock(_),
            ) => {
                Err(Error::WrongKind)
            }
            _ => {
                reply.push(REFUSED);
                reply.extend_from_slice(b"not a request on a key's channel");
                if let Some(channel) = new_channel {
                    let _ = taaj::close(channel);
                }
                return;
            }
        };
        // Only Derive takes a second handle.
        if let Some(channel) = new_channel {
            let _ = taaj::close(channel);
        }
        match result {
            Ok(mut bytes) => {
                reply.push(OK);
                reply.extend_from_slice(&bytes);
                crypto::ct::wipe(&mut bytes);
            }
            Err(error) => reply.push(status(error)),
        }
    }
}

/// Whether the client that gave `answer` let go of its end.
/// Whether `aad` is a volume's wrapped master key's: WRAP_AAD, then the
/// 16 bytes of a volume id (`taaj::sealed::aad`).
fn is_volume_aad(aad: &[u8]) -> bool {
    aad.len() == taaj::sealed::WRAP_AAD.len() + 16 && aad.starts_with(taaj::sealed::WRAP_AAD)
}

fn gone(answer: Handle) -> bool {
    let mut nothing = [0u8; 1];
    matches!(taaj::poll(&[answer]), Ok(Some(_))) && taaj::receive(answer, &mut nothing, &mut []).is_err()
}

fn main() -> i64 {
    let (Some(requests), Some(admin), Some(files)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[keyd] started without its channels");
        return 1;
    };
    let Ok(port) = taaj::port_create() else {
        println!("[keyd] no port");
        return 2;
    };
    let mut keyd = Keyd {
        port,
        tpm: taaj::startup_handle(4),
        ring: Ring::new(),
        disk: Disk(Files::new(files)),
        keys: Vec::with_capacity(KEYS_MAX),
        generation: 0,
        failures: 0,
        not_before: 0,
        waiters: Vec::with_capacity(WAITERS_MAX),
        users: Vec::with_capacity(USERS_MAX),
        sessions: Vec::with_capacity(SESSIONS_MAX),
        signed: keyring::fresh::Signed::new(keyring::fresh::FRESH_SECONDS * abi::TICKS_PER_SECOND),
    };
    keyd.bind(requests, REQUESTS);
    keyd.bind(admin, ADMIN);
    // keyring.hibernate (keyd-hibernate-1): handle 3, if keyd.service
    // grants it.
    let hibernate = taaj::startup_handle(3);
    if let Some(channel) = hibernate {
        keyd.bind(channel, HIBERNATE);
    }
    // keyring.volumes (k184-rest-1): handle 5, if keyd.service grants it.
    let volumes = taaj::startup_handle(5);
    if let Some(channel) = volumes {
        keyd.bind(channel, VOLUMES);
    }
    // keyring.host (hostkey-1, K185 step 7): handle 6, if keyd.service
    // grants it.
    let host = taaj::startup_handle(6);
    if let Some(channel) = host {
        keyd.bind(channel, HOST);
    }
    let there = keyd.disk.read(keyring::RING_FILE).map(|ring| ring.is_some());
    // The TPM's copy (k182-3): tpmd asked for random bytes, the answer not
    // waited for - with no TPM nothing ever answers - and the copy
    // unsealed when it comes. Asked if there is a copy, or the disk cannot
    // be read yet to tell.
    let probe = match (keyd.tpm, keyd.disk.read(keyring::TPM_FILE)) {
        (Some(tpm), Ok(Some(_)) | Err(_)) => taaj::channel_create().ok().and_then(|(answer, theirs)| {
            if taaj::send(tpm, &TPM_PROBE_COMMAND, &[theirs]).is_ok() {
                keyd.bind(answer, TPM_PROBE);
                Some(answer)
            } else {
                let _ = taaj::close(theirs);
                let _ = taaj::close(answer);
                None
            }
        }),
        _ => None,
    };
    println!(
        "[keyd] ready: locked; {}",
        match there {
            Ok(true) => "a ring in /var/keys",
            Ok(false) => "no ring yet (the first unlock makes one)",
            Err(_) => "the disk not readable yet",
        }
    );

    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut ready = [0u64; 16];
    let mut reply = Vec::with_capacity(abi::MESSAGE_MAX as usize);
    // A request that could not be received was said (once).
    let mut told = false;
    loop {
        let Ok(Some(count)) = taaj::port_wait(port, &mut ready, None) else { return 3 };
        for &which in &ready[..count] {
            if which == TPM_PROBE {
                // tpmd answered: the TPM's copy unsealed, if the ring is
                // not unlocked already.
                if let Some(answer) = probe {
                    let _ = taaj::receive(answer, &mut message, &mut []);
                    let _ = taaj::close(answer);
                }
                if !keyd.ring.is_unlocked() {
                    match keyd.tpm_unlock() {
                        Ok(()) => {
                            println!("[keyd] unlocked by the TPM (PCRs 0, 7, 9 as when it was sealed)");
                            keyd.wake();
                        }
                        Err(failed) => failed.log("at the start"),
                    }
                }
                continue;
            }
            let slot = (which & ((1 << INDEX_BITS) - 1)) as usize;
            let session = which != REQUESTS && which != ADMIN && which != HIBERNATE && which != VOLUMES && which != HOST && which & SESSION_BIT != 0;
            let (channel, scope) = match which {
                REQUESTS => (requests, Scope::Plain),
                ADMIN => (admin, Scope::Admin),
                HIBERNATE => match hibernate {
                    Some(channel) => (channel, Scope::Plain),
                    None => continue,
                },
                VOLUMES => match volumes {
                    Some(channel) => (channel, Scope::Volumes),
                    None => continue,
                },
                HOST => match host {
                    Some(channel) => (channel, Scope::Host),
                    None => continue,
                },
                // A user's session channel (users-4), if still the one.
                _ if session => match keyd.sessions.get(slot).and_then(Option::as_ref) {
                    Some(held) if SESSION_BIT | port_key(slot, held.generation) == which => (held.channel, Scope::User(held.user)),
                    _ => continue,
                },
                // A key's, if it is still the one the port spoke of.
                _ => match keyd.keys.get(slot).and_then(Option::as_ref) {
                    Some(key) if port_key(slot, key.generation) == which => (key.channel, Scope::Plain),
                    _ => continue,
                },
            };
            // `receive` waits: asked only when there is something. (The
            // port said so; this makes sure, as nothing must stop keyd.)
            if !matches!(taaj::object_wait_until(&[channel], taaj::ticks()), Ok(Some(_))) {
                keyd.bind(channel, which);
                continue;
            }
            let (length, given) = match taaj::receive(channel, &mut message, &mut handles) {
                Ok(got) => got,
                // A key's holder let go of it (or ended).
                // Nobody holds keyring.hibernate's other end: init's, so
                // it has gone; not listened to again.
                Err(_) if which == HIBERNATE => continue,
                // keyring.volumes: every sender gone (init's and its
                // clients'), it is not listened to again. Any other error
                // is the request's, retried below as the others' are.
                Err(taaj::Error::PeerClosed) if which == VOLUMES || which == HOST => continue,
                // A session's holder let go (it ended): the user's ring
                // locked if it was their last.
                Err(_) if session => {
                    keyd.drop_session(slot);
                    continue;
                }
                Err(_) if which != REQUESTS && which != ADMIN && which != VOLUMES && which != HOST => {
                    keyd.drop_key(slot);
                    continue;
                }
                // Nobody holds the request channels' other ends: init
                // holds them for good, so this is the end.
                Err(taaj::Error::PeerClosed) => return 0,
                // Anything else is the request's, not the channel's end:
                // it must not end keyd, and every program's keys with it
                // (keyescape-1: a full handle table did, at once). Said,
                // and asked again a tick later rather than at once.
                Err(error) => {
                    if !core::mem::replace(&mut told, true) {
                        let on = match which {
                            ADMIN => "keyring.admin",
                            VOLUMES => "keyring.volumes",
                            HOST => "keyring.host",
                            _ => "keyring",
                        };
                        println!("[keyd] a request on {on} could not be received: {error:?}");
                    }
                    taaj::sleep(1);
                    keyd.bind(channel, which);
                    continue;
                }
            };
            reply.clear();
            let mut answer = handles[..given].first().copied();
            if answer.is_some() {
                match which {
                    _ if which == REQUESTS || which == ADMIN || which == VOLUMES || which == HOST || session => {
                        // Kept to be answered later (WaitUnlocked).
                        if keyd.request(scope, &message[..length], &handles[..given], &mut reply) {
                            answer = None;
                        }
                    }
                    HIBERNATE => {
                        // Kept to be answered later (WaitUser).
                        if keyd.hibernate(&message[..length], answer, &mut reply) {
                            answer = None;
                        }
                    }
                    _ => keyd.use_key(slot, &message[..length], &handles[..given], &mut reply),
                }
            }
            // A passphrase is not left in the buffer.
            crypto::ct::wipe(&mut message[..length]);
            // keyring.hibernate takes the answer channel only.
            let skip = if which == HIBERNATE { 1 } else { 2 };
            for &extra in handles[..given].iter().skip(skip) {
                let _ = taaj::close(extra);
            }
            if let Some(answer) = answer {
                let _ = taaj::send(answer, &reply, &[]);
                let _ = taaj::close(answer);
            }
            crypto::ct::wipe(&mut reply);
            // The request channels and a key still held: listen again.
            match which {
                REQUESTS | ADMIN | HIBERNATE | VOLUMES | HOST => keyd.bind(channel, which),
                _ if session => {
                    if keyd.sessions.get(slot).and_then(Option::as_ref).is_some_and(|held| SESSION_BIT | port_key(slot, held.generation) == which) {
                        keyd.bind(channel, which);
                    }
                }
                _ => {
                    if keyd.keys.get(slot).and_then(Option::as_ref).is_some_and(|key| port_key(slot, key.generation) == which) {
                        keyd.bind(channel, which);
                    }
                }
            }
        }
    }
}
