//! The bonds kept across boots (bt-keyring-1, K219): btd's bond table
//! (`bonds`' form) sealed by the keyring with the system ring's key
//! `bluetooth.bonds`, in one file under btd's own directory, written
//! whole or not at all, and read back at the start.
//!
//! What is decided here, host-tested; btd gives the file service and
//! keyd (`Store`, `Sealer`) and prints the notes:
//!
//! - **A locked ring.** btd works unbonded, says once "bonds wait for
//!   the keyring to be unlocked" (`Note::Waiting`), and waits for keyd's
//!   answer to WaitUnlocked; then it loads (`Keeper::load` again) and
//!   writes what it has.
//! - **Nothing written before the file is read.** Until a load has read
//!   the file - or found there is none - `store` writes nothing: a bond
//!   made while the ring was locked must not replace the table on disk
//!   with one that has only it. A load while bonds were made meanwhile
//!   adds the file's to them (`merge`), and the next store writes both.
//! - **A bad file** - damaged, longer than any table, not unsealed by
//!   the key (changed, or another machine's), or of a version this build
//!   does not read: said once, renamed `bonds.bad` (an older one
//!   replaced), and btd starts with no bonds. If it cannot be renamed,
//!   nothing is written for the run, so it stays as it is.
//! - **Written whole**: sealed, written to `bonds.new`, renamed over the
//!   file (TaajFS's rename is one commit). An unchanged table is not
//!   written again.
//! - **Keys**: never in a note. The plain table is wiped after each use.

use core::fmt;

use crate::bonds::{self, Refused, ENCODED_MAX};
use crate::classic;
use crate::le::{self, Stored};

/// btd's directory, its parent, and the files in it.
pub const PARENT: &str = "var";
pub const DIRECTORY: &str = "var/bluetooth";
pub const FILE: &str = "var/bluetooth/bonds";
pub const NEW_FILE: &str = "var/bluetooth/bonds.new";
pub const BAD_FILE: &str = "var/bluetooth/bonds.bad";
/// The system ring's sealing key the table is sealed with: a name
/// keyring.bluetooth reaches.
pub const KEY: &str = "bluetooth.bonds";
/// What the seal is bound to, beside the key: a table sealed for
/// anything else under the same key does not open as this one.
pub const AAD: &[u8] = b"TheTaaJ Bluetooth bonds";
/// The seal's extra bytes (keyring's SEALED_EXTRA: nonce and tag).
pub const SEAL_EXTRA: usize = 40;
/// The longest sealed table.
pub const SEALED_MAX: usize = ENCODED_MAX + SEAL_EXTRA;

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

/// The file service, as btd has it.
pub trait Store {
    /// `path` read into `into`.
    fn read(&mut self, path: &str, into: &mut [u8]) -> Read;
    /// `path` made or replaced with `bytes`, all of them; true if so.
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
    /// No keyring.bluetooth: nothing is kept across boots this run.
    Absent,
}

