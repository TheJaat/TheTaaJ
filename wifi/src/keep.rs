//! Wi-Fi networks kept across boots (k218-wifi-1, K218): each network
//! joined with `wifi join SSID keep`, its name and passphrase, in one
//! table sealed by the keyring with the system ring's key
//! `wifi.networks` (keyring.wifi, wlan's narrow channel), in one file
//! under wlan's own directory, written whole or not at all, and read
//! back at wlan's start - when wlan then joins the strongest of them it
//! hears.
//!
//! The passphrase is kept, not the PSK: WPA3's SAE needs the password
//! itself (its PWE depends on the access point's address), and one
//! passphrase serves both on a transition network.
//!
//! The rules are bt-keyring-1's for btd's bonds (`bluetooth::keep`), the
//! same decisions host-tested here; wlan gives the file service and keyd
//! (`Store`, `Sealer`) and prints the notes:
//!
//! - **A locked ring.** wlan works, joining by hand, and says once
//!   "networks wait for the keyring to be unlocked"; it waits for keyd's
//!   answer to WaitUnlocked, then loads and writes what it has.
//! - **Nothing written before the file is read.** A network kept while
//!   the ring was locked must not replace the table on disk with one
//!   that has only it: a load adds the file's networks to the run's
//!   (the run's passphrase for a name wins: it is newer), leaves out
//!   those forgotten meanwhile, and the next store writes the result.
//! - **A bad file** - damaged, longer than any table, not unsealed by
//!   the key (changed, or another machine's), or of a version this build
//!   does not read: said once, renamed `networks.bad` (an older one
//!   replaced), and wlan starts with none. If it cannot be renamed,
//!   nothing is written for the run, so it stays as it is.
//! - **Written whole**: sealed, written to `networks.new`, renamed over
//!   the file. An unchanged table is not written again.
//! - **Passphrases**: never in a note. The plain table is wiped after
//!   each use, and each `Known`'s passphrase when it is dropped.

use crate::element::SSID_MAX;
use alloc::vec::Vec;
use core::fmt;

/// wlan's directory, its parent, and the files in it.
pub const PARENT: &str = "var";
pub const DIRECTORY: &str = "var/wifi";
pub const FILE: &str = "var/wifi/networks";
pub const NEW_FILE: &str = "var/wifi/networks.new";
pub const BAD_FILE: &str = "var/wifi/networks.bad";
/// The system ring's sealing key the table is sealed with: a name
/// keyring.wifi reaches.
pub const KEY: &str = "wifi.networks";
/// What the seal is bound to, beside the key.
pub const AAD: &[u8] = b"TheTaaJ Wi-Fi networks";
/// The most networks kept.
pub const NETWORKS_MAX: usize = 16;
/// A WPA passphrase: 8 to 63 printable ASCII characters.
pub const PASSPHRASE_MIN: usize = 8;
pub const PASSPHRASE_MAX: usize = 63;
/// The table: `TWN`, its version, the count, three zeros; then each
/// network: its SSID's length and SSID, its passphrase's length and
/// passphrase - 0 and none for an open network (k218-wifi-2; version 1
/// still: a table without one reads as before).
const MAGIC: &[u8; 3] = b"TWN";
pub const VERSION: u8 = 1;
const HEADER: usize = 8;
pub const ENCODED_MAX: usize = HEADER + NETWORKS_MAX * (2 + SSID_MAX + PASSPHRASE_MAX);
/// The seal's extra bytes (keyring's: nonce and tag).
pub const SEAL_EXTRA: usize = 40;
pub const SEALED_MAX: usize = ENCODED_MAX + SEAL_EXTRA;

/// A network kept: its name and passphrase (wiped when dropped).
#[derive(Clone, PartialEq, Eq)]
pub struct Known {
    pub ssid: Vec<u8>,
    pub passphrase: Vec<u8>,
}

impl Drop for Known {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.passphrase);
    }
}

