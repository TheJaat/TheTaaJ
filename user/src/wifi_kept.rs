//! wlan's networks kept across boots (k218-wifi-1, K218): what
//! `wifi::keep` decides, given the file service and keyd's keyring.wifi
//! - the system ring's sealing key `wifi.networks`, opened or made
//! there, and nothing else of the keyring.
//!
//! As btd's bonds (`bonds_kept`, bt-k219-1), on a thread of their own:
//! keyd answers nothing while someone's `keyring unlock` runs Argon2id,
//! and wlan's card loop - the network service's card - must not wait on
//! it. wlan hands over what changes (`add`, `forget`) and reads what the
//! keeper has published (`networks`, `loads`) each turn of its loop; the
//! keeper thread does the rest: a load at once and whenever the ring is
//! unlocked (one WaitUnlocked kept open with keyd meanwhile, no
//! polling), a failed load tried again `AGAIN` later, each change
//! stored.

use alloc::sync::Arc;
use alloc::vec::Vec;

use wifi::keep::{self, Keeper, Known, Load, Note, Phase, Read, Sealed, Sealer, Store, SEALED_MAX};

use crate::files::{FileError, Files, Status};
use crate::keyring::{Key, KeyError, Keyring, Waiting, FORGED, LOCKED};
use crate::sync::Mutex;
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
    fn with(&mut self, what: &mut dyn FnMut(&Key) -> Result<Vec<u8>, KeyError>, out: &mut [u8; SEALED_MAX]) -> Sealed {
        let Some(ring) = self.ring else { return Sealed::Absent };
        for _ in 0..2 {
            if self.key.is_none() {
                match ring.wifi_key(keep::KEY) {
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

fn say(note: Note) {
    crate::println!("[wlan] {note}");
}

/// The keeper, keyd, the file service and the wait - the keeper thread's.
struct Kept {
    keeper: Keeper,
    ring: Option<Keyring>,
    key: Option<Key>,
    files: Option<Files>,
    waiting: Option<Waiting>,
    again_at: Option<u64>,
    /// No file service: nothing kept this run.
    off: bool,
}

impl Kept {
    /// keyring.wifi and the files, from wlan's names (its startup handle
    /// 2, wlan.service's `grant names send`). Nothing asked of either yet.
    fn new(names: Option<Handle>) -> Kept {
        let services = names.map(crate::services::Services::new);
        let files = services.as_ref().and_then(|services| services.lookup("files").ok()).map(Files::new);
        let ring = services.as_ref().and_then(Keyring::wifi_in);
        Kept { keeper: Keeper::new(), ring, key: None, files, waiting: None, again_at: None, off: false }
    }

    /// A load, if one is due: true if the file was read (or found
    /// missing) now.
    fn load(&mut self, now: u64) -> bool {
        if matches!(self.keeper.phase(), Phase::Ready | Phase::Off) || self.off {
            return false;
        }
        let Some(files) = self.files.as_ref() else {
            crate::println!("[wlan] no file service: networks are kept for this run alone");
            self.off = true;
            return false;
        };
        self.again_at = None;
        let mut ring = Ring { ring: self.ring.as_ref(), key: &mut self.key };
        match self.keeper.load(&mut Disk(files), &mut ring, &mut say) {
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

    /// The table written, if it changed and the file has been read.
    fn store(&mut self, now: u64) {
        let Some(files) = self.files.as_ref().filter(|_| !self.off) else { return };
        let mut ring = Ring { ring: self.ring.as_ref(), key: &mut self.key };
        self.keeper.store(&mut Disk(files), &mut ring, &mut say);
        if self.keeper.phase() == Phase::Waiting {
            self.wait(now);
        }
    }

    /// Whether a load is due: keyd answered the wait, or a failure's
    /// pause is over.
    fn due(&mut self, now: u64) -> bool {
        if let Some(waiting) = self.waiting.as_ref() {
            match waiting.answered(now) {
                None => return false,
                Some(Ok(())) => {
                    self.waiting = None;
                    return true;
                }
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

/// A change wlan hands over.
enum Change {
    Add(Known),
    Forget(Vec<u8>),
}

/// What wlan and the keeper hand each other.
#[derive(Default)]
struct Handed {
    changes: Vec<Change>,
    /// The networks kept, as the keeper last published them (copies:
    /// each passphrase wiped when dropped).
    networks: Vec<Known>,
    phase: Option<Phase>,
    /// How many loads have read the file (or found none).
    loads: u64,
}

/// The keeper thread's stack: the sealed and plain tables (about 1.6 KiB
/// each) and the file client's frames (its buffers on the heap since
/// files-heap-1); 128 KiB, btd's keeper's lesson (bt-keyring-1, bug 6)
/// kept in mind. Only touched pages take memory.
const KEEPER_STACK: usize = 128 * 1024;

/// wlan's side: changes handed over at once; what the keeper published,
/// read without waiting.
pub struct Keeping {
    shared: Arc<Mutex<Handed>>,
    /// Ours: "look" sent on it to the keeper. None: no keeper this run.
    to_keeper: Option<Handle>,
}

impl Keeping {
    /// The keeper thread started, its first load asked at once. If no
    /// thread or channel can be had, wlan says so and keeps networks for
    /// the run alone. `names`: wlan's registry channel (startup handle 2).
    pub fn new(names: Option<Handle>) -> Keeping {
        let shared = Arc::new(Mutex::new(Handed::default()));
        let to_keeper = Self::start(&shared, names);
        if to_keeper.is_none() {
            crate::println!("[wlan] no thread for the networks kept: they are kept for this run alone");
        }
        Keeping { shared, to_keeper }
    }

    fn start(shared: &Arc<Mutex<Handed>>, names: Option<Handle>) -> Option<Handle> {
        let (to_keeper, keeper_in) = crate::channel_create().ok()?;
        let theirs = shared.clone();
        match crate::thread::spawn_with(KEEPER_STACK, move || keeper(&theirs, names, keeper_in)) {
            // Runs for wlan's life: its handle dropped, never joined.
            Ok(_) => Some(to_keeper),
            Err(_) => {
                let _ = crate::close(to_keeper);
                let _ = crate::close(keeper_in);
                None
            }
        }
    }

    fn hand(&mut self, change: Change) {
        let Some(to_keeper) = self.to_keeper else { return };
        self.shared.lock().changes.push(change);
        let _ = crate::send(to_keeper, &[1], &[]);
    }

    /// `ssid` kept with `passphrase` (joined just now).
    pub fn add(&mut self, ssid: &[u8], passphrase: &[u8]) {
        self.hand(Change::Add(Known { ssid: ssid.to_vec(), passphrase: passphrase.to_vec() }));
    }

    /// `ssid` no longer kept: true if it was kept as last published, or
    /// the file has not been read yet (it may be there).
    pub fn forget(&mut self, ssid: &[u8]) -> bool {
        let was = {
            let shared = self.shared.lock();
            shared.networks.iter().any(|k| k.ssid == ssid) || shared.phase != Some(Phase::Ready)
        };
        self.hand(Change::Forget(ssid.to_vec()));
        was
    }

    /// How many loads have read the file: a new one is wlan's cue to join
    /// a network kept.
    pub fn loads(&self) -> u64 {
        self.shared.lock().loads
    }

    /// The networks kept (copies), as last published.
    pub fn networks(&self) -> Vec<Known> {
        self.shared.lock().networks.clone()
    }

    /// Where the keeper is; None before it has said.
    pub fn phase(&self) -> Option<Phase> {
        if self.to_keeper.is_none() {
            return Some(Phase::Off);
        }
        self.shared.lock().phase
    }
}

/// The keeper thread: `Kept` driven - a load at once and whenever it is
/// due, the changes handed over applied and stored, what it has
/// published - waiting between on wlan's "look" and keyd's answer, until
/// `Kept`'s next try. Ends when wlan's end of its channel closes.
fn keeper(shared: &Mutex<Handed>, names: Option<Handle>, from_wlan: Handle) {
    let mut kept = Kept::new(names);
    let mut load = true;
    loop {
        let now = crate::ticks();
        let mut changed = false;
        if load || kept.due(now) {
            load = false;
            if kept.load(now) {
                shared.lock().loads += 1;
                // The run's changes made before the file was read.
                changed = true;
            }
        }
        let changes = core::mem::take(&mut shared.lock().changes);
        for change in changes {
            match change {
                Change::Add(known) => {
                    kept.keeper.add(&known.ssid, &known.passphrase);
                }
                Change::Forget(ssid) => {
                    kept.keeper.forget(&ssid);
                }
            }
            changed = true;
        }
        if changed {
            kept.store(crate::ticks());
        }
        {
            let mut shared = shared.lock();
            if changed || shared.phase != Some(kept.keeper.phase()) {
                shared.networks = kept.keeper.networks().to_vec();
            }
            shared.phase = Some(if kept.off { Phase::Off } else { kept.keeper.phase() });
            if !shared.changes.is_empty() {
                // More handed over meanwhile: applied before any wait.
                continue;
            }
        }
        let mut waiting = [from_wlan; 2];
        let length = match kept.waiting.as_ref().map(Waiting::channel) {
            Some(answer) => {
                waiting[1] = answer;
                2
            }
            None => 1,
        };
        match crate::object_wait_until(&waiting[..length], kept.again_at.unwrap_or(u64::MAX)) {
            Ok(Some(0)) => {
                let mut byte = [0u8; 8];
                if crate::receive(from_wlan, &mut byte, &mut []).is_err() {
                    return;
                }
            }
            Ok(_) => {}
            Err(_) if crate::poll(&[from_wlan]).is_err() => return,
            Err(_) => {}
        }
    }
}
