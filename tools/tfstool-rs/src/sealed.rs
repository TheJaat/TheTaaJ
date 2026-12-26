//! Encrypted volumes on the host (K184): the key file, the master key
//! wrapped and unwrapped with it, and the cryptography a sealed volume
//! is given - the audited library's (K177: real secrets).
//!
//! A key file is 32 random bytes: the key a key slot names. On TheTaaJ
//! that key is keyd's, and the slot's wrapped master key is what keyd's
//! seal makes (`keyring::seal`: a nonce of 24, ChaCha20-Poly1305 under a
//! key made from it, the tag); here the same form, made with the key
//! file's key. So a volume made here opens on TheTaaJ with the same key.

use crypto::{Audited, Suite};
use keyring::Secret;
use taajfs::device::{BlockDevice, DeviceError};
use taajfs::format::Block;
use taajfs::seal::{Crypto, KeySlots, OpenError, Sealed, WRAPPED_SIZE};

use crate::device::FileDevice;

/// What a wrapped master key is bound to, with the volume id.
const WRAP_AAD: &[u8] = b"TaajFS master key";

/// The key slot's name for a key from a key file.
pub const KEY_FILE_SLOT: &str = "key-file";

/// mkfs's `--encrypt=users` (K109): a system disk whose master key each
/// user's password opens, from its user slots.
pub const USERS_SLOT: &str = taajfs::slots::USERS_KEY_NAME;

/// A new user slot's Argon2id costs (and the dummy's): TaajFS's.
pub const NEW_COSTS: taajfs::slots::Costs = taajfs::slots::NEW_COSTS;

thread_local! {
    /// `--user NAME --password-file FILE`: who opens a volume with user
    /// slots, and their password (the file's bytes, one line end off).
    static USER: std::cell::RefCell<Option<(String, Vec<u8>)>> = const { std::cell::RefCell::new(None) };
}

pub fn set_user(name: &str, password: Vec<u8>) {
    USER.with(|u| *u.borrow_mut() = Some((name.to_string(), password)));
}

pub fn clear_user() {
    USER.with(|u| *u.borrow_mut() = None);
}

/// The user `--user` named; or else, from the environment, the one
/// `TFSTOOL_USER` and `TFSTOOL_PASSWORD_FILE` name - which the Makefile's
/// test disks are made with (crypt-root64-test: one recipe of many
/// tfstool, pkgtool and script lines). From the environment it is used
/// only on an image that holds user slots (`Disk::open`), so a variable
/// left set changes nothing for any other image.
pub fn user() -> Option<(String, Vec<u8>)> {
    USER.with(|u| u.borrow().clone()).or_else(environment_user)
}

fn environment_user() -> Option<(String, Vec<u8>)> {
    let name = std::env::var("TFSTOOL_USER").ok().filter(|name| !name.is_empty())?;
    let path = std::env::var("TFSTOOL_PASSWORD_FILE").ok()?;
    match read_password_file(&path) {
        Ok(password) => Some((name, password)),
        Err(why) => {
            eprintln!("TFSTOOL_USER is set, but {why}");
            None
        }
    }
}

fn given_user() -> bool {
    USER.with(|u| u.borrow().is_some())
}

/// A password from a file: its bytes, without one line end at the end.
/// Empty is refused: no slot opens with nothing.
pub fn read_password_file(path: &str) -> Result<Vec<u8>, String> {
    let mut bytes = std::fs::read(path).map_err(|e| format!("cannot read the password file {path}: {e}"))?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    }
    if bytes.is_empty() {
        return Err(format!("the password file {path} is empty"));
    }
    Ok(bytes)
}

/// Argon2id over `password` with a slot's costs and salt: the key the
/// slot's master key is wrapped under. The crypto crate's own (RFC 9106's
/// vectors), the one the users crate checks passwords with.
pub fn derive(password: &[u8], costs: &taajfs::slots::Costs, salt: &[u8; 16]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let params = crypto::argon2::Params { passes: costs.passes, memory: costs.memory, lanes: costs.lanes };
    crypto::argon2::argon2id(params, password, salt, &[], &[], &mut out).expect("costs bounded: at least 8 MiB, a 16-byte salt");
    out
}