impl Known {
    /// Kept as an open network: no passphrase (k218-wifi-2).
    pub fn is_open(&self) -> bool {
        self.passphrase.is_empty()
    }
}

/// (The passphrase is never formatted.)
impl fmt::Debug for Known {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Known({})", crate::station::printable(&self.ssid))
    }
}

/// Whether `passphrase` is one WPA allows.
pub fn passphrase_allowed(passphrase: &[u8]) -> bool {
    (PASSPHRASE_MIN..=PASSPHRASE_MAX).contains(&passphrase.len()) && passphrase.iter().all(|&b| (0x20..0x7f).contains(&b))
}

/// What a table may keep for a network: a passphrase WPA allows, or
/// nothing - an open network, kept as open (k218-wifi-2), joined only
/// open and never with a passphrase.
pub fn secret_allowed(passphrase: &[u8]) -> bool {
    passphrase.is_empty() || passphrase_allowed(passphrase)
}

fn ssid_allowed(ssid: &[u8]) -> bool {
    (1..=SSID_MAX).contains(&ssid.len())
}

/// Why a table was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// `TWN` with another version.
    Version(u8),
    /// Anything else wrong.
    Damaged,
}

/// `networks` written into `out`: its length. None if there are more
/// than `NETWORKS_MAX`, or one a table cannot hold (`add` lets none in).
pub fn encode(networks: &[Known], out: &mut [u8; ENCODED_MAX]) -> Option<usize> {
    if networks.len() > NETWORKS_MAX {
        return None;
    }
    out[..HEADER].copy_from_slice(&[MAGIC[0], MAGIC[1], MAGIC[2], VERSION, networks.len() as u8, 0, 0, 0]);
    let mut at = HEADER;
    for known in networks {
        if !ssid_allowed(&known.ssid) || !secret_allowed(&known.passphrase) {
            return None;
        }
        for field in [&known.ssid, &known.passphrase] {
            out[at] = field.len() as u8;
            out[at + 1..at + 1 + field.len()].copy_from_slice(field);
            at += 1 + field.len();
        }
    }
    Some(at)
}

/// A table read back: every network, or why not. Two entries for one
/// name, a name or passphrase WPA does not allow, a count past the
/// entries or bytes past the last: Damaged.
pub fn decode(bytes: &[u8]) -> Result<Vec<Known>, Refused> {
    if bytes.len() < HEADER || &bytes[..3] != MAGIC {
        return Err(Refused::Damaged);
    }
    if bytes[3] != VERSION {
        return Err(Refused::Version(bytes[3]));
    }
    let count = usize::from(bytes[4]);
    if count > NETWORKS_MAX || bytes[5..HEADER] != [0, 0, 0] {
        return Err(Refused::Damaged);
    }
    let mut networks: Vec<Known> = Vec::with_capacity(count);
    let mut at = HEADER;
    let field = |at: &mut usize| -> Result<Vec<u8>, Refused> {
        let length = usize::from(*bytes.get(*at).ok_or(Refused::Damaged)?);
        let value = bytes.get(*at + 1..*at + 1 + length).ok_or(Refused::Damaged)?.to_vec();
        *at += 1 + length;
        Ok(value)
    };
    for _ in 0..count {
        let ssid = field(&mut at)?;
        let passphrase = field(&mut at)?;
        let known = Known { ssid, passphrase };
        if !ssid_allowed(&known.ssid) || !secret_allowed(&known.passphrase) || networks.iter().any(|k| k.ssid == known.ssid) {
            return Err(Refused::Damaged);
        }
        networks.push(known);
    }
    if at != bytes.len() {
        return Err(Refused::Damaged);
    }
    Ok(networks)
}

/// A file read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// Its length, in the buffer given.
    Bytes(usize),
    /// There is no such file.
    Missing,
    /// Longer than the buffer.
    TooLong,
    /// The file service failed, or is not there yet.
    Failed,
}

