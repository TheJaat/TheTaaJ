//! btd's bonds kept across boots (bt-keyring-1, K219): what
//! `bluetooth::keep` decides, given the file service and keyd's
//! keyring.bluetooth - the system ring's sealing key `bluetooth.bonds`,
//! opened or made there, and nothing else of the keyring.
//!
//! btd calls `load` at its start and when `due` says, `store` whenever
//! its bonds change, and waits on `waiting_on` with its other objects.
//! While the ring is locked one WaitUnlocked is kept open with keyd, and
//! answered once the ring is unlocked: no polling of keyd, no spinning.
//! When keyd or the file service fails, or keyd's answer is not OK, the
//! load is tried again `AGAIN` later.

use bluetooth::classic;
use bluetooth::keep::{self, Keeper, Load, Note, Phase, Read, Sealed, Sealer, Store, SEALED_MAX};
use bluetooth::le::{self, Stored};

use crate::files::{FileError, Files, Status};
use crate::keyring::{Key, KeyError, Keyring, Waiting, FORGED, LOCKED};
use crate::Handle;

/// How long after a failure a load is tried again: 2 s.
pub const AGAIN: u64 = 200;

/// The file service, as `keep` asks it.
struct Disk<'a>(&'a Files);

impl Store for Disk<'_> {
    fn read(&mut self, path: &str, into: &mut [u8]) -> Read {
        let mut length = 0usize;
        let mut long = false;
        let read = self.0.read(path, |piece| {
            match into.get_mut(length..length + piece.len()) {
                Some(place) if !long => place.copy_from_slice(piece),
                _ => long = true,
            }
            length += piece.len();
        });
        match read {
            Ok(_) if long => Read::TooLong,
            Ok(_) => Read::Bytes(length),
            Err(FileError::Refused(Status::NotFound)) => Read::Missing,
            Err(_) => Read::Failed,
        }
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        self.0.write(path, bytes).is_ok_and(|written| written == bytes.len() as u64)
    }

    fn rename(&mut self, from: &str, to: &str) -> bool {
        self.0.rename(from, to).is_ok()
    }

    fn make_directory(&mut self, path: &str) -> bool {
        matches!(self.0.make_directory(path), Ok(()) | Err(FileError::Refused(Status::Exists)))
    }
}

/// keyd's key `keep::KEY`, opened (or made) when first needed, and again
/// after keyd closed it (the ring locked).
struct Ring<'a> {
    ring: Option<&'a Keyring>,
    key: &'a mut Option<Key>,
}

impl Ring<'_> {
    /// `what` done with the key: a key closed meanwhile opened again
    /// once; a locked ring Locked.
    fn with(&mut self, what: &mut dyn FnMut(&Key) -> Result<alloc::vec::Vec<u8>, KeyError>, out: &mut [u8; SEALED_MAX]) -> Sealed {
        let Some(ring) = self.ring else { return Sealed::Absent };
        for _ in 0..2 {
            if self.key.is_none() {
                match ring.bluetooth_key(keep::KEY) {
                    Ok(key) => *self.key = Some(key),
                    Err(KeyError::Refused(LOCKED, _)) => return Sealed::Locked,
                    Err(_) => return Sealed::Failed,
                }
            }
            let Some(key) = self.key.as_ref() else { return Sealed::Failed };
            match what(key) {
                Ok(mut bytes) => {
                    let done = match out.get_mut(..bytes.len()) {
                        Some(place) => {
                            place.copy_from_slice(&bytes);
                            Sealed::Done(bytes.len())
                        }
                        None => Sealed::Failed,
                    };
                    crypto::ct::wipe(&mut bytes);
                    return done;
                }
                Err(KeyError::Refused(FORGED, _)) => return Sealed::Forged,
                Err(KeyError::Refused(LOCKED, _)) => return Sealed::Locked,
                // Closed by keyd (the ring locked, or keyd started
                // again): opened again, once.
                Err(KeyError::Unreachable(_)) => *self.key = None,
                Err(_) => return Sealed::Failed,
            }
        }
        Sealed::Failed
    }
}

