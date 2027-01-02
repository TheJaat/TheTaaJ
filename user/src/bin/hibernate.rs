//! `hibernate`: hibernation's first step (K245) - an image of memory
//! written to the disk, sealed, and checked on the next boot. Resuming
//! from it is the next step (see the journal entry, power-3).
//!
//!   hibernate image PASSPHRASE   the kernel's snapshot of memory
//!                                (HIBERNATE_SNAPSHOT: every used page,
//!                                copied with nothing else running),
//!                                sealed and written to var/hibernate
//!   hibernate check PASSPHRASE   var/hibernate read back: its header,
//!                                every page's seal, the frames in order
//!
//!   hibernate image --keyring    as `image`, sealed with the keyring's
//!   hibernate resume --keyring   key instead (hibernate-key-1): only as
//!                                init starts it (see `Given`)
//!
//! Whose keyring (k245-user-1, K245): `image --keyring` reads who is
//! logged in (/var/session, written by the log-in) and seals the image
//! with that user's own ring (keyd's HibernateUser, image version 4);
//! with nobody logged in, the system ring's, as before (version 3).
//! `resume --keyring`, which init starts at boot when there is an
//! image, waits for that user's log-in (keyd's WaitUser) before it asks
//! for the key: another user's log-in never opens it.
//!
//! While the user's screen is locked (k180-hib-1, K180's hibernate
//! part) keyd holds no key for this: only the public halves of an X25519
//! and an ML-KEM-768 key pair made from K_lock, its key for a salt of its
//! own. The image's K is sealed to both (keyring::hibernate_seal_to; image
//! version 8), and the resume, with the ring unlocked by the password,
//! gets K_lock from keyd and opens K from the header
//! (keyring::hibernate_unseal). Both halves: a quantum computer could
//! solve X25519, not ML-KEM.
//!
//! The image is sealed as K183's swap is - ChaCha20-Poly1305 through
//! `crypto::Chosen`, real secrets' suite (K180: ours, which gives the
//! audited library's bytes, so an image made before opens after) - but
//! with a key made from the passphrase
//! (Argon2id, a fresh salt each image), since it must open again after
//! the power was off (devices::hibernate has the layout and the checks).
//!
//! **Only on a test disk** for now: this writes as much as the machine
//! has in use, and a disk without the file `hibernate-test` (the test
//! puts it there) is left alone - the user's own disk is never written.
//! The snapshot needs as much memory free as is used. With several CPUs
//! the kernel parks the others for it (k245-smp-1); an image is resumed
//! only by a boot that runs the same CPUs it was made with.

#![no_std]
#![no_main]

extern crate alloc;

use crypto::argon2::Params;
use crypto::{Chosen, Suite};
use devices::hibernate::{self, Header, NotResumed, Sealer, HEADER, LOCK, PAGE, RECORD};
use taaj::{eprintln, println};

taaj::program!(main);

const FILE: &str = "var/hibernate";
const MARK: &str = "hibernate-test";
/// Argon2id's cost: 8 MiB, one pass - a few seconds on QEMU without an
/// FPU; a real machine's would be more (and the loader's to match).
const MEMORY_KIB: u32 = 8 * 1024;
const PASSES: u32 = 1;
/// Records written at a time.
const BATCH: usize = 16;
// The header's room for a sealed K is what keyring seals (k180-hib-1).
const _: () = assert!(LOCK == keyring::LOCK_SEALED);

struct Key([u8; 32]);

impl Sealer for Key {
    fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        Chosen::chacha20poly1305_seal(&self.0, nonce, aad, data)
    }
    fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        Chosen::chacha20poly1305_open(&self.0, nonce, aad, data, tag).is_ok()
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // The key not left in memory once done.
        for b in self.0.iter_mut() {
            // SAFETY: a volatile write to a byte of our own array.
            unsafe { core::ptr::write_volatile(b, 0) };
        }
    }
}

/// K from a passphrase (Argon2id with the header's salt), into `key`.
fn key(passphrase: &str, header: &Header, key: &mut Key) -> bool {
    let params = Params { passes: header.passes, memory: header.memory_kib, lanes: 1 };
    Chosen::argon2id(params, passphrase.as_bytes(), &header.salt, &[], b"TheTaaJ hibernate", &mut key.0).is_ok()
}

/// The image's own key from K and the header's salt2 (keyd-lock-1,
/// MaK's salt2): HKDF-SHA256(K, salt2, "taaj hibernate image v<N>"),
/// into `key` - every image its own, whatever K it shares.
fn image_key(header: &Header, k: &Key, key: &mut Key) -> bool {
    keyring::hibernate_image_key::<Chosen>(&k.0, &header.salt2, &header.image_info(), &mut key.0).is_ok()
}

fn usage() -> i64 {
    eprintln!("usage: hibernate image PASSPHRASE | hibernate check PASSPHRASE | hibernate resume PASSPHRASE | hibernate image --keyring | hibernate resume --keyring");
    2
}

/// The image's file, for hibernate::Writing: each call answered at once, on the disk by the sync after the header.
struct ImageFile<'a>(&'a taaj::files::Files);

impl hibernate::Out for ImageFile<'_> {
    fn replace(&mut self, data: &[u8]) -> bool {
        said(self.0.write(FILE, data).map(|_| ()))
    }
    fn write_at(&mut self, at: u64, data: &[u8]) -> bool {
        said(self.0.write_from(FILE, at, data).map(|_| ()))
    }
}