/// The file service, as wlan has it.
pub trait Store {
    fn read(&mut self, path: &str, into: &mut [u8]) -> Read;
    /// `path` made or replaced with all of `bytes`; true if so.
    fn write(&mut self, path: &str, bytes: &[u8]) -> bool;
    /// `from` renamed `to`, replacing it; true if so.
    fn rename(&mut self, from: &str, to: &str) -> bool;
    /// The directory `path` made, if it is not there; true if it is now.
    fn make_directory(&mut self, path: &str) -> bool;
}

/// What the keyring did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sealed {
    /// The length written to the buffer given.
    Done(usize),
    /// The ring is locked: asked again once it is unlocked.
    Locked,
    /// Unseal's: not sealed by this key, or changed since.
    Forged,
    /// keyd did not answer, or refused: tried again later.
    Failed,
    /// No keyring.wifi: nothing is kept across boots this run.
    Absent,
}

/// The keyring's key `KEY`, as wlan has it.
pub trait Sealer {
    fn seal(&mut self, data: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed;
    fn unseal(&mut self, sealed: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed;
}

/// Why a file was set aside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    TooLong,
    Forged,
    Damaged,
    Version(u8),
}

/// What wlan says, a line each. No passphrase is in any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The first time the ring was found locked.
    Waiting,
    /// No file: no networks kept yet.
    None,
    /// The file read: how many networks.
    Loaded(usize),
    SetAside(Bad),
    Stuck(Bad),
    /// The table written: how many networks.
    Kept(usize),
    /// The first failure to read, unseal or write, of the run.
    Failed(&'static str),
    /// No keyring.wifi.
    Absent,
}

impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Bad::TooLong => write!(f, "is longer than any table"),
            Bad::Forged => write!(f, "did not unseal (changed, or sealed by another machine's keyring)"),
            Bad::Damaged => write!(f, "is not a table of networks"),
            Bad::Version(v) => write!(f, "is a table of version {v}, which this wlan does not read"),
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Note::Waiting => write!(f, "networks kept wait for the keyring to be unlocked"),
            Note::None => write!(f, "no networks kept yet (/{FILE})"),
            Note::Loaded(n) => write!(f, "{n} network{} kept, loaded from /{FILE}", plural(*n)),
            Note::SetAside(why) => write!(f, "/{FILE} {why}: set aside as /{BAD_FILE}; starting with no networks kept"),
            Note::Stuck(why) => write!(f, "/{FILE} {why}, and could not be set aside: nothing is written this run, so it stays as it is"),
            Note::Kept(n) => write!(f, "{n} network{} kept in /{FILE}, sealed by the keyring", plural(*n)),
            Note::Failed(what) => write!(f, "networks kept: {what} (tried again later)"),
            Note::Absent => write!(f, "no keyring.wifi: networks are kept for this run alone"),
        }
    }
}

/// Where the keeper is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Not read yet: a load is due (at the start, or after a failure).
    Unread,
    /// The ring is locked: a load is due once it is unlocked.
    Waiting,
    /// Read (or there was none): stores write.
    Ready,
    /// Nothing is written this run.
    Off,
}

/// What a load did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// Ready: the file's networks, if any, are among `networks`.
    Loaded,
    /// The ring is locked: wait for it (WaitUnlocked), then load again.
    Wait,
    /// The file service or keyd failed: load again in a while.
    Later,
    Off,
}

const SAID_WAITING: u8 = 1;
const SAID_FAILED: u8 = 2;

/// The networks kept, and the table on disk.
pub struct Keeper {
    phase: Phase,
    networks: Vec<Known>,
    /// Names forgotten before the file was read: left out of it then.
    forgotten: Vec<Vec<u8>>,
    /// What the file holds, unsealed, as last read or written; None if
    /// there is no file.
    written: Option<Vec<u8>>,
    said: u8,
}

impl Default for Keeper {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        if let Some(written) = self.written.as_mut() {
            crypto::ct::wipe(written);
        }
    }
}

