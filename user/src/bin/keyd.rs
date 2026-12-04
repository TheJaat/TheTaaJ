//! keyd - the keyring (K182): a program is given a channel to a key, never
//! the key itself, and asks keyd to seal, open, sign or derive with it.
//!
//! Two request channels: "keyring", on which keys are made and opened,
//! and "keyring.admin", on which the ring is also unlocked and locked and
//! its kept keys listed and forgotten. Each key a program holds is a
//! channel of its own, whose other end keyd reads (`idl/keyring.idl`).
//! Keys are kept in /var/keys, sealed under a master key that Argon2id
//! makes from the passphrase at each unlock; nothing keeps the master key
//! but keyd's memory, while unlocked. Everything but the channels is the
//! `keyring` crate, host-tested. Real secrets: the audited library
//! (Era 29's rule), through `crypto::Audited`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use crypto::Audited;
use keyring::{Error, Kind, Random, Ring, Secret, Storage, Unlocked};
use protocols::keyring as protocol;
use taaj::files::{FileError, Files, Kind as FileKind, Status};
use taaj::{println, Handle};

taaj::program!(main);

/// The answers' statuses (idl/keyring.idl).
const OK: u8 = 0;
const REFUSED: u8 = 1;
const MADE: u8 = 12;

/// The most keys open at once: a program that leaks its channels runs
/// into this, not keyd into the end of its memory.
const KEYS_MAX: usize = 1024;
/// The port's keys for the two request channels; a key's channel is its
/// slot's index.
const REQUESTS: u64 = u64::MAX;
const ADMIN: u64 = u64::MAX - 1;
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

    fn list(&mut self) -> Result<Vec<String>, Error> {
        let mut names = Vec::new();
        match self.0.list(keyring::DIRECTORY, |name, kind, _| {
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

/// A key a program holds a channel to.
struct Key {
    channel: Handle,
    kind: Kind,
    secret: Secret,
    /// Kept, or derived from one kept: closed when the ring is locked.
    kept: bool,
}

struct Keyd {
    port: Handle,
    ring: Ring,
    disk: Disk,
    keys: Vec<Option<Key>>,
    /// Wrong passphrases in a row, and the tick before which unlocking is
    /// refused.
    failures: u32,
    not_before: u64,
}

impl Keyd {
    fn bind(&self, channel: Handle, key: u64) {
        let _ = taaj::port_bind(self.port, channel, key, abi::wait::READY);
    }

    /// `secret` handed out on `channel`; or `channel` closed, if keyd
    /// holds as many keys as it may.
    fn add(&mut self, channel: Handle, kind: Kind, secret: Secret, kept: bool) -> Result<(), &'static str> {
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
        self.keys[index] = Some(Key { channel, kind, secret, kept });
        self.bind(channel, index as u64);
        Ok(())
    }

    /// The key in slot `index` let go of: its channel closed, its secret
    /// wiped (Secret's drop).
    fn drop_key(&mut self, index: usize) {
        if let Some(key) = self.keys[index].take() {
            let _ = taaj::port_unbind(self.port, index as u64);
            let _ = taaj::close(key.channel);
        }
    }

    /// A request on "keyring" (or, `admin`, "keyring.admin").
    fn request(&mut self, admin: bool, message: &[u8], handles: &[Handle], reply: &mut Vec<u8>) {
        let key_channel = handles.get(1).copied();
        let mut used_key = false;
        match protocol::Request::decode(message) {
            Some(protocol::Request::Ping(_)) => reply.push(OK),
            Some(protocol::Request::Version(_)) => {
                reply.push(OK);
                reply.extend_from_slice(&protocol::VERSION.to_le_bytes());
            }
            Some(protocol::Request::State(_)) => {
                reply.push(OK);
                reply.extend_from_slice(if self.ring.is_unlocked() { b"unlocked" } else { b"locked" });
            }
            Some(protocol::Request::Make(protocol::Make { kind, name })) if key_channel.is_some() => {
                let made = match Kind::from_u8(kind) {
                    None => Err(Error::WrongKind),
                    Some(kind) if name.is_empty() => keyring::make(&mut TaajRandom).map(|secret| (kind, secret, false)),
                    Some(kind) => self.ring.make_kept::<Audited>(name, kind, &mut self.disk, &mut TaajRandom).map(|secret| (kind, secret, true)),
                };
                used_key = self.handed(made, key_channel, reply);
                if used_key && !name.is_empty() {
                    println!("[keyd] made {name}, a {} key", Kind::from_u8(kind).map_or("?", Kind::name));
                }
            }
            Some(protocol::Request::Open(protocol::Open { name })) if key_channel.is_some() => {
                let opened = self.ring.open_kept::<Audited>(name, &mut self.disk).map(|(kind, secret)| (kind, secret, true));
                used_key = self.handed(opened, key_channel, reply);
            }
            Some(protocol::Request::List(_)) if admin => match self.ring.names(&mut self.disk) {
                Ok(names) => {
                    reply.push(OK);
                    for name in names {
                        reply.extend_from_slice(name.as_bytes());
                        reply.push(b'\n');
                    }
                }
                Err(error) => reply.push(status(error)),
            },
            Some(protocol::Request::Forget(protocol::Forget { name })) if admin => match self.ring.forget(name, &mut self.disk) {
                Ok(()) => {
                    println!("[keyd] forgot {name}");
                    reply.push(OK);
                }
                Err(error) => reply.push(status(error)),
            },
            Some(protocol::Request::Unlock(protocol::Unlock { passphrase })) if admin => {
                let now = taaj::ticks();
                if now < self.not_before {
                    reply.push(REFUSED);
                    reply.extend_from_slice(b"too soon after a wrong passphrase");
                } else {
                    match self.ring.unlock::<Audited>(passphrase, &mut self.disk, &mut TaajRandom) {
                        Ok(how) => {
                            self.failures = 0;
                            reply.push(if how == Unlocked::Made { MADE } else { OK });
                            println!("[keyd] unlocked{}", if how == Unlocked::Made { ": a new ring made" } else { "" });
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
                let mut closed = 0;
                for index in 0..self.keys.len() {
                    if self.keys[index].as_ref().is_some_and(|key| key.kept) {
                        self.drop_key(index);
                        closed += 1;
                    }
                }
                println!("[keyd] locked: {closed} channels to kept keys closed");
                reply.push(OK);
            }
            Some(_) => {
                reply.push(REFUSED);
                reply.extend_from_slice(if admin { b"not a request on keyring.admin" } else { b"not a request on keyring, or one for keyring.admin" });
            }
            None => reply.push(REFUSED),
        }
        if !used_key {
            if let Some(channel) = key_channel {
                let _ = taaj::close(channel);
            }
        }
    }

    /// A made, opened or derived key handed out on `channel`, and the
    /// answer said: whether the channel is now the key's.
    fn handed(&mut self, made: Result<(Kind, Secret, bool), Error>, channel: Option<Handle>, reply: &mut Vec<u8>) -> bool {
        let Some(channel) = channel else {
            reply.push(REFUSED);
            return false;
        };
        match made {
            Ok((kind, secret, kept)) => match self.add(channel, kind, secret, kept) {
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
        let (kind, kept) = (key.kind, key.kept);
        let new_channel = handles.get(1).copied();
        let result: Result<Vec<u8>, Error> = match protocol::Request::decode(message) {
            Some(protocol::Request::Seal(protocol::Seal { aad, data })) if kind == Kind::Seal => keyring::seal::<Audited>(&key.secret, aad, data, &mut TaajRandom),
            Some(protocol::Request::Unseal(protocol::Unseal { aad, sealed })) if kind == Kind::Seal => keyring::open::<Audited>(&key.secret, aad, sealed),
            Some(protocol::Request::Sign(protocol::Sign { data })) if kind == Kind::Sign => Ok(keyring::sign::<Audited>(&key.secret, data).to_vec()),
            Some(protocol::Request::Public(_)) if kind == Kind::Sign => Ok(keyring::public::<Audited>(&key.secret).to_vec()),
            Some(protocol::Request::Describe(_)) => Ok([kind as u8, kept as u8].to_vec()),
            Some(protocol::Request::Derive(protocol::Derive { kind: wanted, context })) if kind == Kind::Derive && new_channel.is_some() => {
                let derived = Kind::from_u8(wanted)
                    .ok_or(Error::WrongKind)
                    .and_then(|wanted| keyring::derive::<Audited>(&key.secret, wanted, context).map(|secret| (wanted, secret, kept)));
                // `handed` answers, and closes the channel if it is not
                // the new key's.
                if !self.handed(derived, new_channel, reply) {
                    if let Some(channel) = new_channel {
                        let _ = taaj::close(channel);
                    }
                }
                return;
            }
            Some(protocol::Request::Seal(_) | protocol::Request::Unseal(_) | protocol::Request::Sign(_) | protocol::Request::Public(_) | protocol::Request::Derive(_)) => {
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

fn main() -> i64 {
    let (Some(requests), Some(admin), Some(files)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[keyd] started without its channels");
        return 1;
    };
    let Ok(port) = taaj::port_create() else {
        println!("[keyd] no port");
        return 2;
    };
    let mut keyd = Keyd { port, ring: Ring::new(), disk: Disk(Files::new(files)), keys: Vec::new(), failures: 0, not_before: 0 };
    keyd.bind(requests, REQUESTS);
    keyd.bind(admin, ADMIN);
    let there = keyd.disk.read(keyring::RING_FILE).map(|ring| ring.is_some());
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
    loop {
        let Ok(Some(count)) = taaj::port_wait(port, &mut ready, None) else { return 3 };
        for &which in &ready[..count] {
            let (channel, admin) = match which {
                REQUESTS => (requests, false),
                ADMIN => (admin, true),
                index => match keyd.keys.get(index as usize).and_then(Option::as_ref) {
                    Some(key) => (key.channel, false),
                    None => continue,
                },
            };
            let (length, given) = match taaj::receive(channel, &mut message, &mut handles) {
                Ok(got) => got,
                // (The port said it was ready: a message, or its other
                // end closed - receive does not wait.)
                // A key's holder let go of it (or ended).
                Err(_) if which != REQUESTS && which != ADMIN => {
                    keyd.drop_key(which as usize);
                    continue;
                }
                // Nobody holds the request channels' other ends: init
                // holds them for good, so this is the end.
                Err(_) => return 0,
            };
            reply.clear();
            let answer = handles[..given].first().copied();
            if answer.is_some() {
                match which {
                    REQUESTS | ADMIN => keyd.request(admin, &message[..length], &handles[..given], &mut reply),
                    index => keyd.use_key(index as usize, &message[..length], &handles[..given], &mut reply),
                }
            }
            // A passphrase is not left in the buffer.
            crypto::ct::wipe(&mut message[..length]);
            for &extra in handles[..given].iter().skip(2) {
                let _ = taaj::close(extra);
            }
            if let Some(answer) = answer {
                let _ = taaj::send(answer, &reply, &[]);
                let _ = taaj::close(answer);
            }
            crypto::ct::wipe(&mut reply);
            // The request channels and a key still held: listen again.
            match which {
                REQUESTS | ADMIN => keyd.bind(channel, which),
                index => {
                    if keyd.keys.get(index as usize).is_some_and(Option::is_some) {
                        keyd.bind(channel, which);
                    }
                }
            }
        }
    }
}