/// The keyring's key `KEY`, as btd has it.
pub trait Sealer {
    /// `data` sealed (bound to `AAD`) into `out`.
    fn seal(&mut self, data: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed;
    /// What `seal` made, opened into `out`.
    fn unseal(&mut self, sealed: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed;
}

/// Why a file was set aside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// Longer than any sealed table.
    TooLong,
    /// The key did not open it.
    Forged,
    /// Opened, but not a table `bonds::decode` takes.
    Damaged,
    /// Opened: a table of another version.
    Version(u8),
}

/// What btd says, a line each. No key is in any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The first time the ring was found locked.
    Waiting,
    /// No file: no bonds kept yet.
    None,
    /// The file read: how many bonds of each.
    Loaded { le: usize, classic: usize },
    /// The file set aside as BAD_FILE, and why.
    SetAside(Bad),
    /// The file was bad and could not be set aside.
    Stuck(Bad),
    /// The table written: how many bonds of each.
    Kept { le: usize, classic: usize },
    /// The first failure to read, unseal or write, of the run.
    Failed(&'static str),
    /// No keyring.bluetooth.
    Absent,
}

impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Bad::TooLong => write!(f, "is longer than any table"),
            Bad::Forged => write!(f, "did not unseal (changed, or sealed by another machine's keyring)"),
            Bad::Damaged => write!(f, "is not a bond table"),
            Bad::Version(v) => write!(f, "is a table of version {v}, which this btd does not read"),
        }
    }
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Note::Waiting => write!(f, "bonds wait for the keyring to be unlocked: paired devices are not kept across boots until then"),
            Note::None => write!(f, "no bonds kept yet (/{FILE})"),
            Note::Loaded { le, classic } => write!(f, "bonds loaded from /{FILE}: {le} LE, {classic} classic"),
            Note::SetAside(why) => write!(f, "/{FILE} {why}: set aside as /{BAD_FILE}; starting with no bonds"),
            Note::Stuck(why) => write!(f, "/{FILE} {why}, and could not be set aside: no bonds are written this run, so it stays as it is"),
            Note::Kept { le, classic } => write!(f, "bonds kept in /{FILE}: {le} LE, {classic} classic, sealed by the keyring"),
            Note::Failed(what) => write!(f, "bonds: {what} (tried again later)"),
            Note::Absent => write!(f, "no keyring.bluetooth: bonds are kept for this run alone"),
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
    /// Nothing is written this run: no keyring.bluetooth, or a bad file
    /// that could not be set aside.
    Off,
}

/// What a load did, for btd.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// Ready: the file's bonds, if any, are in the tables given.
    Loaded,
    /// The ring is locked: wait for it (WaitUnlocked), then load again.
    Wait,
    /// The file service or keyd failed: load again in a while.
    Later,
    /// Off for the run.
    Off,
}

const SAID_WAITING: u8 = 1;
const SAID_FAILED: u8 = 2;

/// The table on disk, as btd keeps it.
pub struct Keeper {
    phase: Phase,
    /// What the file holds, unsealed, as last read or written; None if
    /// there is no file.
    written: [u8; ENCODED_MAX],
    written_length: Option<usize>,
    said: u8,
}

impl Default for Keeper {
    fn default() -> Self {
        Self::new()
    }
}

/// Zeros over the plain table, not taken out as a dead store.
fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned, exclusive reference to a byte.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

impl Keeper {
    pub const fn new() -> Keeper {
        Keeper { phase: Phase::Unread, written: [0; ENCODED_MAX], written_length: None, said: 0 }
    }