/// Whether a write of the image went; if not, the file service's answer
/// said (stack-night-5: "writing /var/hibernate failed at page N" told
/// nothing of why).
fn said(written: Result<(), taaj::files::FileError>) -> bool {
    if let Err(why) = written {
        eprintln!("hibernate: the file service: {} ({why:?})", why.describe());
    }
    written.is_ok()
}

/// Where the image's key comes from: a passphrase, or keyd (which ring:
/// the image's header says, `hibernate::Source`).
enum Secret<'a> {
    Passphrase(&'a str),
    /// keyd's answer on keyring.hibernate (keyd-hibernate-1).
    Keyring(taaj::Handle),
}

/// What this run was given: the files, the system's handle with DEBUG,
/// init's services channel (to restart the drivers after a resume).
struct Given {
    files: taaj::files::Files,
    system: Option<taaj::Handle>,
    init_services: Option<taaj::Handle>,
}

/// The keyring run's startup handles, in init's order (hibernate-key-1):
/// 0 the arguments, then these.
const KEYRING_HANDLE: u64 = 1;
const FILES_HANDLE: u64 = 2;
const SYSTEM_HANDLE: u64 = 3;
const SERVICES_HANDLE: u64 = 4;

/// The keyring run's handles. The gate is init's: only init holds the
/// sending end of keyring.hibernate (no name in any service file, never
/// in the registry), and it hands a copy to the one run it starts - so
/// a keyring channel here can only have come from init. As a cross-check
/// on top, a run with a registry channel (every run the shell starts has
/// one; init's has none) is refused too. None: "no keyring handle" - and
/// never a passphrase asked for instead.
fn keyring_run() -> Option<(taaj::Handle, Given)> {
    if taaj::services().is_some() {
        return None;
    }
    let keyring = taaj::startup_handle(KEYRING_HANDLE)?;
    let files = taaj::files::Files::new(taaj::startup_handle(FILES_HANDLE)?);
    let given = Given { files, system: taaj::startup_handle(SYSTEM_HANDLE), init_services: taaj::startup_handle(SERVICES_HANDLE) };
    Some((keyring, given))
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (Some(what), Some(how), None) = (arguments.first(), arguments.get(1), arguments.get(2)) else { return usage() };
    let (secret, given) = if how == "--keyring" {
        match keyring_run() {
            Some((keyring, given)) => (Secret::Keyring(keyring), given),
            None => {
                println!("hibernate: no keyring handle - `--keyring` is only for the run init starts; nothing done");
                return 2;
            }
        }
    } else {
        let Some(files) = taaj::file_service() else {
            eprintln!("hibernate: this program was not given the files");
            return 2;
        };
        let services = taaj::services();
        let system = services.as_ref().and_then(|services| services.lookup("system.debug").ok());
        let init_services = services.as_ref().and_then(|services| services.lookup("init.services").ok());
        (Secret::Passphrase(how), Given { files, system, init_services })
    };
    let files = &given.files;
    // The run init starts at every boot (k245-user-1): with no image,
    // nothing to say - on any disk, test disk or not.
    if what == "resume" && matches!(secret, Secret::Keyring(_)) && files.size(FILE).is_err() {
        return 0;
    }
    if files.size(MARK).is_err() {
        eprintln!("hibernate: this is not a test disk (no {MARK} on it): nothing written - hibernation is tried on test disks only, for now");
        return 3;
    }
    match (what.as_str(), &secret) {
        ("image", _) => image(&given, &secret),
        ("check", Secret::Passphrase(_)) => check(files, &secret),
        ("resume", _) => resume(&given, &secret),
        _ => usage(),
    }
}

/// Where K came from, for the header (k180-hib-1): the salt it is for
/// and, for an image of a ring locked with its screen, what K was sealed
/// to the lock's public halves with.
struct Got {
    salt: [u8; 16],
    lock: Option<[u8; LOCK]>,
}

