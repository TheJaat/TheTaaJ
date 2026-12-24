//! btd's bonds kept across boots (bt-keyring-1, K219): what
//! `bluetooth::keep` decides, given the file service and keyd's
//! keyring.bluetooth - the system ring's sealing key `bluetooth.bonds`,
//! opened or made there, and nothing else of the keyring.
//!
//! btd holds a `Keeping`, which runs `Kept` on a thread of its own
//! (bt-k219-1): btd calls `load` when `due` says, `store` whenever its
//! bonds change, and waits on `waiting_on` with its other objects - and
//! none of these waits on keyd or the file service.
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
    ///
    /// `names`: btd's registry channel, its startup handle 6
    /// (btd.service's `grant names send`). Not `crate::services()`: that
    /// is the SERVICES startup slot, which btd is not given - looked up
    /// there, the file service and keyring.bluetooth were never found,
    /// and no bond was kept across a boot (round 3's bt-sim64-test).
    pub fn new(names: Option<Handle>) -> Kept {
        let services = names.map(crate::services::Services::new);
        let files = services.as_ref().and_then(|services| services.lookup("files").ok()).map(Files::new);
        let ring = services.as_ref().and_then(Keyring::bluetooth_in);
        Kept { keeper: Keeper::new(), ring, key: None, files, waiting: None, again_at: None, off: false }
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

/// btd's kept bonds on a thread of their own (bt-k219-1, MaK 524): keyd
/// and the file service are asked only there, so btd's own loop never
/// waits on them. keyd answers nothing while someone's `keyring unlock`
/// runs Argon2id, and `Kept` waits up to keyring.rs's 30 s for an
/// answer - against btd's ping watch of 2 s: on a real unlock, init
/// would have taken btd for hung and started it again.
///
/// btd's loop hands over the bonds to store (`store`: the latest wins,
/// an older one not yet written is wiped) and takes what a load read
/// (`due`, then `load`). The keeper thread holds `Kept` and does the
/// rest as before: one WaitUnlocked kept with keyd while the ring is
/// locked, a failed load tried again `AGAIN` later. Between the two: a
/// lock around what is handed over, and a channel each way whose byte
/// means "look" - the keeper waits on its channel and keyd's answer,
/// btd's loop on its own channel with its other objects.
pub struct Keeping {
    shared: alloc::sync::Arc<crate::sync::Mutex<Handed>>,
    /// Ours: "look" sent on it to the keeper. None: no keeper this run.
    to_keeper: Option<Handle>,
    /// Ours: the keeper's "a load was read", waited on by btd.
    from_keeper: Option<Handle>,
}

/// Bonds as handed over: copies, wiped when dropped by `wipe_list`.
type Lists = (alloc::vec::Vec<Stored>, alloc::vec::Vec<classic::Bond>);

/// What btd's loop and the keeper hand each other.
#[derive(Default)]
struct Handed {
    /// The bonds to store, the latest.
    want: Option<Lists>,
    /// What a load read, not yet taken.
    loaded: Option<Lists>,
}

/// The keeper thread's stack: `Keeper`'s sealed buffers are on it, and
/// so are the file client's requests and replies (keyd's answers are on
/// the heap).
///
/// 256 KiB, not 64 (bt-keyring-1, bug 6): the file client keeps its
/// requests and replies on the stack, 16 KiB each (`[0u8; MESSAGE_MAX]`,
/// 90 of them in files.rs), and one write nests two - a 32 KiB frame.
/// With keyd's call and the keeper's own tables on top, the first store
/// with the ring unlocked ran into the guard page: btd killed by a page
/// fault, restarted, every bond it held lost (round 3's bt-sim64-test).
/// As init's reader thread (bug 13 of m5-boot-1). Only touched pages
/// take memory. Since files-heap-1 (K295) the file client's buffers
/// are on the heap (message_buffer.rs): its frames are a few hundred
/// bytes each (a store's largest was 33 KiB, now 408 bytes). The 256
/// KiB stays until a full test has shown less is enough.
const KEEPER_STACK: usize = 256 * 1024;

fn lists(le: &[Option<Stored>; le::BONDS], classic: &[Option<classic::Bond>; classic::BONDS]) -> Lists {
    (le.iter().flatten().copied().collect(), classic.iter().flatten().copied().collect())
}

/// `lists` back into arrays (emptied first), the lists wiped.
fn arrays(from: Lists, le: &mut [Option<Stored>; le::BONDS], classic: &mut [Option<classic::Bond>; classic::BONDS]) {
    *le = [None; le::BONDS];
    *classic = [None; classic::BONDS];
    for (place, stored) in le.iter_mut().zip(from.0.iter()) {
        *place = Some(*stored);
    }
    for (place, bond) in classic.iter_mut().zip(from.1.iter()) {
        *place = Some(*bond);
    }
    wipe_list(from.0, from.1);
}

/// The arrays' keys wiped.
fn wipe_arrays(le: &mut [Option<Stored>; le::BONDS], classic: &mut [Option<classic::Bond>; classic::BONDS]) {
    for stored in le.iter_mut().flatten() {
        crypto::ct::wipe(&mut stored.bond.ltk.0);
        if let Some(irk) = stored.bond.peer_irk.as_mut() {
            crypto::ct::wipe(&mut irk.0);
        }
    }
    for bond in classic.iter_mut().flatten() {
        crypto::ct::wipe(&mut bond.key.0);
    }
}

/// `put` into `place`, the bonds it held before wiped.
fn replace(place: &mut Option<Lists>, put: Lists) {
    if let Some((le, classic)) = place.replace(put) {
        wipe_list(le, classic);
    }
}

impl Keeping {
    /// The keeper thread started, its first load asked at once. If no
    /// thread or channel can be had, btd keeps its bonds for the run
    /// alone, said: every call then does nothing.
    /// `names`: btd's registry channel (see `Kept::new`).
    pub fn new(names: Option<Handle>) -> Keeping {
        let shared = alloc::sync::Arc::new(crate::sync::Mutex::new(Handed::default()));
        match Self::start(&shared, names) {
            Some((to_keeper, from_keeper)) => Keeping { shared, to_keeper: Some(to_keeper), from_keeper: Some(from_keeper) },
            None => {
                crate::println!("[btd] no thread for the kept bonds: bonds are kept for this run alone");
                Keeping { shared, to_keeper: None, from_keeper: None }
            }
        }
    }

    /// The two channels made and the thread started: ours of each.
    fn start(shared: &alloc::sync::Arc<crate::sync::Mutex<Handed>>, names: Option<Handle>) -> Option<(Handle, Handle)> {
        let (to_keeper, keeper_in) = crate::channel_create().ok()?;
        let Ok((keeper_out, from_keeper)) = crate::channel_create() else {
            let _ = crate::close(to_keeper);
            let _ = crate::close(keeper_in);
            return None;
        };
        let theirs = shared.clone();
        match crate::thread::spawn_with(KEEPER_STACK, move || keeper(&theirs, names, keeper_in, keeper_out)) {
            // The thread runs for btd's life: its handle dropped, never
            // joined (a dropped JoinHandle leaves the thread running).
            Ok(_) => Some((to_keeper, from_keeper)),
            Err(_) => {
                for handle in [to_keeper, keeper_in, keeper_out, from_keeper] {
                    let _ = crate::close(handle);
                }
                None
            }
        }
    }

    /// The bonds handed to the keeper to store: at once, whatever keyd
    /// and the files are doing.
    pub fn store(&mut self, le: &[Option<Stored>; le::BONDS], classic: &[Option<classic::Bond>; classic::BONDS], _now: u64) {
        let Some(to_keeper) = self.to_keeper else { return };
        replace(&mut self.shared.lock().want, lists(le, classic));
        // Full: the keeper has a "look" waiting already.
        let _ = crate::send(to_keeper, &[1], &[]);
    }

    /// Whether a load was read and waits to be taken (`load`).
    pub fn due(&mut self, _now: u64) -> bool {
        // The keeper's bytes taken: they only say "look".
        if let Some(from) = self.from_keeper {
            let mut byte = [0u8; 8];
            loop {
                match crate::poll(&[from]) {
                    Ok(Some(_)) if crate::receive(from, &mut byte, &mut []).is_ok() => {}
                    Ok(_) => break,
                    // The keeper gone (its end closed): not waited on again.
                    Err(_) => {
                        let _ = crate::close(from);
                        self.from_keeper = None;
                        crate::println!("[btd] the kept bonds' thread ended: bonds are kept for this run alone");
                        break;
                    }
                }
            }
        }
        self.shared.lock().loaded.is_some()
    }

    /// What a load read, into `le` and `classic` (emptied first): true if
    /// there was one - the caller merges it (`keep::merge`) and stores.
    pub fn load(&mut self, le: &mut [Option<Stored>; le::BONDS], classic: &mut [Option<classic::Bond>; classic::BONDS], _now: u64) -> bool {
        let taken = self.shared.lock().loaded.take();
        match taken {
            Some(read) => {
                arrays(read, le, classic);
                true
            }
            None => {
                *le = [None; le::BONDS];
                *classic = [None; classic::BONDS];
                false
            }
        }
    }

    /// What btd waits on beside its own: the keeper's "a load was read".
    pub fn waiting_on(&self) -> Option<Handle> {
        self.from_keeper
    }

    /// No pause of btd's own: the keeper keeps its own times.
    pub fn again_at(&self) -> Option<u64> {
        None
    }
}


/// The keeper thread: `Kept` driven - a load at once and whenever it is
/// due, the bonds handed over stored - waiting between on btd's "look"
/// and keyd's answer, until `Kept`'s next try. Ends when btd's end of
/// its channel closes.
fn keeper(shared: &crate::sync::Mutex<Handed>, names: Option<Handle>, from_btd: Handle, to_btd: Handle) {
    let mut kept = Kept::new(names);
    let mut load = true;
    let mut le = [None; le::BONDS];
    let mut classic = [None; classic::BONDS];
    loop {
        let now = crate::ticks();
        if load || kept.due(now) {
            load = false;
            if kept.load(&mut le, &mut classic, now) {
                replace(&mut shared.lock().loaded, lists(&le, &classic));
                let _ = crate::send(to_btd, &[1], &[]);
            }
            wipe_arrays(&mut le, &mut classic);
        }
        let want = shared.lock().want.take();
        if let Some(handed) = want {
            arrays(handed, &mut le, &mut classic);
            kept.store(&le, &classic, crate::ticks());
            wipe_arrays(&mut le, &mut classic);
            // More handed over meanwhile: stored before any wait.
            continue;
        }
        let mut waiting = [from_btd; 2];
        let length = match kept.waiting_on() {
            Some(answer) => {
                waiting[1] = answer;
                2
            }
            None => 1,
        };
        match crate::object_wait_until(&waiting[..length], kept.again_at().unwrap_or(u64::MAX)) {
            Ok(Some(0)) => {
                let mut byte = [0u8; 8];
                if crate::receive(from_btd, &mut byte, &mut []).is_err() {
                    return;
                }
            }
            // keyd's answer, or `Kept`'s pause over: `due` says which.
            Ok(_) => {}
            // btd's end closed: btd is ending.
            Err(_) if crate::poll(&[from_btd]).is_err() => return,
            // keyd's wait closed: `due` asks again after a pause.
            Err(_) => {}
        }
    }
}