    pub fn phase(&self) -> Phase {
        self.phase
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

    fn set_aside(&mut self, store: &mut dyn Store, why: Bad, say: &mut dyn FnMut(Note)) -> Load {
        if store.rename(FILE, BAD_FILE) {
            self.phase = Phase::Ready;
            self.written_length = None;
            say(Note::SetAside(why));
            Load::Loaded
        } else {
            self.phase = Phase::Off;
            say(Note::Stuck(why));
            Load::Off
        }
    }

    /// The file read, unsealed and decoded into `le` and `classic`
    /// (emptied first) - from Unread or Waiting; from Ready and Off
    /// nothing is read (Loaded and Off, the tables left empty).
    pub fn load(
        &mut self,
        store: &mut dyn Store,
        sealer: &mut dyn Sealer,
        le: &mut [Option<Stored>; le::BONDS],
        classic: &mut [Option<classic::Bond>; classic::BONDS],
        say: &mut dyn FnMut(Note),
    ) -> Load {
        *le = [None; le::BONDS];
        *classic = [None; classic::BONDS];
        match self.phase {
            Phase::Ready => return Load::Loaded,
            Phase::Off => return Load::Off,
            Phase::Unread | Phase::Waiting => {}
        }
        let mut sealed = [0u8; SEALED_MAX];
        let length = match store.read(FILE, &mut sealed) {
            Read::Missing => {
                self.phase = Phase::Ready;
                self.written_length = None;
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
            Sealed::Done(n) => match bonds::decode(&plain[..n], le, classic) {
                Err(Refused::Version(v)) => self.set_aside(store, Bad::Version(v), say),
                Err(Refused::Damaged) => self.set_aside(store, Bad::Damaged, say),
                Ok((le_count, classic_count)) => {
                    self.phase = Phase::Ready;
                    self.written[..n].copy_from_slice(&plain[..n]);
                    self.written_length = Some(n);
                    say(Note::Loaded { le: le_count, classic: classic_count });
                    Load::Loaded
                }
            },
        };
        wipe(&mut plain);
        result
    }

    /// The table written, if it changed - only when Ready. A locked ring
    /// makes it Waiting (a load is due once it is unlocked, then a store
    /// again); keyd's or the file service's failure is said once, and the
    /// next store tries again.
    pub fn store(&mut self, store: &mut dyn Store, sealer: &mut dyn Sealer, le: &[Stored], classic: &[classic::Bond], say: &mut dyn FnMut(Note)) {
        if self.phase != Phase::Ready {
            return;
        }
        let mut plain = [0u8; ENCODED_MAX];
        let Some(n) = bonds::encode(le, classic, &mut plain) else {
            self.once(SAID_FAILED, Note::Failed("the table could not be written as one"), say);
            return;
        };
        let unchanged = match self.written_length {
            Some(old) => self.written[..old] == plain[..n],
            // No file, and nothing to keep: none made.
            None => le.is_empty() && classic.is_empty(),
        };
        if !unchanged {
            self.write(store, sealer, &plain[..n], le.len(), classic.len(), say);
        }
        wipe(&mut plain);
    }

    fn write(&mut self, store: &mut dyn Store, sealer: &mut dyn Sealer, plain: &[u8], le: usize, classic: usize, say: &mut dyn FnMut(Note)) {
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
        let written = store.make_directory(PARENT)
            && store.make_directory(DIRECTORY)
            && store.write(NEW_FILE, &sealed[..length])
            && store.rename(NEW_FILE, FILE);
        if !written {
            self.once(SAID_FAILED, Note::Failed("the table could not be written"), say);
            return;
        }
        self.written[..plain.len()].copy_from_slice(plain);
        self.written_length = Some(plain.len());
        say(Note::Kept { le, classic });
    }
}

/// The bonds of `loaded_le` and `loaded_classic` for devices `le` and
/// `classic` have none of, put in their free places - a load's while
/// the run had bonds already (made while the ring was locked: those
/// are newer, and stay). How many of each were added.
pub fn merge(
    loaded_le: &[Option<Stored>; le::BONDS],
    loaded_classic: &[Option<classic::Bond>; classic::BONDS],
    le: &mut [Option<Stored>; le::BONDS],
    classic: &mut [Option<classic::Bond>; classic::BONDS],
) -> (usize, usize) {
    let mut added = (0, 0);
    for stored in loaded_le.iter().flatten() {
        if !new_le(stored, le.iter().flatten()) {
            continue;
        }
        if let Some(place) = le.iter_mut().find(|p| p.is_none()) {
            *place = Some(*stored);
            added.0 += 1;
        }
    }
    for bond in loaded_classic.iter().flatten() {
        if !new_classic(bond, classic.iter().flatten()) {
            continue;
        }
        if let Some(place) = classic.iter_mut().find(|p| p.is_none()) {
            *place = Some(*bond);
            added.1 += 1;
        }
    }
    added
}

/// Whether none of `live` is for `stored`'s device.
pub fn new_le<'a>(stored: &Stored, mut live: impl Iterator<Item = &'a Stored>) -> bool {
    !live.any(|b| bonds::same_device(b, stored))
}

/// Whether none of `live` is for `bond`'s device.
pub fn new_classic<'a>(bond: &classic::Bond, mut live: impl Iterator<Item = &'a classic::Bond>) -> bool {
    !live.any(|b| b.peer == bond.peer)
}

#[cfg(test)]
#[path = "keep_tests.rs"]
mod tests;