/// K, from keyd: its answer to Hibernate for the header's salt
/// (keyd-hibernate-1), put in `key`, and the salt it is for. The answer
/// channel is closed after, and the answer's bytes wiped; K is said
/// nowhere.
///
/// While the user's ring is locked with their screen (keyd-lock-1's
/// review, point 5) keyd answers the public halves it kept at the lock
/// for a salt of its own, with that salt (k180-hib-1): taken only when
/// an image is being written (`writing`), whose K is then sealed to them
/// here, with 64 fresh random bytes (keyring::hibernate_seal_to) - its
/// header carries keyd's salt and what K was sealed with (version 8).
/// The resume, with the ring unlocked by the password, gets K_lock for
/// that salt and opens K from the header (keyring::hibernate_unseal).
/// Each image's own key comes from K and its salt2 (`image_key`).
fn keyring_key(keyring: taaj::Handle, header: &Header, writing: bool, key: &mut Key) -> Result<Got, &'static str> {
    use protocols::keyring as protocol;
    let mut request = [0u8; 2 + 16 + 4];
    // The system ring's (version 3) or the user's own (version 4,
    // k245-user-1): the header says which, and its tag covers that.
    let length = match header.source {
        hibernate::Source::User(user) => protocol::HibernateUser { salt: &header.salt, user }.encode(&mut request),
        _ => protocol::Hibernate { salt: &header.salt }.encode(&mut request),
    }
    .ok_or("the request does not fit")?;
    let (answer, theirs) = taaj::channel_create().map_err(|_| "no channel for keyd's answer")?;
    if taaj::send(keyring, &request[..length], &[theirs]).is_err() {
        let _ = taaj::close(answer);
        return Err("keyd cannot be asked (keyring.hibernate)");
    }
    // A status byte, then a key (32) or the lock's salt and public halves.
    let mut reply = [0u8; 1 + keyring::HELD_ANSWER];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 3000);
    let _ = taaj::close(answer);
    // keyd's key: K itself, or K_lock for a version 8 image's resume.
    // Wiped where it lies (Key's Drop, never moved) as this returns.
    let mut from_keyd = Key([0; 32]);
    let result = match got {
        Ok((n, _)) if n > 1 && reply[0] == 0 => match keyring::hibernate_answer(&reply[1..n], writing, &mut from_keyd.0) {
            Some(keyring::HibernateAnswer::Key) => {
                match &header.lock {
                    // A version 8 image's resume: K opened with K_lock.
                    Some(lock) => keyring::hibernate_unseal::<Chosen>(&from_keyd.0, lock, &mut key.0),
                    None => key.0.copy_from_slice(&from_keyd.0),
                }
                Ok(Got { salt: header.salt, lock: header.lock })
            }
            // Only a user's image carries a sealed K (devices::hibernate's
            // `sealed_lock`): sealed for any other, it would be written
            // with a K recorded nowhere - an image that never opens.
            Some(keyring::HibernateAnswer::SealTo { salt, x25519, mlkem }) if matches!(header.source, hibernate::Source::User(_)) => seal_to(salt, &x25519, &mlkem, key),
            Some(keyring::HibernateAnswer::SealTo { .. }) => Err("keyd's answer is not a key"),
            None => Err("keyd's answer is not a key"),
        },
        // keyring::Ring::system_hibernate_key's refusal: a user's ring
        // is open - an administrator whose /var/session was not written.
        Ok((n, _)) if n >= 1 && reply[0] == 3 && !matches!(header.source, hibernate::Source::User(_)) => {
            Err("a user's session is open and /var/session does not name them: not sealed with the system ring, which any log-in would resume")
        }
        Ok((n, _)) if n >= 1 && reply[0] == 9 => Err(match header.source {
            hibernate::Source::User(_) => "the user's ring is locked (they are not logged in, or it was locked with no public keys kept for this)",
            _ => "the keyring is locked",
        }),
        Ok(_) => Err("keyd refused"),
        Err(_) => Err("keyd did not answer"),
    };
    crypto::ct::wipe(&mut reply);
    result
}

/// K for an image written while the user's ring is locked with their
/// screen (k180-hib-1): sealed to the public halves keyd kept at the
/// lock, put in `key`; the header's salt (keyd's) and sealed K returned.
/// The random bytes are wiped here, the rest of the secrets in
/// keyring::hibernate_seal_to.
fn seal_to(salt: [u8; 16], x25519: &[u8; 32], mlkem: &[u8; crypto::mlkem::EK], key: &mut Key) -> Result<Got, &'static str> {
    let mut random = [0u8; 64];
    if taaj::random(&mut random).is_err() {
        // Whatever part of it was filled, wiped too.
        crypto::ct::wipe(&mut random);
        return Err("no random numbers to seal the key to the lock's public keys");
    }
    let mut lock = [0u8; LOCK];
    let sealed = keyring::hibernate_seal_to::<Chosen>(x25519, mlkem, &random, &mut key.0, &mut lock);
    crypto::ct::wipe(&mut random);
    match sealed {
        Ok(()) => {
            println!("hibernate: the user's ring is locked with their screen: the image's key is sealed to the public keys keyd kept at the lock (X25519 and ML-KEM-768)");
            Ok(Got { salt, lock: Some(lock) })
        }
        Err(_) => Err("keyd's public keys for the lock are not keys"),
    }
}

/// K for `header`, from where `secret` says, put in `key`; and the salt
/// it is for - another than the header's only from keyd, and only
/// `writing` - with what K was sealed with, if it was (`Got`).
fn key_for(secret: &Secret, header: &Header, writing: bool, key: &mut Key) -> Result<Got, &'static str> {
    match *secret {
        Secret::Passphrase(passphrase) => match self::key(passphrase, header, key) {
            true => Ok(Got { salt: header.salt, lock: None }),
            false => Err("the key could not be made"),
        },
        Secret::Keyring(keyring) => keyring_key(keyring, header, writing, key),
    }
}

/// Whether `secret` may open an image whose key comes from `source`:
/// a passphrase only a passphrase's, keyd only a keyring's (the system
/// ring's or a user's) - no downgrade either way.
fn opens(secret: &Secret, source: hibernate::Source) -> bool {
    match secret {
        Secret::Passphrase(_) => source == hibernate::Source::Passphrase,
        Secret::Keyring(_) => source.from_keyring(),
    }
}

/// Who is logged in (k245-user-1): /var/session's user, by their number
/// in etc/users. Ok(None): nobody (no session file) - the system ring.
/// Err: a session file that is not one, or a user not in etc/users -
/// then no image at all, rather than the system ring's in their place.
fn session_user(files: &taaj::files::Files) -> Result<Option<(alloc::string::String, u32)>, &'static str> {
    let mut text = alloc::vec::Vec::new();
    if files.read(users::session::FILE, |piece| text.extend_from_slice(piece)).is_err() {
        return Ok(None);
    }
    let session = core::str::from_utf8(&text).ok().and_then(users::session::parse).ok_or("/var/session is not a session")?;
    // An administrator's session as a user's (k220-k245-1): their own
    // ring, unlocked at their log-in (k184-rest-3) and kept unlocked by
    // the log-in through their session - never the system ring's, which
    // no log-in unlocks, and which would resume for anyone who did.
    let name = session.home.strip_prefix("home/").unwrap_or("");
    let number = user_number(files, name).ok_or("the session's user is not in /etc/users")?;
    Ok(Some((alloc::string::String::from(name), number)))
}