/// The audited library, and the host's random bytes.
pub struct HostCrypto;

impl Crypto for HostCrypto {
    fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        Audited::chacha20poly1305_seal(key, &[0; 12], aad, data)
    }

    fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        Audited::chacha20poly1305_open(key, &[0; 12], aad, data, tag).is_ok()
    }

    fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
        Audited::blake2b(out, key, data).expect("1 to 64 bytes");
    }

    fn random(&mut self, out: &mut [u8]) {
        crate::random::fill(out).expect("the system's random bytes");
    }
}

struct Urandom;

impl keyring::Random for Urandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), keyring::Error> {
        HostCrypto.random(out);
        Ok(())
    }
}

fn aad(volume_id: &[u8; 16]) -> Vec<u8> {
    [WRAP_AAD, volume_id].concat()
}

/// The key in a key file: exactly 32 bytes.
pub fn read_key_file(path: &str) -> Result<[u8; 32], String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read the key file {path}: {e}"))?;
    bytes.try_into().map_err(|b: Vec<u8>| format!("the key file {path} holds {} bytes; a key is 32 (head -c 32 /dev/urandom)", b.len()))
}

/// `master` wrapped under `key` for the volume `volume_id`: keyd's form.
pub fn wrap(key: &[u8; 32], volume_id: &[u8; 16], master: &[u8; 32]) -> [u8; WRAPPED_SIZE] {
    let sealed = keyring::seal::<Audited>(&Secret::new(*key), &aad(volume_id), master, &mut Urandom).expect("32 bytes is in range");
    sealed.try_into().expect("24 + 32 + 16 bytes")
}

/// The master key a slot wraps, if `key` is its key.
pub fn unwrap(key: &[u8; 32], volume_id: &[u8; 16], wrapped: &[u8; WRAPPED_SIZE]) -> Option<[u8; 32]> {
    let master = keyring::open::<Audited>(&Secret::new(*key), &aad(volume_id), wrapped).ok()?;
    master.try_into().ok()
}

/// The disk a command works on: the image, or the image opened with the
/// key of an encrypted volume on it.
pub enum Disk {
    Plain(FileDevice),
    /// The volume opened, and the name of the key slot that opened it.
    Sealed(Box<Sealed<FileDevice, HostCrypto>>, String),
}

impl Disk {
    /// The volume on `device`: sealed if it is encrypted, given `key`.
    pub fn open(device: FileDevice, key: Option<&[u8; 32]>) -> Result<Disk, String> {
        let mut device = device;
        // A user from the environment opens only what holds user slots.
        let user = user().filter(|_| given_user() || taajfs::seal::holds_user_slots(&mut device));
        if let (None, Some((name, password))) = (key, user) {
            let opened = Sealed::open_user(device, HostCrypto, &name, NEW_COSTS, |costs, salt| derive(&password, costs, salt));
            return match opened {
                Ok(sealed) => Ok(Disk::Sealed(Box::new(sealed), format!("{USERS_SLOT}:{name}"))),
                Err(OpenError::NotEncrypted) => Err("--user given, but the volume has no user slots".to_string()),
                Err(OpenError::WrongKey(_)) => Err("wrong name or password".to_string()),
                Err(OpenError::Damaged(why)) => Err(format!("the encrypted volume is damaged: {why}")),
                Err(OpenError::Device(e)) => Err(format!("cannot read the volume: {e}")),
            };
        }
        let Some(key) = key else {
            // Without a key: as it is - an encrypted one is then told by
            // its version and features, which a mount refuses no further.
            return Ok(Disk::Plain(device));
        };
        let mut by = String::new();
        let opened = Sealed::open(device, HostCrypto, |name, id, wrapped| {
            let master = unwrap(key, id, wrapped);
            if master.is_some() {
                by = name.to_string();
            }
            master
        });
        match opened {
            Ok(sealed) => Ok(Disk::Sealed(Box::new(sealed), by)),
            Err(OpenError::NotEncrypted) => Err("--key-file given, but the volume is not encrypted".to_string()),
            Err(OpenError::WrongKey(names)) => Err(format!("the key file's key opens none of the volume's key slots ({})", names.join(", "))),
            Err(OpenError::Damaged(why)) => Err(format!("the encrypted volume is damaged: {why}")),
            Err(OpenError::Device(e)) => Err(format!("cannot read the volume: {e}")),
        }
    }