impl Keeper {
    pub const fn new() -> Keeper {
        Keeper { phase: Phase::Unread, networks: Vec::new(), forgotten: Vec::new(), written: None, said: 0 }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The networks kept, the run's and (once loaded) the file's.
    pub fn networks(&self) -> &[Known] {
        &self.networks
    }

    /// The passphrase kept for `ssid`.
    pub fn passphrase(&self, ssid: &[u8]) -> Option<&[u8]> {
        self.networks.iter().find(|k| k.ssid == ssid).map(|k| k.passphrase.as_slice())
    }

    /// `ssid` kept with `passphrase` (replacing one kept for it). False
    /// if either is one WPA does not allow, or `NETWORKS_MAX` are kept
    /// already. The caller then stores.
    pub fn add(&mut self, ssid: &[u8], passphrase: &[u8]) -> bool {
        if !ssid_allowed(ssid) || !secret_allowed(passphrase) {
            return false;
        }
        self.forgotten.retain(|name| name != ssid);
        if let Some(known) = self.networks.iter_mut().find(|k| k.ssid == ssid) {
            crypto::ct::wipe(&mut known.passphrase);
            known.passphrase = passphrase.to_vec();
            return true;
        }
        if self.networks.len() >= NETWORKS_MAX {
            return false;
        }
        self.networks.push(Known { ssid: ssid.to_vec(), passphrase: passphrase.to_vec() });
        true
    }

    /// `ssid` no longer kept: true if it was (or, before the file was
    /// read, may be there). The caller then stores.
    pub fn forget(&mut self, ssid: &[u8]) -> bool {
        let before = self.networks.len();
        self.networks.retain(|k| k.ssid != ssid);
        let unread = self.phase != Phase::Ready;
        if unread && !self.forgotten.iter().any(|name| name == ssid) {
            self.forgotten.push(ssid.to_vec());
        }
        self.networks.len() != before || unread
    }

    fn once(&mut self, bit: u8, note: Note, say: &mut dyn FnMut(Note)) {
        if self.said & bit == 0 {
            self.said |= bit;
            say(note);
        }
    }

    fn wait(&mut self, say: &mut dyn FnMut(Note)) -> Load {
        self.phase = Phase::Waiting;
        self.once(SAID_WAITING, Note::Waiting, say);
        Load::Wait
    }

    fn later(&mut self, what: &'static str, say: &mut dyn FnMut(Note)) -> Load {
        self.phase = Phase::Unread;
        self.once(SAID_FAILED, Note::Failed(what), say);
        Load::Later
    }

    fn absent(&mut self, say: &mut dyn FnMut(Note)) -> Load {
        self.phase = Phase::Off;
        say(Note::Absent);
        Load::Off
    }

    fn ready(&mut self, written: Option<Vec<u8>>) {
        self.phase = Phase::Ready;
        if let Some(old) = self.written.as_mut() {
            crypto::ct::wipe(old);
        }
        self.written = written;
        self.forgotten.clear();
    }

    fn set_aside(&mut self, store: &mut dyn Store, why: Bad, say: &mut dyn FnMut(Note)) -> Load {
        if store.rename(FILE, BAD_FILE) {
            self.ready(None);
            say(Note::SetAside(why));
            Load::Loaded
        } else {
            self.phase = Phase::Off;
            say(Note::Stuck(why));
            Load::Off
        }
    }

    /// The file read, unsealed, decoded and added to the run's networks
    /// - from Unread or Waiting; from Ready and Off nothing is read.
    pub fn load(&mut self, store: &mut dyn Store, sealer: &mut dyn Sealer, say: &mut dyn FnMut(Note)) -> Load {
        match self.phase {
            Phase::Ready => return Load::Loaded,
            Phase::Off => return Load::Off,
            Phase::Unread | Phase::Waiting => {}
        }
        let mut sealed = alloc::vec![0u8; SEALED_MAX];
        let length = match store.read(FILE, &mut sealed) {
            Read::Missing => {
                self.ready(None);
                say(Note::None);
                return Load::Loaded;
            }
            Read::TooLong => return self.set_aside(store, Bad::TooLong, say),
            Read::Failed => return self.later("its file could not be read", say),
            Read::Bytes(n) if n > SEALED_MAX => return self.set_aside(store, Bad::TooLong, say),
            Read::Bytes(n) => n,
        };
        let mut plain = [0u8; SEALED_MAX];
        let result = match sealer.unseal(&sealed[..length], &mut plain) {
            Sealed::Locked => self.wait(say),
            Sealed::Failed => self.later("the keyring did not open its file", say),
            Sealed::Absent => self.absent(say),
            Sealed::Forged => self.set_aside(store, Bad::Forged, say),
            Sealed::Done(n) if n > ENCODED_MAX => self.set_aside(store, Bad::TooLong, say),
            Sealed::Done(n) => match decode(&plain[..n]) {
                Err(Refused::Version(v)) => self.set_aside(store, Bad::Version(v), say),
                Err(Refused::Damaged) => self.set_aside(store, Bad::Damaged, say),
                Ok(loaded) => {
                    let count = loaded.len();
                    for known in loaded {
                        let newer = self.networks.iter().any(|k| k.ssid == known.ssid);
                        let forgotten = self.forgotten.contains(&known.ssid);
                        if !newer && !forgotten && self.networks.len() < NETWORKS_MAX {
                            self.networks.push(known);
                        }
                    }
                    self.ready(Some(plain[..n].to_vec()));
                    say(Note::Loaded(count));
                    Load::Loaded
                }
            },
        };
        crypto::ct::wipe(&mut plain);
        result
    }

    /// The table written, if it changed - only when Ready. A locked ring
    /// makes it Waiting (a load is due once it is unlocked, then a store
    /// again); keyd's or the file service's failure is said once, and the
    /// next store tries again.
    pub fn store(&mut self, store: &mut dyn Store, sealer: &mut dyn Sealer, say: &mut dyn FnMut(Note)) {
        if self.phase != Phase::Ready {
            return;
        }
        let mut plain = [0u8; ENCODED_MAX];
        let Some(n) = encode(&self.networks, &mut plain) else {
            self.once(SAID_FAILED, Note::Failed("the table could not be written as one"), say);
            return;
        };
        let unchanged = match self.written.as_ref() {
            Some(old) => old[..] == plain[..n],
            // No file, and nothing to keep: none made.
            None => self.networks.is_empty(),
        };
        if !unchanged {
            self.write(store, sealer, &plain[..n], say);
        }
        crypto::ct::wipe(&mut plain);
    }

    fn write(&mut self, store: &mut dyn Store, sealer: &mut dyn Sealer, plain: &[u8], say: &mut dyn FnMut(Note)) {
        let mut sealed = [0u8; SEALED_MAX];
        let length = match sealer.seal(plain, &mut sealed) {
            Sealed::Done(n) if n <= SEALED_MAX => n,
            Sealed::Locked => {
                self.wait(say);
                return;
            }
            Sealed::Absent => {
                self.absent(say);
                return;
            }
            Sealed::Done(_) | Sealed::Forged | Sealed::Failed => {
                self.once(SAID_FAILED, Note::Failed("the keyring did not seal the table"), say);
                return;
            }
        };
        let written = store.make_directory(PARENT) && store.make_directory(DIRECTORY) && store.write(NEW_FILE, &sealed[..length]) && store.rename(NEW_FILE, FILE);
        if !written {
            self.once(SAID_FAILED, Note::Failed("the table could not be written"), say);
            return;
        }
        self.ready(Some(plain.to_vec()));
        say(Note::Kept(self.networks.len()));
    }
}

#[cfg(test)]
#[path = "keep_tests.rs"]
mod tests;