/// Why no keyring image may be made now (k220-k245-1), if so: /var/
/// hibernate holds another user's session, waiting for their log-in -
/// written over, it would be lost, and with it whatever they had not
/// saved. Their own (a resume that failed) may be written over by
/// their newer session; so may a passphrase's or the system ring's
/// image, as before. Asked before the snapshot, which stops everything.
fn another_waits(files: &taaj::files::Files) -> Option<alloc::string::String> {
    let mut first = alloc::vec::Vec::new();
    files.read_from(FILE, 0, |piece| first.extend_from_slice(piece)).ok()?;
    let waiting = hibernate::waits_for(&first)?;
    let now = session_user(files).ok().flatten().map(|(_, number)| number);
    if now == Some(waiting) {
        return None;
    }
    let name = users_list(files).and_then(|list| list.into_iter().find(|user| user.number == waiting)).map_or_else(|| alloc::format!("user {waiting}"), |user| user.name);
    Some(alloc::format!("/{FILE} holds {name}'s session, waiting for their log-in"))
}

/// `name`'s number in etc/users, or None.
fn user_number(files: &taaj::files::Files, name: &str) -> Option<u32> {
    users_list(files)?.into_iter().find(|user| user.name == name).map(|user| user.number)
}

/// etc/users read: None if it cannot be read or is damaged.
fn users_list(files: &taaj::files::Files) -> Option<alloc::vec::Vec<users::User>> {
    let mut text = alloc::vec::Vec::new();
    files.read(users::USERS, |piece| text.extend_from_slice(piece)).ok()?;
    users::parse(core::str::from_utf8(&text).ok()?).ok()
}