impl Sealer for Ring<'_> {
    fn seal(&mut self, data: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed {
        self.with(&mut |key| key.seal(keep::AAD, data), out)
    }

    fn unseal(&mut self, sealed: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed {
        self.with(&mut |key| key.unseal(keep::AAD, sealed), out)
    }
}

/// btd's kept bonds: the keeper, keyd, the file service, and the wait.
pub struct Kept {
    keeper: Keeper,
    ring: Option<Keyring>,
    key: Option<Key>,
    files: Option<Files>,
    waiting: Option<Waiting>,
    /// When a load is due again after a failure.
    again_at: Option<u64>,
    /// No file service: nothing kept this run.
    off: bool,
}

fn say(note: Note) {
    crate::println!("[btd] {note}");
}

impl Kept {
    /// keyring.bluetooth and the files, from btd's names. Nothing is
    /// asked of either yet.
    pub fn new() -> Kept {
        let files = crate::services().and_then(|services| services.lookup("files").ok()).map(Files::new);
        Kept { keeper: Keeper::new(), ring: Keyring::bluetooth(), key: None, files, waiting: None, again_at: None, off: false }
    }

    /// The file read into `le` and `classic` (emptied first), if a load
    /// is due: true if bonds may have been read - the caller merges them
    /// into what it has (`keep::merge`) and stores the result.
    pub fn load(&mut self, le: &mut [Option<Stored>; le::BONDS], classic: &mut [Option<classic::Bond>; classic::BONDS], now: u64) -> bool {
        *le = [None; le::BONDS];
        *classic = [None; classic::BONDS];
        if matches!(self.keeper.phase(), Phase::Ready | Phase::Off) {
            return false;
        }
        if self.off {
            return false;
        }
        let Some(files) = self.files.as_ref() else {
            crate::println!("[btd] no file service: bonds are kept for this run alone");
            self.off = true;
            return false;
        };
        self.again_at = None;
        let mut ring = Ring { ring: self.ring.as_ref(), key: &mut self.key };
        match self.keeper.load(&mut Disk(files), &mut ring, le, classic, &mut say) {
            Load::Loaded => {
                self.waiting = None;
                true
            }
            Load::Wait => {
                self.wait(now);
                false
            }
            Load::Later => {
                self.again_at = Some(now + AGAIN);
                false
            }
            Load::Off => false,
        }
    }

    /// The bonds written, if they changed and the file has been read.
    pub fn store(&mut self, le: &[Option<Stored>; le::BONDS], classic: &[Option<classic::Bond>; classic::BONDS], now: u64) {
        let Some(files) = self.files.as_ref().filter(|_| !self.off) else { return };
        let le_list: alloc::vec::Vec<Stored> = le.iter().flatten().copied().collect();
        let classic_list: alloc::vec::Vec<classic::Bond> = classic.iter().flatten().copied().collect();
        let mut ring = Ring { ring: self.ring.as_ref(), key: &mut self.key };
        self.keeper.store(&mut Disk(files), &mut ring, &le_list, &classic_list, &mut say);
        if self.keeper.phase() == Phase::Waiting {
            self.wait(now);
        }
        wipe_list(le_list, classic_list);
    }

    /// Whether a load is due: keyd answered the wait (the ring unlocked,
    /// or keyd stopped: tried again), or a failure's pause is over.
    pub fn due(&mut self, now: u64) -> bool {
        if let Some(waiting) = self.waiting.as_ref() {
            match waiting.answered(now) {
                None => return false,
                Some(Ok(())) => {
                    self.waiting = None;
                    return true;
                }
                // keyd refused, or stopped: asked again after a pause,
                // so a keyd that answers at once is not asked on and on.
                Some(Err(_)) => {
                    self.waiting = None;
                    self.again_at = Some(now + AGAIN);
                    return false;
                }
            }
        }
        match self.again_at {
            Some(at) if now >= at => {
                self.again_at = None;
                true
            }
            _ => false,
        }
    }

    /// What to wait on beside btd's own: keyd's answer to the wait.
    pub fn waiting_on(&self) -> Option<Handle> {
        self.waiting.as_ref().map(Waiting::channel)
    }

    /// The next time `due` may say yes without anything to wait on.
    pub fn again_at(&self) -> Option<u64> {
        self.again_at
    }

    /// A WaitUnlocked kept with keyd, if there is none: keyd answers it
    /// once the ring is unlocked. If it cannot be asked, a load is tried
    /// again after a pause instead.
    fn wait(&mut self, now: u64) {
        if self.waiting.is_some() {
            return;
        }
        match self.ring.as_ref().map(|ring| ring.wait_unlocked("")) {
            Some(Ok(waiting)) => self.waiting = Some(waiting),
            _ => self.again_at = Some(now + AGAIN),
        }
    }
}

impl Default for Kept {
    fn default() -> Self {
        Self::new()
    }
}

/// The copies' keys wiped.
fn wipe_list(mut le: alloc::vec::Vec<Stored>, mut classic: alloc::vec::Vec<classic::Bond>) {
    for stored in le.iter_mut() {
        crypto::ct::wipe(&mut stored.bond.ltk.0);
        if let Some(irk) = stored.bond.peer_irk.as_mut() {
            crypto::ct::wipe(&mut irk.0);
        }
    }
    for bond in classic.iter_mut() {
        crypto::ct::wipe(&mut bond.key.0);
    }
}