    /// The user slot block checked (K109, `tfstool fsck`): with the
    /// volume opened by a user, each copy's MAC too; without, what can be
    /// checked with no key. None if the volume has no user slots.
    pub fn check_user_slots(&mut self) -> Option<taajfs::seal::SlotsReport> {
        match self {
            Disk::Plain(device) => taajfs::seal::check_user_slots(device, &mut HostCrypto),
            Disk::Sealed(sealed, _) => sealed.check_user_slots(),
        }
    }

    /// The name of the key slot the key file opened.
    pub fn opened_by(&self) -> Option<&str> {
        match self {
            Disk::Plain(_) => None,
            Disk::Sealed(_, name) => Some(name),
        }
    }

    pub fn sealed(&mut self) -> Option<&mut Sealed<FileDevice, HostCrypto>> {
        match self {
            Disk::Plain(_) => None,
            Disk::Sealed(s, _) => Some(s),
        }
    }
}

macro_rules! each {
    ($self:ident, $d:ident => $e:expr) => {
        match $self {
            Disk::Plain($d) => $e,
            Disk::Sealed($d, _) => $e,
        }
    };
}

impl BlockDevice for Disk {
    fn read_block(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        each!(self, d => d.read_block(number, buffer))
    }
    fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
        each!(self, d => d.write_block(number, buffer))
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        each!(self, d => d.flush())
    }
    fn read_blocks(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), DeviceError> {
        each!(self, d => d.read_blocks(first, buffer))
    }
    fn write_blocks(&mut self, first: u32, buffer: &[u8]) -> Result<(), DeviceError> {
        each!(self, d => d.write_blocks(first, buffer))
    }
    fn write_runs(&mut self, runs: &[(u32, &[u8])]) -> Result<(), DeviceError> {
        each!(self, d => d.write_runs(runs))
    }
    fn discard(&mut self, first: u32, count: u32) -> Result<(), DeviceError> {
        each!(self, d => d.discard(first, count))
    }
    fn discards(&mut self) -> bool {
        each!(self, d => d.discards())
    }
    fn blocks(&mut self) -> Option<u32> {
        match self {
            Disk::Plain(d) => d.blocks(),
            Disk::Sealed(d, _) => BlockDevice::blocks(&mut **d),
        }
    }
    fn read_medium(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        each!(self, d => d.read_medium(number, buffer))
    }
    fn scrub_own(&mut self) -> Result<Option<(u64, u64, u64)>, DeviceError> {
        each!(self, d => d.scrub_own())
    }
    fn shrinks_to(&mut self) -> Option<u32> {
        match self {
            Disk::Plain(d) => d.shrinks_to(),
            Disk::Sealed(d, _) => d.shrinks_to(),
        }
    }
    fn shrink_own(&mut self, total: u32) -> Result<(), DeviceError> {
        each!(self, d => d.shrink_own(total))
    }
    fn grows_from(&mut self) -> Option<u32> {
        each!(self, d => d.grows_from())
    }
    fn grow_own(&mut self, total: u32) -> Result<(), DeviceError> {
        each!(self, d => d.grow_own(total))
    }
    fn rewrite_own_slots(&mut self) -> bool {
        each!(self, d => d.rewrite_own_slots())
    }
    fn own_slots_pending(&self) -> bool {
        each!(self, d => d.own_slots_pending())
    }
    fn check_own_slots(&mut self) -> Option<taajfs::seal::SlotsReport> {
        each!(self, d => d.check_own_slots())
    }
}

impl KeySlots for Disk {
    fn add_key(&mut self, name: &str, wrapped: &[u8; WRAPPED_SIZE]) -> Result<(), &'static str> {
        self.sealed().ok_or("the volume is not encrypted")?.add_key(name, wrapped)
    }
    fn remove_key(&mut self, name: &str) -> Result<(), &'static str> {
        self.sealed().ok_or("the volume is not encrypted")?.remove_key(name)
    }
}