fn image(given: &Given, secret: &Secret) -> i64 {
    let files = &given.files;
    let Some(system) = given.system else {
        eprintln!("hibernate: this program was not given the system's handle with DEBUG (system.debug)");
        return 2;
    };
    if matches!(secret, Secret::Keyring(_)) {
        if let Some(why) = another_waits(files) {
            eprintln!("hibernate: {why}: no image");
            return 1;
        }
    }
    // The image's keys first, then the snapshot (batch2-gui-fix-1).
    // Argon2id's 8 MiB (MEMORY_KIB) were taken after it, when the
    // snapshot holds as many pages as are in use and the machine has
    // least: on hibernate64-uefi-test's 254 MiB machine a few MiB more
    // in use left too little beside it, and this program - whose heap
    // is never swapped - was killed for memory as it made the key
    // (stack-batch-2). Made here, the 8 MiB are given back (a free of
    // 64 KiB or more is, MEMORY_DISCARD) before the snapshot is taken,
    // and after it this program needs only its buffers. Nothing the keys
    // need comes from the snapshot: the salts, the cost, the source.
    //
    // The header's salt (K's, for keyd or Argon2id) and the image's own
    // salt2 (keyd-lock-1, MaK's salt2): both fresh each image.
    let mut salt = [0u8; 16];
    let mut salt2 = [0u8; 16];
    if taaj::random(&mut salt).is_err() || taaj::random(&mut salt2).is_err() {
        eprintln!("hibernate: no random numbers for the salts");
        return 1;
    }
    let (memory_kib, passes, source) = match secret {
        Secret::Passphrase(_) => (MEMORY_KIB, PASSES, hibernate::Source::Passphrase),
        Secret::Keyring(_) => match session_user(files) {
            Ok(Some((name, number))) => {
                println!("hibernate: {name} is logged in: the image is sealed with their own ring (user {number})");
                (0, 0, hibernate::Source::User(number))
            }
            Ok(None) => (0, 0, hibernate::Source::Keyring),
            Err(why) => {
                eprintln!("hibernate: {why}: no image");
                return 1;
            }
        },
    };
    // The copies and the machine's frames come from the snapshot, below.
    let mut header = Header { salt, memory_kib, passes, count: 0, frames: 0, source, salt2, lock: None };
    // K, then the image's own key from it and salt2: each wiped when
    // dropped (Key's Drop: volatile writes), filled where they lie - not
    // handed back by value, which would leave copies.
    let mut k = Key([0; 32]);
    match key_for(secret, &header, true, &mut k) {
        // keyd's salt, for public keys it kept at a screen lock: K_lock's,
        // in the header for the resume, with K sealed to them (version 8).
        Ok(got) => {
            header.salt = got.salt;
            header.lock = got.lock;
        }
        Err(why) => {
            eprintln!("hibernate: no key for the image: {why}");
            return 1;
        }
    }
    let mut key = Key([0; 32]);
    if !image_key(&header, &k, &mut key) {
        eprintln!("hibernate: the image's key could not be made: no image");
        return 1;
    }
    // K wiped where it lies (fourth review): drop(k) would move it
    // first, and could leave the moved-from copy. Wiped before the
    // snapshot, so only the image's own key is in it - sealed under
    // itself, beside the passphrase, which was in it before too - and
    // wiped as this program returns after a resume (Key's Drop).
    crypto::ct::wipe(&mut k.0);
    // The file service's caches (fs-cache-2): every page in use is in
    // the image, and the resume needs it all in memory again.
    give_back_cache(files, "before the snapshot");
    let started = taaj::monotonic_ns();
    let snapshot = match taaj::hibernate_snapshot(system) {
        // A later boot restored the image this call made: this program,
        // and every other, goes on from here (power-4).
        Ok(abi::hibernate::RESUMED) => {
            println!("hibernate: resumed - this machine is back where it was when the image was made");
            // The keyring run is init's, and init is waiting for it: it
            // restarts the drivers itself, told by the exit code.
            if matches!(secret, Secret::Keyring(_)) {
                return taaj::HIBERNATE_RESUMED_EXIT;
            }
            return restart_drivers(given.init_services);
        }
        // Refused for the IOMMU (k221-rest-2): said as it is, not as a
        // CPU that did not stop - trying again changes nothing.
        Ok(abi::hibernate::REFUSED_FOR_IOMMU) => {
            eprintln!("hibernate: no image made - an IOMMU translates or remaps interrupts here, and the kernel cannot put it back after a restore yet");
            return 1;
        }
        Ok(handle) => handle,
        Err(abi::Error::TimedOut) => {
            eprintln!("hibernate: the other CPUs did not all stop for the snapshot (or this program could not move to the first CPU) - nothing made; try again");
            return 1;
        }
        Err(error) => {
            eprintln!("hibernate: the kernel made no snapshot ({error:?})");
            return 1;
        }
    };
    let took = (taaj::monotonic_ns() - started) / 1_000_000;
    let Ok(base) = taaj::memory_map(snapshot, false) else {
        eprintln!("hibernate: the snapshot cannot be mapped");
        return 1;
    };
    let pages = taaj::memory_size(snapshot).unwrap_or(0) / PAGE as u64;
    // SAFETY: the mapping is the snapshot's, `pages` pages, read-only.
    let words = unsafe { core::slice::from_raw_parts(base as *const u64, kernel64_header_words()) };
    let Some((frames, count, index, _)) = read_snapshot_header(words, pages) else {
        eprintln!("hibernate: the snapshot's header is not one");
        return 1;
    };
    header.count = count;
    header.frames = frames;
    let mut resume = [0u64; hibernate::RESUME_WORDS];
    resume.copy_from_slice(&words[6..6 + hibernate::RESUME_WORDS]);
    let _ = files.make_directory("var");
    // An image resumed before is never resumed again (`resume` put it
    // aside as USED just before the restore, and back only if the kernel
    // said no): gone before a new one is written (batch1-hib-fix). Kept,
    // it held the disk's room for a second whole image - on the test's
    // 256 MiB disk the two-CPU image no longer fitted once the services
    // took a few MiB more ("the file system is full" at its last page).
    let _ = files.remove(USED);
    // The header last (hibernate::Writing): a cut anywhere - power, or
    // init killing a run that took too long - leaves no image, never a
    // torn one taken for whole.
    let mut out = ImageFile(files);
    let Some(mut writing) = hibernate::Writing::begin(&mut out) else {
        eprintln!("hibernate: cannot write /{FILE}");
        return 1;
    };
    let mut batch = alloc::vec![0u8; BATCH * RECORD];
    let mut i = 0u64;
    while i < count {
        let n = (count - i).min(BATCH as u64) as usize;
        for (j, out) in batch.chunks_exact_mut(RECORD).take(n).enumerate() {
            let k = i + j as u64;
            let word = kernel64_header_words() + k as usize;
            // SAFETY: inside the snapshot's index and pages (its header
            // checked against its size).
            let (frame, page) = unsafe {
                let frame = *(base as *const u64).add(word);
                (frame, core::slice::from_raw_parts(base.add(((index + k) as usize) * PAGE), PAGE))
            };
            hibernate::seal_record(&header, k, frame, page, &key, out.try_into().unwrap());
        }
        if !writing.body(&mut out, &batch[..n * RECORD]) {
            eprintln!("hibernate: writing /{FILE} failed at page {i}");
            return 1;
        }
        i += n as u64;
    }
    let _ = taaj::memory_unmap(base);
    let _ = taaj::close(snapshot);
    if !writing.finish(&mut out, &header.encode_resume(&key, &resume)) {
        eprintln!("hibernate: writing /{FILE}'s header failed: no image");
        return 1;
    }
    // On the disk before anything switches the machine off (write-batch-1:
    // the file service answers a write before its commit). The header
    // went last, so a commit before this one holds no torn image either.
    if files.sync(FILE).is_err() {
        eprintln!("hibernate: /{FILE} could not be put on the disk: no image");
        return 1;
    }
    println!(
        "hibernate: {count} pages ({} MiB) of a {} MiB machine copied in {took} ms with nothing else running, sealed and written to /{FILE} ({} MiB)",
        count * PAGE as u64 >> 20,
        frames * PAGE as u64 >> 20,
        header.file_bytes() >> 20
    );
    0
}

/// The image's header read, its key made and checked, its length
/// checked: (header, the header's bytes), the key put in `key`; or the
/// exit status and whether it is tried again (k220-k245-1).
fn open(files: &taaj::files::Files, secret: &Secret, key: &mut Key) -> Result<(Header, alloc::vec::Vec<u8>), (i64, NotResumed)> {
    let mut first = alloc::vec::Vec::new();
    let _ = files.read_from(FILE, 0, |piece| first.extend_from_slice(piece));
    let Some(header) = Header::peek(&first) else {
        // Before each image had its own key (keyd-lock-1, MaK's salt2):
        // not resumed, and said so.
        match hibernate::old_version(&first) {
            Some(version) => println!("hibernate: /{FILE} is an image of an older hibernate (version {version}, before each image had a key of its own): not resumed"),
            None => println!("hibernate: no image in /{FILE}"),
        }
        // Neither is ever set aside here: no image, or one an older
        // hibernate made (left for it; stack-night-2).
        return Err((1, NotResumed::NoImage));
    };
    // A keyring image (version 3, hibernate-key-1; 4, k245-user-1) is
    // never opened with a passphrase, nor a passphrase's with the
    // keyring: no downgrade.
    if !opens(secret, header.source) {
        match secret {
            Secret::Passphrase(_) => println!("hibernate: /{FILE} is sealed with the keyring's key, not a passphrase - it opens only after login"),
            Secret::Keyring(_) => println!("hibernate: /{FILE} is sealed with a passphrase, not the keyring's key - left alone"),
        }
        return Err((1, NotResumed::NotOurs));
    }
    // A user's image (k245-user-1): their log-in first. Until then keyd
    // would only say LOCKED - and another user's log-in must not open it.
    if let (hibernate::Source::User(user), Secret::Keyring(keyring)) = (header.source, secret) {
        if let Err(status) = wait_for_user(files, *keyring, user) {
            return Err((status, NotResumed::ForNow));
        }
    }
    // K, then the image's own key from it and the header's salt2.
    let mut k = Key([0; 32]);
    if let Err(why) = key_for(secret, &header, false, &mut k) {
        println!("hibernate: no key for /{FILE}: {why}");
        return Err((1, NotResumed::ForNow));
    }
    if !image_key(&header, &k, key) {
        println!("hibernate: /{FILE}: its key could not be made");
        return Err((1, NotResumed::ForNow));
    }
    // K wiped where it lies (fourth review): drop(k) would move it
    // first, and could leave the moved-from copy.
    crypto::ct::wipe(&mut k.0);
    // A passphrase typed wrong is the typist's: tried again. A ring's
    // key that does not open it never will (k220-k245-1).
    let wrong_key = if matches!(secret, Secret::Passphrase(_)) { NotResumed::ForNow } else { NotResumed::ForGood };
    if !header.verify(&first, key) {
        println!("hibernate: /{FILE}: the key is not the image's (a wrong passphrase, or another ring), or its header was changed");
        return Err((1, wrong_key));
    }
    if files.size(FILE).ok() != Some(header.file_bytes()) {
        println!("hibernate: /{FILE}: {} bytes, not the {} its header says - cut short or added to", files.size(FILE).unwrap_or(0), header.file_bytes());
        return Err((1, NotResumed::ForGood));
    }
    Ok((header, first))
}

/// How long to wait before asking keyd again, when its answer channel
/// closed while a user was still on the disk (keyd started again).
const WAIT_AGAIN_TICKS: u64 = 200;

/// Waits for user `user`'s log-in (keyd's WaitUser on keyring.hibernate,
/// k245-keyd-1): Ok once their ring is unlocked. keyd lets go of the
/// wait when the user is retired, or when keyd itself is started again:
/// a user no longer in etc/users means the image can never be opened -
/// their ring, and the only key to it, is gone - so it is removed, and
/// said; otherwise the wait is asked for again.
fn wait_for_user(files: &taaj::files::Files, keyring: taaj::Handle, user: u32) -> Result<(), i64> {
    use protocols::keyring as protocol;
    let mut said = false;
    loop {
        let known = users_list(files).map(|list| list.iter().find(|u| u.number == user).map(|u| u.name.clone()));
        let name = match known {
            Some(Some(name)) => name,
            Some(None) => {
                let removed = files.remove(FILE).is_ok();
                println!(
                    "hibernate: /{FILE} is user {user}'s session, and user {user} is no longer on this machine: their ring is gone, and the image can never be opened - {}",
                    if removed { "removed" } else { "it could not be removed" }
                );
                return Err(1);
            }
            None => {
                println!("hibernate: /etc/users cannot be read: user {user}'s session is left on the disk");
                return Err(1);
            }
        };
        let mut request = [0u8; 8];
        let length = protocol::WaitUser { user }.encode(&mut request).ok_or(1i64)?;
        let (answer, theirs) = taaj::channel_create().map_err(|_| 1i64)?;
        if taaj::send(keyring, &request[..length], &[theirs]).is_err() {
            let _ = taaj::close(answer);
            println!("hibernate: keyd cannot be asked (keyring.hibernate): the session is left on the disk");
            return Err(1);
        }
        if !said {
            println!("hibernate: /{FILE} holds {name}'s session: it is resumed when {name} logs in");
            said = true;
        }
        let mut reply = [0u8; 64];
        let got = taaj::receive(answer, &mut reply, &mut []);
        let _ = taaj::close(answer);
        match got {
            Ok((n, _)) if n >= 1 && reply[0] == 0 => {
                println!("hibernate: {name} logged in: resuming their session");
                return Ok(());
            }
            Ok(_) => {
                println!("hibernate: keyd would not wait for {name}'s log-in: the session is left on the disk");
                return Err(1);
            }
            // Let go of: retired (checked above, next round), or keyd
            // started again - ask again, after a moment.
            Err(_) => taaj::sleep(WAIT_AGAIN_TICKS),
        }
    }
}

/// Record `i` read whole into `record`; false (said) if it cannot be.
fn read_record(files: &taaj::files::Files, i: u64, record: &mut [u8; RECORD]) -> bool {
    let mut got = 0;
    while got < RECORD {
        let at = HEADER as u64 + i * RECORD as u64 + got as u64;
        let mut n = 0;
        let _ = files.read_from(FILE, at, |piece| {
            n = piece.len().min(RECORD - got);
            record[got..got + n].copy_from_slice(&piece[..n]);
        });
        if n == 0 {
            println!("hibernate: /{FILE}: page {i} could not be read");
            return false;
        }
        got += n;
    }
    true
}

fn check(files: &taaj::files::Files, secret: &Secret) -> i64 {
    let mut key = Key([0; 32]);
    let (header, _) = match open(files, secret, &mut key) {
        Ok(opened) => opened,
        Err((status, _)) => return status,
    };
    let mut record = [0u8; RECORD];
    let mut last = None;
    for i in 0..header.count {
        if !read_record(files, i, &mut record) {
            return 1;
        }
        match hibernate::open_record(i, &header, &mut record, &key, last) {
            Ok(frame) => last = Some(frame),
            Err(why) => {
                println!("hibernate: /{FILE}: page {i} fails its check ({why:?})");
                return 1;
            }
        }
    }
    println!("hibernate: /{FILE} holds a whole image - {} pages of a {} MiB machine, every page's seal checked", header.count, header.frames * PAGE as u64 >> 20);
    0
}

/// Resumes the machine from the image (power-4): opened and checked
/// page by page as `check` does, laid out in a memory object as the
/// kernel's snapshot was, and handed to HIBERNATE_RESTORE - which
/// replaces this boot's memory with it and does not come back. Only on
/// as many CPUs as the image was made with (k245-smp-1): the kernel
/// checks their APIC ids too.
fn resume(given: &Given, secret: &Secret) -> i64 {
    let files = &given.files;
    match resume_or_why(given, secret) {
        Ok(never) => match never {},
        Err((status, why)) => {
            if why.set_aside() {
                set_aside(files);
            }
            status
        }
    }
}

/// An image that can never be resumed taken out of /var/hibernate
/// (review of k220-k245-1): left there, it holds off every other user's
/// hibernation ("holds ann's session") - their lid, power button and
/// the batteries' critical level all fail to write an image - and the
/// log-in goes on saying it is resumed at its owner's log-in. Kept as
/// hibernate::FAILED, for its owner; an older one there is replaced.
fn set_aside(files: &taaj::files::Files) {
    let failed = hibernate::FAILED;
    let _ = files.remove(failed);
    match files.rename(FILE, failed) {
        Ok(_) => println!("hibernate: /{FILE} can never be resumed: put aside as /{failed} - another session may hibernate now"),
        Err(_) => match files.remove(FILE) {
            Ok(_) => println!("hibernate: /{FILE} can never be resumed, and could not be put aside as /{failed}: removed"),
            Err(_) => println!("hibernate: /{FILE} can never be resumed, and could neither be put aside nor removed"),
        },
    }
}

/// `resume`'s work: it comes back only when nothing was restored (a
/// restore does not return), with the exit status and whether the image
/// is ever to be tried again.
fn resume_or_why(given: &Given, secret: &Secret) -> Result<core::convert::Infallible, (i64, NotResumed)> {
    let files = &given.files;
    let Some(system) = given.system else {
        eprintln!("hibernate: this program was not given the system's handle with DEBUG (system.debug)");
        return Err((2, NotResumed::ForNow));
    };
    // The key made where it stays (keyd-lock-1), wiped when dropped.
    let mut key = Key([0; 32]);
    let (header, first) = open(files, secret, &mut key)?;
    let Some(resume) = header.resume(&first, &key) else {
        println!("hibernate: /{FILE}: the kernel's words in its header fail their check");
        return Err((1, NotResumed::ForGood));
    };
    // The image's kernel goes on with the CPUs it had: said here, before
    // the pages are read, and before the image is put aside.
    let made_with = resume[RESUME_CPUS];
    let cpus = taaj::system_info(system).map_or(0, |i| i.cpus);
    if made_with != cpus {
        let plural = if made_with == 1 { "" } else { "s" };
        println!("hibernate: the image was made with {made_with} CPU{plural} and this boot runs {cpus} - it is resumed only with as many: nothing done");
        return Err((1, NotResumed::ForGood));
    }
    let words = kernel64_header_words() as u64;
    let count = header.count;
    let index = ((words + count) * 8).div_ceil(PAGE as u64);
    let pages = index + count;
    let Ok(memory) = taaj::memory_create(pages * PAGE as u64) else {
        println!("hibernate: no room for the image's {} MiB in memory", pages * PAGE as u64 >> 20);
        return Err((1, NotResumed::ForNow));
    };
    let Ok(base) = taaj::memory_map(memory, true) else {
        println!("hibernate: the image's memory cannot be mapped");
        return Err((1, NotResumed::ForNow));
    };
    let w = base.cast::<u64>();
    let head = [SNAPSHOT_MAGIC, SNAPSHOT_VERSION, header.frames, count, index, PAGE as u64];
    // SAFETY: the object is `pages` pages, mapped writable; the header
    // and index are its first `index` pages, the copies the rest.
    unsafe {
        for (i, word) in head.iter().chain(&resume).enumerate() {
            w.add(i).write(*word);
        }
    }
    let mut record = [0u8; RECORD];
    let mut last = None;
    for i in 0..count {
        if !read_record(files, i, &mut record) {
            return Err((1, NotResumed::ForNow));
        }
        match hibernate::open_record(i, &header, &mut record, &key, last) {
            Ok(frame) => {
                last = Some(frame);
                // SAFETY: as above.
                unsafe {
                    w.add((words + i) as usize).write(frame);
                    core::ptr::copy_nonoverlapping(record[8..8 + PAGE].as_ptr(), base.add(((index + i) as usize) * PAGE), PAGE);
                }
            }
            Err(why) => {
                println!("hibernate: /{FILE}: page {i} fails its check ({why:?}): nothing restored");
                return Err((1, NotResumed::ForGood));
            }
        }
    }
    // An image is resumed once: put aside before the kernel is asked
    // (a machine that resumed and went on must not be taken back to it
    // by the next boot), and back if the kernel says no.
    if files.rename(FILE, USED).is_err() {
        println!("hibernate: /{FILE} cannot be put aside: nothing restored");
        return Err((1, NotResumed::ForNow));
    }
    println!("hibernate: {count} pages opened and checked; /{FILE} put aside as /{USED}; restoring");
    // The kernel needs a free frame for each page of the image beside
    // the copies here (fs-cache-2): what fs's block cache kept of the
    // image's reads goes back first.
    give_back_cache(files, "before the restore");
    let refused = taaj::hibernate_restore(system, memory);
    // Refused for the IOMMU (k221-rest-2's tenth review): no boot of
    // this machine will restore it while that holds, and one that could
    // later would roll memory back over a file system that moved on
    // since - so the image is dropped, as Linux drops an image it does
    // not resume, not put back.
    if refused == Ok(abi::hibernate::REFUSED_FOR_IOMMU) {
        let removed = match files.remove(USED) {
            Ok(_) => alloc::string::String::from("removed"),
            Err(error) => alloc::format!("could not be removed ({error:?})"),
        };
        println!("hibernate: not restored - an IOMMU translates or remaps interrupts here, and the kernel cannot put it back after a restore yet; the image is invalidated: /{USED} {removed}");
        // Nothing left to set aside (stack-night-2: k220-k245-1's
        // NotResumed beside k221-rest-2's drop).
        return Err((1, NotResumed::NoImage));
    }
    let _ = files.rename(USED, FILE);
    match refused {
        Err(abi::Error::TimedOut) => {
            println!("hibernate: the kernel did not restore the image: this boot's other CPUs did not all stop for it (or this program could not move to the first CPU). /{FILE} is back: try again");
            Err((1, NotResumed::ForNow))
        }
        _ => {
            println!("hibernate: the kernel did not restore the image ({refused:?}) - made by another kernel, on a machine with other memory, or with other CPUs?");
            Err((1, NotResumed::ForGood))
        }
    }
}

/// The file service asked to give back what it keeps only to save
/// reads - its block cache's clean blocks, the copies of files it kept
/// for MAP (DROP_CACHE, fs-cache-2) - said with how much; `when`, the
/// step it comes before. Not given back (a service from before, or files for
/// reading only): said, and the image is made or restored anyway, as it
/// was before.
fn give_back_cache(files: &taaj::files::Files, when: &str) {
    match files.drop_cache() {
        Ok(bytes) => println!("hibernate: the file service gave back {} MiB of its caches {when}", bytes >> 20),
        Err(error) => println!("hibernate: the file service kept its caches {when} ({error:?})"),
    }
}

/// After a resume (power-5): the devices were set up again by the boot
/// that restored, their DMA stopped - init restarts their drivers and
/// what uses them ("resumed", on init.services).
fn restart_drivers(init_services: Option<taaj::Handle>) -> i64 {
    let Some(services) = init_services else {
        println!("hibernate: not given init.services - the drivers were not restarted");
        return 1;
    };
    let Ok((answer, theirs)) = taaj::channel_create() else { return 1 };
    let mut request = alloc::vec![abi::init::services::RESTART];
    request.extend_from_slice(b"resumed");
    if taaj::send(services, &request, &[theirs]).is_err() {
        println!("hibernate: init was not told of the resume");
        return 1;
    }
    // Each stop waits up to 2 s for its service to end: room for many.
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    match taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 6000) {
        Ok((n, _)) if n > 0 && reply[0] == abi::init::services::OK => {
            println!("hibernate: {}", core::str::from_utf8(&reply[1..n]).unwrap_or("?"));
            0
        }
        _ => {
            println!("hibernate: init did not restart the drivers");
            1
        }
    }
}

/// The snapshot's header (kernel64::hibernate's: magic, version, frames,
/// copies, index pages, page size, then the eight resume words) - read
/// here as words, the kernel's crate not being a user program's.
fn kernel64_header_words() -> usize {
    14
}
const SNAPSHOT_MAGIC: u64 = u64::from_le_bytes(*b"TAAJSNAP");
/// 3 since k245-smp-1: the CPUs' count and APIC ids in the resume words.
const SNAPSHOT_VERSION: u64 = 3;
/// The resume word that holds the CPUs' count (kernel64::hibernate's
/// `Resume::cpus`, header word 12).
const RESUME_CPUS: usize = 6;
/// Where a resumed image is put aside.
const USED: &str = "var/hibernate.used";

fn read_snapshot_header(w: &[u64], pages: u64) -> Option<(u64, u64, u64, u64)> {
    let (magic, version, frames, count, index, page) = (w[0], w[1], w[2], w[3], w[4], w[5]);
    let needed = ((kernel64_header_words() as u64 + count) * 8).div_ceil(page.max(1));
    (magic == SNAPSHOT_MAGIC && version == SNAPSHOT_VERSION && page == PAGE as u64 && index >= needed && index + count <= pages).then_some((frames, count, index, page))
}
