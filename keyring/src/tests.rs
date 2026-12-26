extern crate std;

use super::*;
use alloc::collections::BTreeMap;
use alloc::string::ToString;
use alloc::vec;
use crypto::Ours;
#[cfg(feature = "audited")]
use crypto::Audited;

/// Bytes from a counter run through SHA-256: different every call,
/// the same every run.
struct Counter(u64);

impl Random for Counter {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error> {
        for chunk in out.chunks_mut(32) {
            self.0 += 1;
            let block = <Ours as Suite>::sha256(&self.0.to_le_bytes());
            chunk.copy_from_slice(&block[..chunk.len()]);
        }
        Ok(())
    }
}

struct Empty;

impl Random for Empty {
    fn fill(&mut self, _: &mut [u8]) -> Result<(), Error> {
        Err(Error::Random)
    }
}

/// Files in memory; `refuse` makes every write fail.
#[derive(Default)]
struct Disk {
    files: BTreeMap<String, Vec<u8>>,
    directories: Vec<String>,
    refuse: bool,
}

impl Storage for Disk {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.files.get(path).cloned())
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if self.refuse {
            return Err(Error::Storage);
        }
        let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        assert!(path.starts_with("var/keys/") && self.directories.iter().any(|d| d == parent), "{path} written before its directory");
        self.files.insert(path.to_string(), bytes.to_vec());
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), Error> {
        self.files.remove(path);
        Ok(())
    }
    fn list(&mut self, directory: &str) -> Result<Vec<String>, Error> {
        let prefix = std::format!("{directory}/");
        Ok(self.files.keys().filter_map(|path| path.strip_prefix(prefix.as_str())).filter(|name| !name.contains('/')).map(String::from).collect())
    }
    fn make_directory(&mut self, path: &str) -> Result<(), Error> {
        if self.refuse {
            return Err(Error::Storage);
        }
        self.directories.push(path.to_string());
        Ok(())
    }
}

fn key(byte: u8) -> Secret {
    Secret::new([byte; 32])
}

fn sealing<S: Suite>() {
    let mut random = Counter(0);
    let k = key(7);
    let sealed = seal::<S>(&k, b"aad", b"the data", &mut random).unwrap();
    assert_eq!(sealed.len(), 8 + SEALED_EXTRA);
    assert_eq!(open::<S>(&k, b"aad", &sealed).unwrap(), b"the data");
    // Each seal its own nonce: the same data twice is not the same twice.
    let again = seal::<S>(&k, b"aad", b"the data", &mut random).unwrap();
    assert_ne!(sealed, again);
    assert_eq!(open::<S>(&k, b"aad", &again).unwrap(), b"the data");
    // Any byte changed, another key, other additional data: Forged.
    for at in 0..sealed.len() {
        let mut changed = sealed.clone();
        changed[at] ^= 0x01;
        assert_eq!(open::<S>(&k, b"aad", &changed), Err(Error::Forged), "byte {at}");
    }
    assert_eq!(open::<S>(&key(8), b"aad", &sealed), Err(Error::Forged));
    assert_eq!(open::<S>(&k, b"aaD", &sealed), Err(Error::Forged));
    assert_eq!(open::<S>(&k, b"aad", &sealed[..sealed.len() - 1]), Err(Error::Forged));
    // Nothing, and the longest.
    let empty = seal::<S>(&k, b"", b"", &mut random).unwrap();
    assert_eq!(open::<S>(&k, b"", &empty).unwrap(), b"");
    let long = vec![0x5a; DATA_MAX];
    let sealed_long = seal::<S>(&k, &[1; AAD_MAX], &long, &mut random).unwrap();
    assert_eq!(open::<S>(&k, &[1; AAD_MAX], &sealed_long).unwrap(), long);
}

#[test]
fn sealed_data_opens_with_its_key_and_its_additional_data_only() {
    sealing::<Ours>();
    #[cfg(feature = "audited")]
    sealing::<Audited>();
}

#[test]
fn lengths_out_of_range_are_refused() {
    let mut random = Counter(0);
    let k = key(1);
    assert_eq!(seal::<Ours>(&k, b"", &vec![0; DATA_MAX + 1], &mut random), Err(Error::Length));
    assert_eq!(seal::<Ours>(&k, &[0; AAD_MAX + 1], b"x", &mut random), Err(Error::Length));
    assert_eq!(open::<Ours>(&k, b"", &[0; SEALED_EXTRA - 1]), Err(Error::Length));
    assert_eq!(open::<Ours>(&k, b"", &vec![0; DATA_MAX + SEALED_EXTRA + 1]), Err(Error::Length));
    assert_eq!(open::<Ours>(&k, &[0; AAD_MAX + 1], &[0; SEALED_EXTRA]), Err(Error::Length));
    assert_eq!(derive::<Ours>(&k, Kind::Seal, &[0; CONTEXT_MAX + 1]).map(|_| ()), Err(Error::Length));
    assert_eq!(seal::<Ours>(&k, b"", b"x", &mut Empty), Err(Error::Random));
    assert_eq!(make_for(Kind::Seal, &mut Empty).map(|_| ()), Err(Error::Random));
    assert_eq!(make_for(Kind::SignHybrid, &mut Empty).map(|_| ()), Err(Error::Random));
}

/// The construction, pinned: an independent computation of one seal
/// (HKDF-SHA256 keyed by the key, over the nonce; then ChaCha20-Poly1305
/// with a zero nonce) - so that a
/// change to it is seen, and so is a difference between the suites.
#[test]
fn a_seal_is_hkdf_then_chacha20_poly1305() {
    let k = key(0x42);
    let nonce = [0x24u8; NONCE];
    let sealed = seal_with::<Ours>(&k, b"bound", b"secret words", &nonce);
    let mut once = [0u8; 32];
    <Ours as Suite>::hkdf_sha256(k.bytes(), &nonce, b"TheTaaJ keyring seal 1", &mut once).unwrap();
    let mut body = b"secret words".to_vec();
    let tag = <Ours as Suite>::chacha20poly1305_seal(&once, &[0; 12], b"bound", &mut body);
    assert_eq!(&sealed[..NONCE], &nonce);
    assert_eq!(&sealed[NONCE..NONCE + 12], &body[..]);
    assert_eq!(&sealed[NONCE + 12..], &tag);
    #[cfg(feature = "audited")]
    assert_eq!(seal_with::<Audited>(&k, b"bound", b"secret words", &nonce), sealed);
}

#[test]
fn derived_keys_are_the_same_each_time_and_differ_by_context_and_kind() {
    let k = key(3);
    let a = derive::<Ours>(&k, Kind::Seal, b"disk 1").unwrap();
    assert_eq!(a.bytes(), derive::<Ours>(&k, Kind::Seal, b"disk 1").unwrap().bytes());
    assert_ne!(a.bytes(), derive::<Ours>(&k, Kind::Seal, b"disk 2").unwrap().bytes());
    assert_ne!(a.bytes(), derive::<Ours>(&k, Kind::Sign, b"disk 1").unwrap().bytes());
    assert_ne!(a.bytes(), derive::<Ours>(&key(4), Kind::Seal, b"disk 1").unwrap().bytes());
    assert_ne!(a.bytes(), k.bytes());
    #[cfg(feature = "audited")]
    assert_eq!(a.bytes(), derive::<Audited>(&k, Kind::Seal, b"disk 1").unwrap().bytes());
}

#[test]
fn a_signing_key_signs_and_its_public_key_verifies() {
    let k = key(9);
    let signature = sign::<Ours>(&k, b"a package");
    let its_public = public::<Ours>(&k);
    assert!(<Ours as Suite>::ed25519_verify(&its_public, b"a package", &signature).is_ok());
    assert!(<Ours as Suite>::ed25519_verify(&its_public, b"a packagE", &signature).is_err());
    #[cfg(feature = "audited")]
    {
        assert_eq!(sign::<Audited>(&k, b"a package"), signature);
        assert_eq!(public::<Audited>(&k), its_public);
    }
}

#[test]
fn names() {
    for good in ["disk", "a", "disk.2", "my_key-1", &"x".repeat(NAME_MAX)] {
        assert!(valid_name(good), "{good}");
    }
    for bad in ["", ".hidden", ".", "..", "a/b", "Disk", "ring", "a b", "é", &"x".repeat(NAME_MAX + 1), "a\0"] {
        assert!(!valid_name(bad), "{bad:?}");
    }
    assert_eq!(Kind::from_u8(0), None);
    assert_eq!(Kind::from_u8(5), None);
    for kind in [Kind::Seal, Kind::Sign, Kind::Derive, Kind::SignHybrid] {
        assert_eq!(Kind::from_u8(kind as u8), Some(kind));
        assert!(!kind.name().is_empty());
    }
}

fn the_ring<S: Suite>() {
    let mut disk = Disk::default();
    let mut random = Counter(100);
    let mut ring = Ring::new();
    assert!(!ring.is_unlocked());
    // Locked: no kept key, made, opened, listed or forgotten.
    assert_eq!(ring.make_kept::<S>("disk", Kind::Derive, &mut disk, &mut random).map(|_| ()), Err(Error::Locked));
    assert_eq!(ring.open_kept::<S>("disk", &mut disk).map(|_| ()), Err(Error::Locked));
    assert_eq!(ring.names(&mut disk), Err(Error::Locked));
    assert_eq!(ring.forget("disk", &mut disk), Err(Error::Locked));

    // The first unlock makes the ring.
    assert_eq!(ring.unlock::<S>(b"correct horse", &mut disk, &mut random), Ok(Unlocked::Made));
    assert!(ring.is_unlocked());
    assert_eq!(disk.files[RING_FILE].len(), RING2_LENGTH, "a new ring is version 2");
    let made = ring.make_kept::<S>("disk", Kind::Derive, &mut disk, &mut random).unwrap();
    let signer = ring.make_kept::<S>("signer", Kind::Sign, &mut disk, &mut random).unwrap();
    assert_eq!(ring.make_kept::<S>("disk", Kind::Seal, &mut disk, &mut random).map(|_| ()), Err(Error::Exists));
    assert_eq!(ring.make_kept::<S>("Bad/Name", Kind::Seal, &mut disk, &mut random).map(|_| ()), Err(Error::BadName));
    assert_eq!(ring.names(&mut disk).unwrap(), ["disk", "signer"]);
    // Nothing secret on the disk: neither secret's bytes are in any file.
    for file in disk.files.values() {
        for secret in [made.bytes(), signer.bytes()] {
            assert!(!file.windows(32).any(|w| w == secret));
        }
    }

    // Locked and unlocked again - by a new keyd: the same keys.
    ring.lock();
    assert_eq!(ring.open_kept::<S>("disk", &mut disk).map(|_| ()), Err(Error::Locked));
    let mut ring = Ring::new();
    assert_eq!(ring.unlock::<S>(b"wrong horse", &mut disk, &mut random), Err(Error::Forged));
    assert!(!ring.is_unlocked());
    assert_eq!(ring.unlock::<S>(b"correct horse", &mut disk, &mut random), Ok(Unlocked::Opened));
    let (kind, again) = ring.open_kept::<S>("disk", &mut disk).unwrap();
    assert_eq!((kind, again.bytes()), (Kind::Derive, made.bytes()));
    assert_eq!(ring.open_kept::<S>("signer", &mut disk).unwrap().0, Kind::Sign);
    assert_eq!(ring.open_kept::<S>("none", &mut disk).map(|_| ()), Err(Error::NoSuch));
    assert_eq!(ring.open_kept::<S>("../ring", &mut disk).map(|_| ()), Err(Error::BadName));
    // A wrong passphrase while unlocked leaves it unlocked.
    assert_eq!(ring.unlock::<S>(b"wrong horse", &mut disk, &mut random), Err(Error::Forged));
    assert!(ring.is_unlocked());

    // Forgotten: gone from the disk and the list.
    ring.forget("signer", &mut disk).unwrap();
    assert_eq!(ring.forget("signer", &mut disk), Err(Error::NoSuch));
    assert_eq!(ring.forget("Bad", &mut disk), Err(Error::BadName));
    assert_eq!(ring.names(&mut disk).unwrap(), ["disk"]);
    assert_eq!(ring.open_kept::<S>("signer", &mut disk).map(|_| ()), Err(Error::NoSuch));
}

#[test]
fn a_ring_is_made_unlocked_locked_and_keeps_its_keys() {
    the_ring::<Ours>();
    #[cfg(feature = "audited")]
    the_ring::<Audited>();
}

/// A ring made by one suite is unlocked by the other: the formats are
/// the same, whichever library keyd uses.
#[cfg(feature = "audited")]
#[test]
fn either_suite_reads_the_others_ring() {
    let mut disk = Disk::default();
    let mut random = Counter(5);
    let mut ours = Ring::new();
    ours.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    let secret = ours.make_kept::<Ours>("k", Kind::Seal, &mut disk, &mut random).unwrap();
    let mut audited = Ring::new();
    assert_eq!(audited.unlock::<Audited>(b"pass", &mut disk, &mut random), Ok(Unlocked::Opened));
    assert_eq!(audited.open_kept::<Audited>("k", &mut disk).unwrap().1.bytes(), secret.bytes());
}

#[test]
fn damaged_and_moved_files_are_refused() {
    let mut disk = Disk::default();
    let mut random = Counter(9);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.make_kept::<Ours>("a", Kind::Seal, &mut disk, &mut random).unwrap();
    ring.make_kept::<Ours>("b", Kind::Sign, &mut disk, &mut random).unwrap();
    let key_a = disk.files["var/keys/a.key"].clone();

    // A key's file under another name: its seal names it.
    disk.files.insert("var/keys/c.key".to_string(), key_a.clone());
    assert_eq!(ring.open_kept::<Ours>("c", &mut disk).map(|_| ()), Err(Error::Damaged));
    // Its kind byte changed: the seal covers it too.
    let mut kind_changed = key_a.clone();
    kind_changed[8] = Kind::Sign as u8;
    disk.files.insert("var/keys/a.key".to_string(), kind_changed);
    assert_eq!(ring.open_kept::<Ours>("a", &mut disk).map(|_| ()), Err(Error::Damaged));
    // An unknown kind, a short file, another magic.
    for bad in [
        { let mut f = key_a.clone(); f[8] = 9; f },
        key_a[..key_a.len() - 1].to_vec(),
        { let mut f = key_a.clone(); f[0] ^= 1; f },
    ] {
        disk.files.insert("var/keys/a.key".to_string(), bad);
        assert_eq!(ring.open_kept::<Ours>("a", &mut disk).map(|_| ()), Err(Error::Damaged));
    }
    disk.files.insert("var/keys/a.key".to_string(), key_a);
    assert!(ring.open_kept::<Ours>("a", &mut disk).is_ok());

    // The ring's file: each byte of the header changed, and lengths.
    let good = disk.files[RING_FILE].clone();
    for at in 0..21 {
        let mut bad = good.clone();
        bad[at] ^= 0xff;
        disk.files.insert(RING_FILE.to_string(), bad);
        let result = Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random);
        assert!(result == Err(Error::Damaged) || result == Err(Error::Forged), "byte {at}: {result:?}");
    }
    // The salt or the wrapped master key changed: the passphrase no
    // longer opens it.
    for at in [21, 21 + SALT, RING2_LENGTH - 1] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        disk.files.insert(RING_FILE.to_string(), bad);
        assert_eq!(Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random), Err(Error::Forged), "byte {at}");
    }
    for bad in [good[..RING2_LENGTH - 1].to_vec(), [good.clone(), vec![0]].concat(), Vec::new()] {
        disk.files.insert(RING_FILE.to_string(), bad);
        assert_eq!(Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random), Err(Error::Damaged));
    }
    // Parameters keyd would not run: too much memory or work, two lanes.
    for (at, value) in [(9, 0u32), (9, PASSES_MAX + 1), (13, MEMORY_MAX + 1), (13, 7), (17, 2)] {
        let mut bad = good.clone();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        disk.files.insert(RING_FILE.to_string(), bad);
        assert_eq!(Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random), Err(Error::Damaged), "{at} = {value}");
    }
    disk.files.insert(RING_FILE.to_string(), good);
    assert_eq!(Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random), Ok(Unlocked::Opened));
}

#[test]
fn a_check_that_opens_to_other_words_is_damaged() {
    // A ring whose check was sealed, under the right master key, over
    // other words: not one keyd made.
    let mut disk = Disk::default();
    let mut random = Counter(1);
    let mut ring = version_1_ring(b"pass", &mut disk, &mut random);
    let master = argon2_key::<Ours>(b"pass", &ring, b"TheTaaJ keyring master").unwrap();
    ring.sealed = seal::<Ours>(&master, CHECK_AAD, b"TheTaaJ keyring X", &mut random).unwrap();
    disk.files.insert(RING_FILE.to_string(), ring.encode());
    assert_eq!(Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random), Err(Error::Damaged));
}

/// A version 1 ring's file, as the rings before users-4 were made: its
/// master key Argon2id's over the passphrase, and a check sealed under it.
fn version_1_ring(passphrase: &[u8], disk: &mut Disk, random: &mut Counter) -> RingFile {
    let mut salt = [0u8; SALT];
    random.fill(&mut salt).unwrap();
    let mut ring = RingFile { version: 1, passes: NEW_PARAMS.passes, memory: NEW_PARAMS.memory, lanes: NEW_PARAMS.lanes, salt, sealed: Vec::new() };
    let master = argon2_key::<Ours>(passphrase, &ring, b"TheTaaJ keyring master").unwrap();
    ring.sealed = seal::<Ours>(&master, CHECK_AAD, CHECK_TEXT, random).unwrap();
    disk.directories.extend(["var".to_string(), DIRECTORY.to_string()]);
    disk.files.insert(RING_FILE.to_string(), ring.encode());
    assert_eq!(disk.files[RING_FILE].len(), RING_LENGTH);
    ring
}

/// The rings made before users-4 still open, keep their keys, and a new
/// passphrase makes one a version 2 ring with the same master key - its
/// kept keys open as before, the old passphrase no longer does.
#[test]
fn a_version_1_ring_opens_and_rewrapping_makes_it_version_2() {
    let mut disk = Disk::default();
    let mut random = Counter(21);
    version_1_ring(b"old pass", &mut disk, &mut random);
    let mut ring = Ring::new();
    assert_eq!(ring.unlock::<Ours>(b"wrong", &mut disk, &mut random), Err(Error::Forged));
    assert_eq!(ring.unlock::<Ours>(b"old pass", &mut disk, &mut random), Ok(Unlocked::Opened));
    let kept = ring.make_kept::<Ours>("k", Kind::Seal, &mut disk, &mut random).unwrap();
    let hibernate = ring.hibernate_key::<Ours>(&[3; HIBERNATE_SALT]).unwrap();

    ring.rewrap::<Ours>(b"new pass", &mut disk, &mut random).unwrap();
    assert_eq!(disk.files[RING_FILE].len(), RING2_LENGTH);
    assert_eq!(disk.files[RING_FILE][8], 2);
    let mut again = Ring::new();
    assert_eq!(again.unlock::<Ours>(b"old pass", &mut disk, &mut random), Err(Error::Forged));
    assert_eq!(again.unlock::<Ours>(b"new pass", &mut disk, &mut random), Ok(Unlocked::Opened));
    assert_eq!(again.open_kept::<Ours>("k", &mut disk).unwrap().1.bytes(), kept.bytes());
    // The same master key: a hibernation image sealed before still opens.
    assert_eq!(again.hibernate_key::<Ours>(&[3; HIBERNATE_SALT]).unwrap().bytes(), hibernate.bytes());
}

/// A password changed (users-4): one write of the ring's file, the kept
/// keys untouched; refused while locked or for a passphrase out of range;
/// and a write that fails leaves the old passphrase the ring's.
#[test]
fn rewrapping_writes_the_ring_file_once_and_only_while_unlocked() {
    let mut disk = Disk::default();
    let mut random = Counter(31);
    let mut ring = Ring::of_user(1001);
    assert_eq!(ring.rewrap::<Ours>(b"new", &mut disk, &mut random), Err(Error::Locked));
    ring.unlock::<Ours>(b"first", &mut disk, &mut random).unwrap();
    let a = ring.make_kept::<Ours>("a", Kind::Seal, &mut disk, &mut random).unwrap();
    let before: Vec<(String, Vec<u8>)> = disk.files.iter().map(|(p, b)| (p.clone(), b.clone())).collect();
    assert_eq!(ring.rewrap::<Ours>(b"", &mut disk, &mut random), Err(Error::Length));
    assert_eq!(ring.rewrap::<Ours>(&[b'p'; PASSPHRASE_MAX + 1], &mut disk, &mut random), Err(Error::Length));
    disk.refuse = true;
    assert_eq!(ring.rewrap::<Ours>(b"second", &mut disk, &mut random), Err(Error::Storage));
    disk.refuse = false;
    assert_eq!(Ring::of_user(1001).unlock::<Ours>(b"first", &mut disk, &mut random), Ok(Unlocked::Opened));
    ring.rewrap::<Ours>(b"second", &mut disk, &mut random).unwrap();
    // Only the ring's file changed.
    for (path, bytes) in &before {
        if path.ends_with("/ring") {
            assert_ne!(&disk.files[path], bytes);
        } else {
            assert_eq!(&disk.files[path], bytes, "{path} untouched");
        }
    }
    assert_eq!(disk.files.len(), before.len());
    let mut again = Ring::of_user(1001);
    assert_eq!(again.unlock::<Ours>(b"first", &mut disk, &mut random), Err(Error::Forged));
    assert_eq!(again.unlock::<Ours>(b"second", &mut disk, &mut random), Ok(Unlocked::Opened));
    assert_eq!(again.open_kept::<Ours>("a", &mut disk).unwrap().1.bytes(), a.bytes());
}

/// Users' rings (users-4): each in its own directory, made by its own
/// password, and none of them the system's or another's - a ring's file
/// or a key's file copied into another's directory does not open there.
#[test]
fn each_user_has_a_ring_of_their_own() {
    let mut disk = Disk::default();
    let mut random = Counter(41);
    let mut system = Ring::new();
    let mut ann = Ring::of_user(1001);
    let mut bob = Ring::of_user(1002);
    assert_eq!(ann.directory(), "var/keys/users/1001");
    assert_eq!(ann.exists(&mut disk), Ok(false));
    assert_eq!(system.unlock::<Ours>(b"system", &mut disk, &mut random), Ok(Unlocked::Made));
    assert_eq!(ann.unlock::<Ours>(b"ann's", &mut disk, &mut random), Ok(Unlocked::Made));
    assert_eq!(bob.unlock::<Ours>(b"bob's", &mut disk, &mut random), Ok(Unlocked::Made));
    assert_eq!(ann.exists(&mut disk), Ok(true));
    assert!(disk.files.contains_key("var/keys/users/1001/ring") && disk.files.contains_key("var/keys/users/1002/ring"));
    system.make_kept::<Ours>("disk", Kind::Derive, &mut disk, &mut random).unwrap();
    let notes = ann.make_kept::<Ours>("notes", Kind::Seal, &mut disk, &mut random).unwrap();
    bob.make_kept::<Ours>("mail", Kind::Sign, &mut disk, &mut random).unwrap();
    // Each lists its own; the system's list holds no user's ring or keys.
    assert_eq!(system.names(&mut disk).unwrap(), ["disk"]);
    assert_eq!(ann.names(&mut disk).unwrap(), ["notes"]);
    assert_eq!(bob.names(&mut disk).unwrap(), ["mail"]);
    assert_eq!(bob.open_kept::<Ours>("notes", &mut disk).map(|_| ()), Err(Error::NoSuch));
    // The same name in two rings: two keys.
    let bobs_notes = bob.make_kept::<Ours>("notes", Kind::Seal, &mut disk, &mut random).unwrap();
    assert_ne!(bobs_notes.bytes(), notes.bytes());
    assert_eq!(ann.open_kept::<Ours>("notes", &mut disk).unwrap().1.bytes(), notes.bytes());
    // Ann's key file put in bob's directory: not bob's master key's seal.
    let anns = disk.files["var/keys/users/1001/notes.key"].clone();
    disk.files.insert("var/keys/users/1002/notes.key".to_string(), anns);
    assert_eq!(bob.open_kept::<Ours>("notes", &mut disk).map(|_| ()), Err(Error::Damaged));
    // Ann's ring file put in bob's directory: bound to ann's directory, so
    // ann's password does not open bob's ring with it.
    let anns_ring = disk.files["var/keys/users/1001/ring"].clone();
    disk.files.insert("var/keys/users/1002/ring".to_string(), anns_ring.clone());
    assert_eq!(Ring::of_user(1002).unlock::<Ours>(b"ann's", &mut disk, &mut random), Err(Error::Forged));
    // Nor as the system's ring.
    disk.files.insert(RING_FILE.to_string(), anns_ring);
    assert_eq!(Ring::new().unlock::<Ours>(b"ann's", &mut disk, &mut random), Err(Error::Forged));
    // Locking one leaves the others as they were.
    ann.lock();
    assert!(bob.is_unlocked() && system.is_unlocked());
    assert_eq!(ann.names(&mut disk), Err(Error::Locked));
}

#[test]
fn passphrases_out_of_range_and_a_disk_that_refuses() {
    let mut disk = Disk::default();
    let mut random = Counter(2);
    let mut ring = Ring::new();
    assert_eq!(ring.unlock::<Ours>(b"", &mut disk, &mut random), Err(Error::Length));
    assert_eq!(ring.unlock::<Ours>(&[b'p'; PASSPHRASE_MAX + 1], &mut disk, &mut random), Err(Error::Length));
    assert_eq!(ring.unlock::<Ours>(b"pass", &mut disk, &mut Empty), Err(Error::Random));
    disk.refuse = true;
    assert_eq!(ring.unlock::<Ours>(b"pass", &mut disk, &mut random), Err(Error::Storage));
    assert!(!ring.is_unlocked(), "not unlocked with a ring that is not on the disk");
    assert!(disk.files.is_empty());
    disk.refuse = false;
    assert_eq!(ring.unlock::<Ours>(&[b'p'; PASSPHRASE_MAX], &mut disk, &mut random), Ok(Unlocked::Made));
    disk.refuse = true;
    assert_eq!(ring.make_kept::<Ours>("k", Kind::Seal, &mut disk, &mut random).map(|_| ()), Err(Error::Storage));
    assert_eq!(ring.make_kept::<Ours>("k", Kind::Seal, &mut disk, &mut Empty).map(|_| ()), Err(Error::Random));
    disk.refuse = false;
    // Files in the directory that are not keys are not listed.
    disk.files.insert("var/keys/notes.txt".to_string(), Vec::new());
    disk.files.insert("var/keys/.x.key".to_string(), Vec::new());
    assert_eq!(ring.names(&mut disk).unwrap(), Vec::<String>::new());
}

#[test]
fn errors_describe_themselves_and_secrets_do_not_print() {
    for error in [Error::Forged, Error::WrongKind, Error::Length, Error::BadName, Error::Damaged, Error::NoSuch, Error::Exists, Error::Locked, Error::Storage, Error::Random, Error::Full] {
        assert!(!error.describe().is_empty());
    }
    assert_eq!(std::format!("{:?}", key(0xAB)), "Secret(..)");
}

/// The review's case: the ring's file gone (deleted by mistake, or by
/// anyone who may write /var/keys) is not taken for "no ring yet" - a new
/// one would leave every kept key damaged for good.
#[test]
fn a_missing_ring_is_not_made_again_over_kept_keys() {
    let mut disk = Disk::default();
    let mut random = Counter(11);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.make_kept::<Ours>("k", Kind::Seal, &mut disk, &mut random).unwrap();
    disk.files.remove(RING_FILE);
    // Unlocked: refused, and still unlocked with the old master key.
    assert_eq!(ring.unlock::<Ours>(b"other", &mut disk, &mut random), Err(Error::Damaged));
    assert!(ring.open_kept::<Ours>("k", &mut disk).is_ok());
    // Locked, a kept key's file there: refused too.
    assert_eq!(Ring::new().unlock::<Ours>(b"other", &mut disk, &mut random), Err(Error::Damaged));
    assert!(!disk.files.contains_key(RING_FILE));
    // Only with no kept key at all is a new ring made.
    disk.files.clear();
    assert_eq!(Ring::new().unlock::<Ours>(b"other", &mut disk, &mut random), Ok(Unlocked::Made));
}

/// A key from outside (K184: a volume's, made by tfstool) taken in: kept
/// as made keys are, opened the same, sealing what its bytes sealed
/// outside - and refused as make_kept refuses.
fn imports<S: Suite>() {
    let mut disk = Disk::default();
    let mut random = Counter(300);
    let mut ring = Ring::new();
    let outside = key(0x5a);
    assert_eq!(ring.import_kept::<S>("volume", Kind::Seal, &outside, &mut disk, &mut random), Err(Error::Locked));
    ring.unlock::<S>(b"pass", &mut disk, &mut random).unwrap();
    // Sealed outside with the key's bytes, before it was taken in.
    let wrapped = seal::<S>(&outside, b"TaajFS master key", &[7; 32], &mut random).unwrap();
    ring.import_kept::<S>("volume", Kind::Seal, &outside, &mut disk, &mut random).unwrap();
    assert_eq!(ring.import_kept::<S>("volume", Kind::Seal, &key(1), &mut disk, &mut random), Err(Error::Exists));
    assert_eq!(ring.import_kept::<S>("Bad/Name", Kind::Seal, &outside, &mut disk, &mut random), Err(Error::BadName));
    // A secret not as long as its kind's (night-c1-fix-5): 32 bytes are
    // no sign-hybrid key (64), and 64 are no seal key (32) - refused,
    // and nothing kept.
    assert_eq!(ring.import_kept::<S>("hybrid", Kind::SignHybrid, &outside, &mut disk, &mut random), Err(Error::Length));
    let long = make_for(Kind::SignHybrid, &mut random).unwrap();
    assert_eq!(ring.import_kept::<S>("long", Kind::Seal, &long, &mut disk, &mut random), Err(Error::Length));
    assert_eq!(ring.open_kept::<S>("hybrid", &mut disk).map(|_| ()), Err(Error::NoSuch));
    assert_eq!(ring.names(&mut disk).unwrap(), ["volume"]);
    // Not on the disk in the clear.
    assert!(!disk.files.values().any(|file| file.windows(32).any(|w| w == outside.bytes())));
    // A new keyd, unlocked: the same key, opening what it sealed outside.
    let mut ring = Ring::new();
    ring.unlock::<S>(b"pass", &mut disk, &mut random).unwrap();
    let (kind, kept) = ring.open_kept::<S>("volume", &mut disk).unwrap();
    assert_eq!((kind, kept.bytes()), (Kind::Seal, outside.bytes()));
    assert_eq!(open::<S>(&kept, b"TaajFS master key", &wrapped).unwrap(), [7; 32]);
    // Room counted as make_kept counts it.
    for n in 1..KEPT_MAX {
        ring.make_kept::<S>(&std::format!("k{n}"), Kind::Seal, &mut disk, &mut random).unwrap();
    }
    assert_eq!(ring.import_kept::<S>("one-more", Kind::Seal, &outside, &mut disk, &mut random), Err(Error::Full));
}

#[test]
fn a_key_from_outside_is_imported_and_kept_as_made_keys_are() {
    imports::<Ours>();
    #[cfg(feature = "audited")]
    imports::<Audited>();
}

#[test]
fn kept_keys_are_at_most_kept_max() {
    let mut disk = Disk::default();
    let mut random = Counter(12);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    for n in 0..KEPT_MAX {
        ring.make_kept::<Ours>(&std::format!("k{n}"), Kind::Seal, &mut disk, &mut random).unwrap();
    }
    assert_eq!(ring.make_kept::<Ours>("one-more", Kind::Seal, &mut disk, &mut random).map(|_| ()), Err(Error::Full));
    // Their names, a line each, fit one answer.
    let listed: usize = ring.names(&mut disk).unwrap().iter().map(|n| n.len() + 1).sum();
    assert!(listed + 1 < 16 * 1024);
    ring.forget("k0", &mut disk).unwrap();
    assert!(ring.make_kept::<Ours>("one-more", Kind::Seal, &mut disk, &mut random).is_ok());
}

#[test]
fn the_hibernate_key_comes_from_the_master_key_and_the_salt_only_while_unlocked() {
    let mut disk = Disk::default();
    let mut random = Counter(7);
    let mut ring = Ring::new();
    let salt = [5u8; HIBERNATE_SALT];
    assert_eq!(ring.hibernate_key::<Ours>(&salt).map(|_| ()), Err(Error::Locked));
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    let k = ring.hibernate_key::<Ours>(&salt).unwrap();
    assert_eq!(k.bytes(), ring.hibernate_key::<Ours>(&salt).unwrap().bytes(), "the same each time");
    assert_ne!(k.bytes(), ring.hibernate_key::<Ours>(&[6u8; HIBERNATE_SALT]).unwrap().bytes(), "another salt, another key");
    assert_eq!(ring.hibernate_key::<Ours>(&[5u8; 15]).map(|_| ()), Err(Error::Length));
    // What it is: Derive's HKDF on the master key, seal, label then salt.
    let mut context = HIBERNATE_LABEL.to_vec();
    context.extend_from_slice(&salt);
    assert_eq!(k.bytes(), derive::<Ours>(ring.master().unwrap(), Kind::Seal, &context).unwrap().bytes());
    // The same ring opened again by a new keyd: the same key.
    let mut again = Ring::new();
    again.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    assert_eq!(k.bytes(), again.hibernate_key::<Ours>(&salt).unwrap().bytes());
    ring.lock();
    assert_eq!(ring.hibernate_key::<Ours>(&salt).map(|_| ()), Err(Error::Locked));
}

#[test]
fn the_hibernate_and_volume_keys_are_the_only_keys_derived_from_the_master_key() {
    // The source, without this test's own words: one `derive` on the
    // master key (inside `derive_from_master`), and that called twice -
    // `hibernate_key` (kind seal) and `volume_key` (kind derive, k184-2,
    // decided in review). A third derivation from the master key must be
    // a decision, made in review, with this count changed.
    let source = include_str!("lib.rs");
    let code: String = source.lines().filter(|line| !line.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    // keyd-lock-1's fourth review: the one derive straight from the
    // master key writes in place (`derive_into`, inside
    // `derive_from_master_into`); `derive_from_master` and
    // `hibernate_key` are wrappers over it - the same three derivations.
    assert_eq!(code.matches("derive_into::<S>(self.master()").count(), 1, "a derive straight from the master key");
    assert_eq!(code.matches("derive::<S>(self.master()").count(), 0, "a derive straight from the master key");
    assert_eq!(code.matches("derive::<S>(master").count() + code.matches("derive_into::<S>(master").count(), 0, "a derive from the master key under another name");
    assert_eq!(code.matches("self.derive_from_master_into::<").count(), 2, "derive_from_master_into called by more than derive_from_master and hibernate_key_into");
    assert_eq!(code.matches("self.derive_from_master_into::<S>(Kind::Seal").count(), 1, "hibernate_key_into's seal key");
    // k184-rest-2, decided in review: a third, `volume_wrap_key`, kind
    // seal as the hibernate key - kept apart by its label, which begins
    // with another byte and has the same length (checked below).
    assert_eq!(code.matches("self.derive_from_master::<").count(), 2, "derive_from_master called by more than volume_key and volume_wrap_key");
    assert_eq!(code.matches("self.derive_from_master::<S>(Kind::Seal").count(), 1, "only the hibernate and volume wrap keys are derived as seal keys");
    assert_ne!(HIBERNATE_LABEL[0], VOLUME_WRAP_LABEL[0], "the two seal labels must differ in their first byte");
    assert_eq!(HIBERNATE_LABEL.len() + HIBERNATE_SALT, VOLUME_WRAP_LABEL.len() + VOLUME_ID, "same-length infos: neither a prefix of the other");
    assert_eq!(code.matches("self.derive_from_master::<S>(Kind::Derive").count(), 1, "the volume key alone is derived as a derive key");
}

#[test]
fn a_volumes_wrap_key_is_the_same_for_the_ring_and_id_and_no_other_key() {
    let mut disk = Disk::default();
    let mut random = Counter(0);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"the system's passphrase", &mut disk, &mut random).unwrap();
    let id = [7u8; VOLUME_ID];
    let key = ring.volume_wrap_key::<Ours>(&id).unwrap();
    assert_eq!(key.bytes().len(), 32);
    assert_eq!(ring.volume_wrap_key::<Ours>(&id).unwrap().bytes(), key.bytes(), "the same each time");
    assert_ne!(ring.volume_wrap_key::<Ours>(&[8u8; VOLUME_ID]).unwrap().bytes(), key.bytes(), "another volume, another key");
    assert_ne!(ring.volume_key::<Ours>(&id).unwrap().bytes(), key.bytes(), "not the user key's derivation");
    assert_ne!(ring.hibernate_key::<Ours>(&id).unwrap().bytes(), key.bytes(), "not the hibernate key");
    assert_eq!(ring.volume_wrap_key::<Ours>(&[7u8; 17]).map(|_| ()), Err(Error::Length));
    // Rewrapped under a new passphrase: the same master key, so the same key.
    ring.rewrap::<Ours>(b"a new passphrase", &mut disk, &mut random).unwrap();
    let mut again = Ring::new();
    again.unlock::<Ours>(b"a new passphrase", &mut disk, &mut random).unwrap();
    assert_eq!(again.volume_wrap_key::<Ours>(&id).unwrap().bytes(), key.bytes());
    // Another machine's ring: another key.
    let mut other_disk = Disk::default();
    let mut other = Ring::new();
    other.unlock::<Ours>(b"the system's passphrase", &mut other_disk, &mut Counter(1000)).unwrap();
    assert_ne!(other.volume_wrap_key::<Ours>(&id).unwrap().bytes(), key.bytes());
    ring.lock();
    assert_eq!(ring.volume_wrap_key::<Ours>(&id).map(|_| ()), Err(Error::Locked));
}

// ---- hybrid signing keys (keyring-pq-1) ----

use pkg::signature::{check_block, verify, Policy, PublicKey, Refused};

const PACKAGE: &str = "TheTaaJ package 1";

/// `bytes` with `kind`'s block of `PACKAGE` over them, by `key`.
fn signed<S: Suite>(key: &Secret, kind: Kind, bytes: &[u8]) -> Vec<u8> {
    let block = sign_block::<S>(key, kind, PACKAGE.as_bytes(), &S::sha256(bytes), &mut Counter(40)).unwrap();
    [bytes, &block[..]].concat()
}

fn hybrid_blocks<S: Suite>() {
    let key = make_for(Kind::SignHybrid, &mut Counter(30)).unwrap();
    assert_eq!(key.bytes().len(), 64);
    let public = PublicKey::from_bytes(&public_key::<S>(&key, Kind::SignHybrid).unwrap()).unwrap();
    assert!(public.is_hybrid());
    // The same key as a package key's file of the same 64 bytes.
    assert_eq!(pkg::Signer::from_seed::<S>(key.bytes()).unwrap().public::<S>(), public);
    // Its block is pkg's version 2: checked as a package's is.
    let bytes = signed::<S>(&key, Kind::SignHybrid, b"a package's bytes");
    assert_eq!(bytes.len(), 17 + tsig::BLOCK_HYBRID);
    for policy in [Policy::AcceptClassic, Policy::RequireHybrid] {
        assert_eq!(verify::<S>(PACKAGE, &bytes, &[public.clone()], policy), Ok((&b"a package's bytes"[..], public.clone())));
    }
    // In another context, or over other bytes: forged.
    assert_eq!(verify::<S>("TheTaaJ program 1", &bytes, &[public.clone()], Policy::AcceptClassic).err(), Some(Refused::Forged));
    let block = &bytes[17..];
    assert_eq!(check_block::<S>(PACKAGE, &S::sha256(b"other bytes"), block, &[public.clone()], Policy::AcceptClassic).err(), Some(Refused::Forged));
    // Either half changed: forged.
    for at in [0, 1000, block.len() - 64, block.len() - 1] {
        let mut changed = block.to_vec();
        changed[at] ^= 1;
        assert_eq!(check_block::<S>(PACKAGE, &S::sha256(b"a package's bytes"), &changed, &[public.clone()], Policy::AcceptClassic).err(), Some(Refused::Forged), "byte {at}");
    }

    // A Sign key's block is version 1: Ed25519 alone, under the policy.
    let classic = make_for(Kind::Sign, &mut Counter(31)).unwrap();
    let classic_public = PublicKey::from_bytes(&public_key::<S>(&classic, Kind::Sign).unwrap()).unwrap();
    assert_eq!(public_key::<S>(&classic, Kind::Sign).unwrap(), crate::public::<S>(&classic));
    let bytes = signed::<S>(&classic, Kind::Sign, b"x");
    assert_eq!(bytes.len(), 1 + tsig::BLOCK);
    assert!(verify::<S>(PACKAGE, &bytes, &[classic_public.clone()], Policy::AcceptClassic).is_ok());
    assert_eq!(verify::<S>(PACKAGE, &bytes, &[classic_public], Policy::RequireHybrid).err(), Some(Refused::ClassicOnly));
}

#[test]
fn a_hybrid_key_signs_blocks_pkg_checks() {
    hybrid_blocks::<Ours>();
    #[cfg(feature = "audited")]
    hybrid_blocks::<Audited>();
}

#[cfg(feature = "audited")]
#[test]
fn either_suite_checks_the_others_blocks() {
    let key = make_for(Kind::SignHybrid, &mut Counter(32)).unwrap();
    let public = PublicKey::from_bytes(&public_key::<Ours>(&key, Kind::SignHybrid).unwrap()).unwrap();
    assert_eq!(public_key::<Audited>(&key, Kind::SignHybrid).unwrap(), public.to_bytes());
    // The same rnd (Counter(40)): the same block from either suite.
    assert_eq!(signed::<Ours>(&key, Kind::SignHybrid, b"b"), signed::<Audited>(&key, Kind::SignHybrid, b"b"));
    assert!(verify::<Audited>(PACKAGE, &signed::<Ours>(&key, Kind::SignHybrid, b"b"), &[public], Policy::RequireHybrid).is_ok());
}

#[test]
fn signing_blocks_refused() {
    let hybrid = make_for(Kind::SignHybrid, &mut Counter(33)).unwrap();
    let digest = [0u8; DIGEST];
    let block = |key: &Secret, kind, context: &[u8], digest: &[u8]| sign_block::<Ours>(key, kind, context, digest, &mut Counter(1)).map(|_| ());
    // Not a signing key.
    for kind in [Kind::Seal, Kind::Derive] {
        assert_eq!(block(&key(1), kind, b"c", &digest), Err(Error::WrongKind));
        assert_eq!(public_key::<Ours>(&key(1), kind), Err(Error::WrongKind));
    }
    // A secret not its kind's length.
    assert_eq!(block(&key(1), Kind::SignHybrid, b"c", &digest), Err(Error::Length));
    assert_eq!(block(&hybrid, Kind::Sign, b"c", &digest), Err(Error::Length));
    assert_eq!(public_key::<Ours>(&hybrid, Kind::Sign), Err(Error::Length));
    // Contexts and digests out of range.
    let long = [b'x'; 65];
    for context in [&b""[..], b"tab\t", b"\xff", &long[..]] {
        assert_eq!(block(&hybrid, Kind::SignHybrid, context, &digest), Err(Error::Length), "{context:?}");
    }
    assert!(block(&hybrid, Kind::SignHybrid, &long[..64], &digest).is_ok());
    for digest in [&[0u8; 31][..], &[0u8; 33], &[]] {
        assert_eq!(block(&hybrid, Kind::SignHybrid, b"c", digest), Err(Error::Length));
    }
    // No random bytes for ML-DSA's rnd.
    assert_eq!(sign_block::<Ours>(&hybrid, Kind::SignHybrid, b"c", &digest, &mut Empty).map(|_| ()), Err(Error::Random));
    assert_eq!(Secret::of(&[0; 33]).map(|_| ()), None);
}

#[test]
fn hybrid_keys_derived_and_kept() {
    // Derived: 64 bytes, the same each time, not a Sign key's.
    let k = key(5);
    let a = derive::<Ours>(&k, Kind::SignHybrid, b"ctx").unwrap();
    assert_eq!(a.bytes().len(), 64);
    assert_eq!(a.bytes(), derive::<Ours>(&k, Kind::SignHybrid, b"ctx").unwrap().bytes());
    assert_ne!(&a.bytes()[..32], derive::<Ours>(&k, Kind::Sign, b"ctx").unwrap().bytes());
    assert!(sign_block::<Ours>(&a, Kind::SignHybrid, b"c", &[0; 32], &mut Counter(2)).is_ok());

    // Kept: a file of 9 + 64 + 40 bytes, sealed; opened as it was made.
    let mut disk = Disk::default();
    let mut random = Counter(50);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    let made = ring.make_kept::<Ours>("h", Kind::SignHybrid, &mut disk, &mut random).unwrap();
    let file = disk.files["var/keys/h.key"].clone();
    assert_eq!(file.len(), 9 + 64 + SEALED_EXTRA);
    assert!(!file.windows(32).any(|w| w == &made.bytes()[..32] || w == &made.bytes()[32..]));
    let (kind, opened) = ring.open_kept::<Ours>("h", &mut disk).unwrap();
    assert_eq!((kind, opened.bytes()), (Kind::SignHybrid, made.bytes()));
    // Its kind byte made Sign, or a Sign key's made SignHybrid: the
    // length is not the kind's.
    let mut changed = file.clone();
    changed[8] = Kind::Sign as u8;
    disk.files.insert("var/keys/h.key".to_string(), changed);
    assert_eq!(ring.open_kept::<Ours>("h", &mut disk).map(|_| ()), Err(Error::Damaged));
    ring.make_kept::<Ours>("s", Kind::Sign, &mut disk, &mut random).unwrap();
    let mut changed = disk.files["var/keys/s.key"].clone();
    changed[8] = Kind::SignHybrid as u8;
    disk.files.insert("var/keys/s.key".to_string(), changed);
    assert_eq!(ring.open_kept::<Ours>("s", &mut disk).map(|_| ()), Err(Error::Damaged));
    // Too short for any kind.
    disk.files.insert("var/keys/h.key".to_string(), file[..8].to_vec());
    assert_eq!(ring.open_kept::<Ours>("h", &mut disk).map(|_| ()), Err(Error::Damaged));
    disk.files.insert("var/keys/h.key".to_string(), file);
    assert!(ring.open_kept::<Ours>("h", &mut disk).is_ok());
}

/// The TPM's copy (k182-3), with the TPM played by the test: what it
/// "seals" is the random key, and `sealed` is any bytes - this crate only
/// keeps them.
#[test]
fn the_tpms_copy_unlocks_the_system_ring_and_only_with_its_key() {
    let mut disk = Disk::default();
    let mut random = Counter(500);
    let mut ring = Ring::new();
    let tpm_key = key(0x71);
    // Locked: no copy kept.
    assert_eq!(ring.keep_tpm_copy::<Ours>(&tpm_key, b"sealed", &mut disk, &mut random), Err(Error::Locked));
    assert_eq!(ring.unlock::<Ours>(b"pass", &mut disk, &mut random), Ok(Unlocked::Made));
    let kept = ring.make_kept::<Ours>("disk", Kind::Seal, &mut disk, &mut random).unwrap();
    assert_eq!(ring.tpm_copy(&mut disk), Ok(None));
    // Lengths: a key of 32 bytes, a sealed object of 1 to TPM_SEALED_MAX.
    assert_eq!(ring.keep_tpm_copy::<Ours>(&tpm_key, b"", &mut disk, &mut random), Err(Error::Length));
    assert_eq!(ring.keep_tpm_copy::<Ours>(&tpm_key, &vec![1; TPM_SEALED_MAX + 1], &mut disk, &mut random), Err(Error::Length));
    // As long as tpm2's Sealed is - longer than AAD_MAX, as on the
    // machine (the first boot test found the object put in the additional
    // data whole, refused as too long).
    let object = vec![0x3C; 400];
    ring.keep_tpm_copy::<Ours>(&tpm_key, &object, &mut disk, &mut random).unwrap();
    // Nothing secret in the copy's file: neither the master key's bytes
    // nor the TPM's key.
    let file = disk.files[TPM_FILE].clone();
    assert!(!file.windows(32).any(|w| w == ring.master().unwrap().bytes() || w == tpm_key.bytes()));
    let copy = ring.tpm_copy(&mut disk).unwrap().unwrap();
    assert_eq!(copy.sealed, object);
    assert!(ring.tpm_copy_matches::<Ours>(&tpm_key, &copy, &mut disk).unwrap());

    // A new keyd: unlocked by the copy, the same kept key opens.
    let mut later = Ring::new();
    assert_eq!(later.unlock_by_tpm::<Ours>(&key(0x72), &copy, &mut disk), Err(Error::Forged), "another key");
    assert!(!later.is_unlocked());
    later.unlock_by_tpm::<Ours>(&tpm_key, &copy, &mut disk).unwrap();
    assert_eq!(later.open_kept::<Ours>("disk", &mut disk).unwrap().1.bytes(), kept.bytes());

    // The file damaged anywhere: refused, never unlocked.
    for at in 0..file.len() {
        let mut bad = file.clone();
        bad[at] ^= 0x10;
        disk.files.insert(TPM_FILE.to_string(), bad);
        let result = Ring::new().tpm_copy(&mut disk).and_then(|copy| match copy {
            Some(copy) => Ring::new().unlock_by_tpm::<Ours>(&tpm_key, &copy, &mut disk),
            None => Err(Error::NoSuch),
        });
        assert!(matches!(result, Err(Error::Damaged) | Err(Error::Forged)), "byte {at}: {result:?}");
    }
    disk.files.insert(TPM_FILE.to_string(), file.clone());
    let mut longer = file.clone();
    longer.push(0);
    disk.files.insert(TPM_FILE.to_string(), longer);
    assert_eq!(Ring::new().tpm_copy(&mut disk), Err(Error::Damaged));
    disk.files.insert(TPM_FILE.to_string(), file.clone());

    // Forgotten: no copy; forgetting again says there was none.
    assert_eq!(ring.forget_tpm_copy(&mut disk), Ok(true));
    assert_eq!(ring.tpm_copy(&mut disk), Ok(None));
    assert_eq!(ring.forget_tpm_copy(&mut disk), Ok(false));

    // A copy without its ring's file is not unlocked by.
    disk.files.insert(TPM_FILE.to_string(), file);
    disk.files.remove(RING_FILE);
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&tpm_key, &copy, &mut disk), Err(Error::Damaged));
}

#[test]
fn a_copy_wrapping_another_master_key_opens_no_kept_key_and_is_refused() {
    // Someone who could write /var/keys and use the TPM writes a copy of
    // their own: a master key of theirs, under a key of theirs.
    let mut disk = Disk::default();
    let mut random = Counter(600);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.make_kept::<Ours>("disk", Kind::Seal, &mut disk, &mut random).unwrap();
    ring.keep_tpm_copy::<Ours>(&key(0x71), b"ours", &mut disk, &mut random).unwrap();
    let ours = ring.tpm_copy(&mut disk).unwrap().unwrap();

    let mut elsewhere = Disk::default();
    let mut theirs = Ring::new();
    theirs.unlock::<Ours>(b"theirs", &mut elsewhere, &mut random).unwrap();
    theirs.keep_tpm_copy::<Ours>(&key(0x99), b"theirs", &mut elsewhere, &mut random).unwrap();
    disk.files.insert(TPM_FILE.to_string(), elsewhere.files[TPM_FILE].clone());
    let planted = ring.tpm_copy(&mut disk).unwrap().unwrap();

    // Their key opens their copy, but its master key opens no kept key here.
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x99), &planted, &mut disk), Err(Error::Forged));
    // After the passphrase, the planted copy is told as not this ring's,
    // and ours as this ring's.
    assert!(!ring.tpm_copy_matches::<Ours>(&key(0x99), &planted, &mut disk).unwrap());
    assert!(ring.tpm_copy_matches::<Ours>(&key(0x71), &ours, &mut disk).unwrap());
}

/// The copy for the next start (j102-reseal-1): kept beside the copy
/// for this one, under its own key, each unlocking the ring alone;
/// forgotten with it.
#[test]
fn the_next_starts_copy_is_kept_beside_and_unlocks_alone() {
    let mut disk = Disk::default();
    let mut random = Counter(650);
    let mut ring = Ring::new();
    let (now_key, next_key) = (key(0x71), key(0x73));
    assert_eq!(ring.keep_tpm_next::<Ours>(&next_key, b"next", &mut disk, &mut random), Err(Error::Locked));
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    let kept = ring.make_kept::<Ours>("disk", Kind::Seal, &mut disk, &mut random).unwrap();
    assert_eq!(ring.tpm_next(&mut disk), Ok(None));
    ring.keep_tpm_copy::<Ours>(&now_key, b"sealed now", &mut disk, &mut random).unwrap();
    ring.keep_tpm_next::<Ours>(&next_key, b"sealed for the next", &mut disk, &mut random).unwrap();
    assert_eq!(ring.keep_tpm_next::<Ours>(&next_key, b"", &mut disk, &mut random), Err(Error::Length));
    let now = ring.tpm_copy(&mut disk).unwrap().unwrap();
    let next = ring.tpm_next(&mut disk).unwrap().unwrap();
    assert_eq!(now.sealed, b"sealed now");
    assert_eq!(next.sealed, b"sealed for the next");
    assert_eq!(&disk.files[TPM_NEXT_FILE][..8], b"TAAJTPM1", "the same format as the copy's");
    // Each with its own key: the next start's opens with the key the TPM
    // sealed for it, not with this start's.
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&now_key, &next, &mut disk), Err(Error::Forged));
    let mut later = Ring::new();
    later.unlock_by_tpm::<Ours>(&next_key, &next, &mut disk).unwrap();
    assert_eq!(later.open_kept::<Ours>("disk", &mut disk).unwrap().1.bytes(), kept.bytes());
    assert!(ring.tpm_copy_matches::<Ours>(&next_key, &next, &mut disk).unwrap());
    // A next start's copy taken from the copy's place and put in the
    // other's: its additional data is its own sealed object, so it is
    // still the same copy - files are not told apart by name, only keys.
    // Forgotten: both go; a second forget says there was none.
    assert_eq!(ring.forget_tpm_copy(&mut disk), Ok(true));
    assert_eq!(ring.tpm_copy(&mut disk), Ok(None));
    assert_eq!(ring.tpm_next(&mut disk), Ok(None));
    assert_eq!(ring.forget_tpm_copy(&mut disk), Ok(false));
    // A next start's copy alone is forgotten too.
    ring.keep_tpm_next::<Ours>(&next_key, b"sealed for the next", &mut disk, &mut random).unwrap();
    assert_eq!(ring.forget_tpm_copy(&mut disk), Ok(true));
    assert!(!disk.files.contains_key(TPM_NEXT_FILE));
    assert_eq!(ring.forget_tpm_next(&mut disk), Ok(false));
    // Never for a user's ring.
    let mut user = Ring::of_user(1000);
    user.unlock::<Ours>(b"password", &mut disk, &mut random).unwrap();
    assert_eq!(user.keep_tpm_next::<Ours>(&next_key, b"next", &mut disk, &mut random), Err(Error::WrongKind));
    assert_eq!(user.tpm_next(&mut disk), Ok(None));
    assert_eq!(user.forget_tpm_next(&mut disk), Err(Error::WrongKind));
}

#[test]
fn a_users_ring_is_never_kept_by_the_tpm() {
    let mut disk = Disk::default();
    let mut random = Counter(700);
    let mut ring = Ring::of_user(1000);
    ring.unlock::<Ours>(b"password", &mut disk, &mut random).unwrap();
    assert_eq!(ring.keep_tpm_copy::<Ours>(&key(0x71), b"sealed", &mut disk, &mut random), Err(Error::WrongKind));
    assert_eq!(ring.tpm_copy(&mut disk), Ok(None));
    assert_eq!(ring.forget_tpm_copy(&mut disk), Err(Error::WrongKind));
    // A system copy on the disk is not this ring's to unlock by.
    let mut system = Ring::new();
    system.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    system.keep_tpm_copy::<Ours>(&key(0x71), b"sealed", &mut disk, &mut random).unwrap();
    let copy = system.tpm_copy(&mut disk).unwrap().unwrap();
    let mut user = Ring::of_user(1000);
    assert_eq!(user.unlock_by_tpm::<Ours>(&key(0x71), &copy, &mut disk), Err(Error::WrongKind));
}

/// K245's resume after log-in (k245-keyd-1): an image of a user's session
/// is sealed with a key from their own ring - the same at each log-in,
/// unlike any other user's or the system's, and none while locked.
#[test]
fn a_users_hibernation_key_is_their_rings_alone() {
    let mut disk = Disk::default();
    let mut random = Counter(800);
    let salt = [9u8; HIBERNATE_SALT];
    let mut system = Ring::new();
    system.unlock::<Ours>(b"system", &mut disk, &mut random).unwrap();
    let mut ann = Ring::of_user(1001);
    assert_eq!(ann.hibernate_key::<Ours>(&salt).map(|_| ()), Err(Error::Locked), "no key before her log-in");
    ann.unlock::<Ours>(b"ann's password", &mut disk, &mut random).unwrap();
    let mut bob = Ring::of_user(1002);
    bob.unlock::<Ours>(b"bob's password", &mut disk, &mut random).unwrap();
    let theirs = [system.hibernate_key::<Ours>(&salt).unwrap(), ann.hibernate_key::<Ours>(&salt).unwrap(), bob.hibernate_key::<Ours>(&salt).unwrap()];
    assert_ne!(theirs[0].bytes(), theirs[1].bytes());
    assert_ne!(theirs[1].bytes(), theirs[2].bytes());
    assert_ne!(theirs[0].bytes(), theirs[2].bytes());
    // Her next log-in, and after her password is changed (Rewrap keeps the
    // master key): the same key, so her image still opens.
    ann.lock();
    let mut again = Ring::of_user(1001);
    again.unlock::<Ours>(b"ann's password", &mut disk, &mut random).unwrap();
    assert_eq!(again.hibernate_key::<Ours>(&salt).unwrap().bytes(), theirs[1].bytes());
    again.rewrap::<Ours>(b"ann's new password", &mut disk, &mut random).unwrap();
    let mut after = Ring::of_user(1001);
    after.unlock::<Ours>(b"ann's new password", &mut disk, &mut random).unwrap();
    assert_eq!(after.hibernate_key::<Ours>(&salt).unwrap().bytes(), theirs[1].bytes());
}

/// `Ring::default()` is the system's ring, locked - as `Ring::new()`
/// (users-4 added `of_user`; the default must stay the system's).
#[test]
fn the_default_ring_is_the_systems_and_locked() {
    let ring = Ring::default();
    assert_eq!(ring.directory(), DIRECTORY);
    assert!(!ring.is_unlocked());
    assert_eq!(Ring::default().directory(), Ring::new().directory());
    assert_ne!(Ring::of_user(1000).directory(), ring.directory());
}

/// A storage whose kept keys cannot be read (the disk failing under
/// them): every other file as the disk has it.
struct KeysUnreadable<'a>(&'a mut Disk);

impl Storage for KeysUnreadable<'_> {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, Error> {
        if path.ends_with(".key") {
            Err(Error::Storage)
        } else {
            self.0.read(path)
        }
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        self.0.write(path, bytes)
    }
    fn remove(&mut self, path: &str) -> Result<(), Error> {
        self.0.remove(path)
    }
    fn list(&mut self, directory: &str) -> Result<Vec<String>, Error> {
        self.0.list(directory)
    }
    fn make_directory(&mut self, path: &str) -> Result<(), Error> {
        self.0.make_directory(path)
    }
}

/// The TPM's copy when the first kept key cannot be read (k182-3): the
/// disk's error, not FORGED - nothing is told about the copy - and the
/// ring left locked; after a passphrase unlock, the same error, and the
/// copy is not called someone else's (so not sealed again over a disk
/// error).
#[test]
fn a_disk_error_under_the_kept_keys_is_not_taken_for_a_planted_copy() {
    let mut disk = Disk::default();
    let mut random = Counter(900);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.make_kept::<Ours>("disk", Kind::Seal, &mut disk, &mut random).unwrap();
    ring.keep_tpm_copy::<Ours>(&key(0x71), &[0x3C; 300], &mut disk, &mut random).unwrap();
    let copy = ring.tpm_copy(&mut disk).unwrap().unwrap();
    let mut later = Ring::new();
    assert_eq!(later.unlock_by_tpm::<Ours>(&key(0x71), &copy, &mut KeysUnreadable(&mut disk)), Err(Error::Storage));
    assert!(!later.is_unlocked());
    assert_eq!(ring.tpm_copy_matches::<Ours>(&key(0x71), &copy, &mut KeysUnreadable(&mut disk)), Err(Error::Storage));
    // With the disk well again, both as before.
    assert!(ring.tpm_copy_matches::<Ours>(&key(0x71), &copy, &mut disk).unwrap());
    later.unlock_by_tpm::<Ours>(&key(0x71), &copy, &mut disk).unwrap();
}

/// A ring with no kept keys is unlocked by its copy with nothing to try
/// the master key on - the limit k182-3's journal writes down - and the
/// master key is still the ring's: a key made after opens under a
/// passphrase unlock.
#[test]
fn a_ring_with_no_kept_keys_is_unlocked_by_its_copy_alone() {
    let mut disk = Disk::default();
    let mut random = Counter(950);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.keep_tpm_copy::<Ours>(&key(0x71), &[0x3C; 300], &mut disk, &mut random).unwrap();
    let copy = ring.tpm_copy(&mut disk).unwrap().unwrap();
    let mut later = Ring::new();
    later.unlock_by_tpm::<Ours>(&key(0x71), &copy, &mut disk).unwrap();
    let made = later.make_kept::<Ours>("after", Kind::Seal, &mut disk, &mut random).unwrap();
    let mut by_passphrase = Ring::new();
    by_passphrase.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(by_passphrase.open_kept::<Ours>("after", &mut disk).unwrap().1.bytes(), made.bytes());
    // Locked, a copy is not asked whether it matches.
    assert_eq!(Ring::new().tpm_copy_matches::<Ours>(&key(0x71), &copy, &mut disk), Err(Error::Locked));
}

#[test]
fn a_users_volume_key_is_the_same_at_every_unlock_and_another_for_each_volume_and_ring() {
    let mut disk = Disk::default();
    let mut random = Counter(0);
    let mut ring = Ring::of_user(1001);
    ring.unlock::<Ours>(b"ann's password", &mut disk, &mut random).unwrap();
    let id = [7u8; VOLUME_ID];
    let key = ring.volume_key::<Ours>(&id).unwrap();
    assert_ne!(key.bytes(), ring.volume_key::<Ours>(&[8u8; VOLUME_ID]).unwrap().bytes(), "another volume, another key");
    assert_ne!(key.bytes(), ring.hibernate_key::<Ours>(&[7u8; HIBERNATE_SALT]).unwrap().bytes(), "not the hibernate key");
    assert_eq!(ring.volume_key::<Ours>(&[7u8; 15]).map(|_| ()), Err(Error::Length));
    // Rewrapped under a new password: the same master key, so the same key.
    ring.rewrap::<Ours>(b"ann's new password", &mut disk, &mut random).unwrap();
    let mut again = Ring::of_user(1001);
    again.unlock::<Ours>(b"ann's new password", &mut disk, &mut random).unwrap();
    assert_eq!(again.volume_key::<Ours>(&id).unwrap().bytes(), key.bytes());
    // Bob's ring, another key for the same volume.
    let mut bob = Ring::of_user(1002);
    bob.unlock::<Ours>(b"bob's password", &mut disk, &mut random).unwrap();
    assert_ne!(bob.volume_key::<Ours>(&id).unwrap().bytes(), key.bytes());
    ring.lock();
    assert_eq!(ring.volume_key::<Ours>(&id).map(|_| ()), Err(Error::Locked));
}

#[test]
fn host_keys_are_sign_keys_named_host() {
    assert!(host_key_allowed("host.ssh-ed25519", Kind::Sign));
    // Not a host key's name, or not one a key may have.
    assert!(!host_key_allowed("host.", Kind::Sign));
    assert!(!host_key_allowed("ssh-host", Kind::Sign));
    assert!(!host_key_allowed("hostkey", Kind::Sign));
    assert!(!host_key_allowed("host.Bad", Kind::Sign));
    // Not Ed25519 alone.
    assert!(!host_key_allowed("host.ssh-ed25519", Kind::Seal));
    assert!(!host_key_allowed("host.ssh-ed25519", Kind::Derive));
    assert!(!host_key_allowed("host.ssh-ed25519", Kind::SignHybrid));
}

#[test]
fn kernel_signing_keys_are_named_kernel() {
    // kernel-keyring-1: the names whose kept keys sign memory objects.
    assert!(signs_memory("kernel.sign"));
    assert!(signs_memory("kernel.test-2"));
    assert!(!signs_memory("kernel."));
    assert!(!signs_memory("kernel"));
    assert!(!signs_memory("kernelsign"));
    assert!(!signs_memory("host.kernel"));
    assert!(!signs_memory("kernel.Bad"));
    assert_eq!(SIGN_MEMORY_MAX, 64 << 20);
}

#[test]
fn a_host_signature_is_fresh_once_within_its_time() {
    let mut signed = HostSigned::new(100);
    let h = [7u8; 32];
    assert!(signed.record(&h, 1000));
    // Other bytes, a part of them, more of them: no.
    assert!(!signed.fresh(&[8u8; 32], 1001));
    assert!(!signed.fresh(&h[..31], 1001));
    assert!(!signed.fresh(&[7u8; 33], 1001));
    // Once, then used up.
    assert!(signed.fresh(&h, 1099));
    assert!(!signed.fresh(&h, 1099));
    // Too old: no, and cleared.
    assert!(signed.record(&h, 2000));
    assert!(!signed.fresh(&h, 2100));
    assert!(!signed.fresh(&h, 2050));
    // Signed twice: fresh once.
    assert!(signed.record(&h, 3000));
    assert!(signed.record(&h, 3001));
    assert!(signed.fresh(&h, 3002));
    assert!(!signed.fresh(&h, 3002));
    // A SHA-512 exchange's 64 bytes are kept; 65, and nothing, are not.
    assert!(signed.record(&[1u8; 64], 4000));
    assert!(signed.fresh(&[1u8; 64], 4000));
    assert!(!signed.record(&[1u8; 65], 4000));
    assert!(!signed.fresh(&[1u8; 65], 4000));
    assert!(!signed.record(&[], 4000));
    assert!(!signed.fresh(&[], 4000));
}

#[test]
fn a_full_host_record_drops_the_oldest_and_fails_closed() {
    let mut signed = HostSigned::new(1000);
    let message = |n: usize| (n as u32).to_le_bytes();
    for n in 0..HOST_RECORDS {
        assert!(signed.record(&message(n), 10 + n as u64));
    }
    assert_eq!(signed.dropped, 0);
    // One more: the oldest (0) goes, and is no longer fresh.
    assert!(signed.record(&message(HOST_RECORDS), 500));
    assert_eq!(signed.dropped, 1);
    assert!(!signed.fresh(&message(0), 501));
    assert!(signed.fresh(&message(1), 501));
    assert!(signed.fresh(&message(HOST_RECORDS), 501));
    // A used-up record's room is taken before a live one is dropped.
    assert!(signed.record(&message(9999), 502));
    assert_eq!(signed.dropped, 1);
    assert!(signed.fresh(&message(2), 503));
    // Expired rooms are taken too: none dropped.
    for n in 0..HOST_RECORDS {
        assert!(signed.record(&message(n + 20_000), 5000));
    }
    assert_eq!(signed.dropped, 1);
}

/// Every keyring request, written as keyd receives it (bt-keyring-1).
fn every_request() -> alloc::vec::Vec<(&'static str, alloc::vec::Vec<u8>)> {
    use protocols::keyring::*;
    let mut out = alloc::vec::Vec::new();
    let mut put = |what: &'static str, n: Option<usize>, buf: &[u8]| out.push((what, buf[..n.expect("fits")].to_vec()));
    let mut b = [0u8; 512];
    macro_rules! one {
        ($what:expr, $m:expr) => {{
            let n = $m.encode(&mut b);
            put($what, n, &b);
        }};
    }
    one!("Version", Version { version: 1 });
    one!("Ping", Ping);
    one!("Make", Make { kind: 1, name: "bluetooth.bonds" });
    one!("Open", Open { name: "bluetooth.bonds" });
    one!("List", List);
    one!("Forget", Forget { name: "bluetooth.bonds" });
    one!("Unlock", Unlock { passphrase: b"a passphrase" });
    one!("Lock", Lock);
    one!("State", State);
    one!("Hibernate", Hibernate { salt: &[0x5A; 16] });
    one!("Seal", Seal { aad: b"bound", data: b"secret" });
    one!("Unseal", Unseal { aad: b"bound", sealed: &[1; 41] });
    one!("Sign", Sign { data: b"a package" });
    one!("Public", Public);
    one!("Derive", Derive { kind: 1, context: b"disk 1" });
    one!("Describe", Describe);
    one!("SignBlock", SignBlock { context: "TheTaaJ package 1", digest: &[9; 32] });
    one!("Import", Import { kind: 1, name: "bluetooth.bonds", secret: &[9; 32] });
    one!("WaitUnlocked", WaitUnlocked { name: "" });
    one!("Session", Session { user: 1001, password: b"ann's password" });
    one!("Rewrap", Rewrap { user: 1002, password: b"new" });
    one!("Retire", Retire { user: 1001 });
    one!("TpmSeal", TpmSeal);
    one!("TpmForget", TpmForget);
    one!("TpmUnlock", TpmUnlock);
    one!("HibernateUser", HibernateUser { salt: &[7; 16], user: 1001 });
    one!("WaitUser", WaitUser { user: 1001 });
    one!("VolumeKey", VolumeKey { user: 1001, volume: b"sixteen byte id!" });
    one!("WrapVolume", WrapVolume { volume: b"sixteen byte id!", master: &[9; 32] });
    one!("UnwrapVolume", UnwrapVolume { volume: b"sixteen byte id!", wrapped: &[9; 72] });
    one!("Join", Join { user: 1001 });
    one!("Fresh", Fresh { h: &[3; 32] });
    one!("SignMemory", SignMemory { length: 12 << 20 });
    out
}

fn encoded(m: impl FnOnce(&mut [u8]) -> Option<usize>) -> alloc::vec::Vec<u8> {
    let mut b = [0u8; 512];
    let n = m(&mut b).expect("fits");
    b[..n].to_vec()
}

#[test]
fn bluetooth_keys_are_seal_keys_named_bluetooth() {
    assert!(bluetooth_key_allowed("bluetooth.bonds", Kind::Seal));
    assert!(bluetooth_key_allowed("bluetooth.x", Kind::Seal));
    // Not a Bluetooth key's name, or not one a key may have.
    for name in ["bluetooth.", "bluetooth", "bluetoothbonds", "host.bonds", "bluetooth.Bonds", "kernel.bluetooth", "bonds", "", "xbluetooth.bonds"] {
        assert!(!bluetooth_key_allowed(name, Kind::Seal), "{name}");
    }
    // A sealing key alone.
    for kind in [Kind::Sign, Kind::Derive, Kind::SignHybrid] {
        assert!(!bluetooth_key_allowed("bluetooth.bonds", kind), "{kind:?}");
    }
    assert_eq!(BLUETOOTH_PREFIX, "bluetooth.");
}

#[test]
fn keyring_bluetooth_answers_its_few_requests_alone() {
    use protocols::keyring::*;
    // What it answers: the ring's state and wait, and the bond key opened
    // or made by its name.
    let allowed = [
        "Version", "Ping", "Make", "Open", "State", "WaitUnlocked",
    ];
    for (what, message) in every_request() {
        let refused = bluetooth_refuses(&message);
        assert_eq!(refused.is_none(), allowed.contains(&what), "{what}: {:?}", refused.map(|r| core::str::from_utf8(r).unwrap()));
    }
    // keyring.admin's calls - and those reaching a user's ring - are
    // refused as not this channel's, by name.
    for what in ["List", "Forget", "Unlock", "Lock", "Import", "TpmSeal", "TpmForget", "TpmUnlock", "Fresh", "WrapVolume", "UnwrapVolume", "Session", "Join", "Rewrap", "Retire", "VolumeKey", "Hibernate", "HibernateUser", "WaitUser"] {
        let (_, message) = every_request().into_iter().find(|(w, _)| *w == what).unwrap();
        assert_eq!(
            bluetooth_refuses(&message),
            Some(&b"not a request on keyring.bluetooth: it opens or makes a Bluetooth key, and waits for the ring, alone"[..]),
            "{what}"
        );
    }
    let narrow = Some(&b"keyring.bluetooth opens, makes and waits for a Bluetooth key alone: a sealing key named bluetooth.*"[..]);
    // Another name: opened, made or waited for.
    for name in ["host.ssh-ed25519", "kernel.sign", "disk", "bluetooth.", "bluetooth", "bluetooth.Bad"] {
        assert_eq!(bluetooth_refuses(&encoded(|b| Open { name }.encode(b))), narrow, "Open {name}");
        assert_eq!(bluetooth_refuses(&encoded(|b| Make { kind: 1, name }.encode(b))), narrow, "Make {name}");
        assert_eq!(bluetooth_refuses(&encoded(|b| WaitUnlocked { name }.encode(b))), narrow, "WaitUnlocked {name}");
    }
    // Another kind, by a Bluetooth name; a kind there is none of.
    for kind in [0u8, 2, 3, 4, 5, 255] {
        assert_eq!(bluetooth_refuses(&encoded(|b| Make { kind, name: "bluetooth.bonds" }.encode(b))), narrow, "Make kind {kind}");
    }
    // A key for the moment: no name.
    assert_eq!(bluetooth_refuses(&encoded(|b| Make { kind: 1, name: "" }.encode(b))), narrow);
    // What it takes.
    assert_eq!(bluetooth_refuses(&encoded(|b| Make { kind: 1, name: "bluetooth.bonds" }.encode(b))), None);
    assert_eq!(bluetooth_refuses(&encoded(|b| Open { name: "bluetooth.bonds" }.encode(b))), None);
    assert_eq!(bluetooth_refuses(&encoded(|b| WaitUnlocked { name: "bluetooth.bonds" }.encode(b))), None);
    assert_eq!(bluetooth_refuses(&encoded(|b| WaitUnlocked { name: "" }.encode(b))), None);
    // Not a request at all.
    assert!(bluetooth_refuses(&[]).is_some());
    assert!(bluetooth_refuses(&[0xEE, 1, 2]).is_some());
}

#[test]
fn a_key_had_on_keyring_bluetooth_seals_and_unseals_alone() {
    let allowed = ["Seal", "Unseal", "Describe"];
    for (what, message) in every_request() {
        let refused = bluetooth_key_refuses(&message);
        assert_eq!(refused.is_none(), allowed.contains(&what), "{what}");
        if !allowed.contains(&what) {
            assert_eq!(refused, Some(&b"a key had on keyring.bluetooth seals and unseals alone"[..]), "{what}");
        }
    }
    // Derive and Sign above, by name: refused.
    for what in ["Derive", "Sign", "SignBlock", "SignMemory", "Public"] {
        let (_, message) = every_request().into_iter().find(|(w, _)| *w == what).unwrap();
        assert!(bluetooth_key_refuses(&message).is_some(), "{what}");
    }
    assert!(bluetooth_key_refuses(&[]).is_some());
}

#[test]
fn wifi_keys_are_seal_keys_named_wifi() {
    assert!(wifi_key_allowed("wifi.networks", Kind::Seal));
    assert!(wifi_key_allowed("wifi.x", Kind::Seal));
    for name in ["wifi.", "wifi", "wifinetworks", "bluetooth.networks", "wifi.Networks", "kernel.wifi", "networks", "", "xwifi.networks", "bluetooth.bonds"] {
        assert!(!wifi_key_allowed(name, Kind::Seal), "{name}");
    }
    for kind in [Kind::Sign, Kind::Derive, Kind::SignHybrid] {
        assert!(!wifi_key_allowed("wifi.networks", kind), "{kind:?}");
    }
    assert_eq!(WIFI_PREFIX, "wifi.");
    // Neither narrow channel reaches the other's keys.
    assert!(!bluetooth_key_allowed("wifi.networks", Kind::Seal));
}

#[test]
fn keyring_wifi_answers_its_few_requests_alone() {
    use protocols::keyring::*;
    // (every_request's Make and Open name bluetooth.bonds: refused here.)
    let allowed = ["Version", "Ping", "State", "WaitUnlocked"];
    for (what, message) in every_request() {
        let refused = wifi_refuses(&message);
        assert_eq!(refused.is_none(), allowed.contains(&what), "{what}: {:?}", refused.map(|r| core::str::from_utf8(r).unwrap()));
    }
    for what in ["List", "Forget", "Unlock", "Lock", "Import", "TpmSeal", "TpmForget", "TpmUnlock", "Fresh", "WrapVolume", "UnwrapVolume", "Session", "Join", "Rewrap", "Retire", "VolumeKey", "Hibernate", "HibernateUser", "WaitUser"] {
        let (_, message) = every_request().into_iter().find(|(w, _)| *w == what).unwrap();
        assert_eq!(wifi_refuses(&message), Some(&b"not a request on keyring.wifi: it opens or makes a Wi-Fi key, and waits for the ring, alone"[..]), "{what}");
    }
    let narrow = Some(&b"keyring.wifi opens, makes and waits for a Wi-Fi key alone: a sealing key named wifi.*"[..]);
    for name in ["host.ssh-ed25519", "bluetooth.bonds", "disk", "wifi.", "wifi", "wifi.Bad"] {
        assert_eq!(wifi_refuses(&encoded(|b| Open { name }.encode(b))), narrow, "Open {name}");
        assert_eq!(wifi_refuses(&encoded(|b| Make { kind: 1, name }.encode(b))), narrow, "Make {name}");
        assert_eq!(wifi_refuses(&encoded(|b| WaitUnlocked { name }.encode(b))), narrow, "WaitUnlocked {name}");
    }
    for kind in [0u8, 2, 3, 4, 5, 255] {
        assert_eq!(wifi_refuses(&encoded(|b| Make { kind, name: "wifi.networks" }.encode(b))), narrow, "Make kind {kind}");
    }
    assert_eq!(wifi_refuses(&encoded(|b| Make { kind: 1, name: "" }.encode(b))), narrow);
    assert_eq!(wifi_refuses(&encoded(|b| Make { kind: 1, name: "wifi.networks" }.encode(b))), None);
    assert_eq!(wifi_refuses(&encoded(|b| Open { name: "wifi.networks" }.encode(b))), None);
    assert_eq!(wifi_refuses(&encoded(|b| WaitUnlocked { name: "wifi.networks" }.encode(b))), None);
    assert_eq!(wifi_refuses(&encoded(|b| WaitUnlocked { name: "" }.encode(b))), None);
    assert!(wifi_refuses(&[]).is_some());
    assert!(wifi_refuses(&[0xEE, 1, 2]).is_some());
}

#[test]
fn a_key_had_on_keyring_wifi_seals_and_unseals_alone() {
    let allowed = ["Seal", "Unseal", "Describe"];
    for (what, message) in every_request() {
        let refused = wifi_key_refuses(&message);
        assert_eq!(refused.is_none(), allowed.contains(&what), "{what}");
        if !allowed.contains(&what) {
            assert_eq!(refused, Some(&b"a key had on keyring.wifi seals and unseals alone"[..]), "{what}");
        }
    }
    assert!(wifi_key_refuses(&[]).is_some());
}

/// keyd-lock-1's review, bug 2: a ring a live session holds, locked with
/// its screen, is never answered as a logged-out user's - the log-in
/// would set it aside, and every key kept in it with it.
#[test]
fn a_live_locked_ring_is_not_a_logged_out_one() {
    assert_eq!(rewrap_answer(true, 1), RewrapAnswer::Rewrap);
    assert_eq!(rewrap_answer(true, 0), RewrapAnswer::Rewrap);
    assert_eq!(rewrap_answer(false, 0), RewrapAnswer::NotLive);
    assert_eq!(rewrap_answer(false, 1), RewrapAnswer::LiveLocked, "its screen is locked: refused, never set aside");
    assert_eq!(rewrap_answer(false, 64), RewrapAnswer::LiveLocked);
}

/// keyd-lock-1's review, bug 1b: a Session refused after its unlock (no
/// room for its channel) leaves the ring as it found it - locked if it
/// was, whatever channels hold it (the screen lock's).
#[test]
fn a_refused_session_leaves_a_locked_ring_locked() {
    assert!(relock_after_refused_session(false, 0));
    assert!(relock_after_refused_session(false, 3), "locked by the screen, held by its session: locked again");
    assert!(!relock_after_refused_session(true, 3), "it was unlocked: the session's channels keep it so");
    assert!(relock_after_refused_session(true, 0), "nothing holds it: locked, as when the last session goes");
}

/// keyd-lock-1's review, point 5: the hibernation key kept through a
/// screen lock is the ring's own for keyd's salt - the unlocked ring
/// gives the same key for that salt again, so the resume still needs the
/// password - and it says salt then key.
#[test]
fn a_held_hibernation_key_is_the_ring_s_for_its_own_salt() {
    let mut disk = Disk::default();
    let mut random = Counter(11);
    let mut ring = Ring::new();
    assert!(HeldHibernate::hold::<Ours>(&ring, &mut random).is_err(), "a locked ring holds nothing");
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    let held = HeldHibernate::hold::<Ours>(&ring, &mut random).unwrap();
    let other = HeldHibernate::hold::<Ours>(&ring, &mut random).unwrap();
    assert_ne!(held.salt, other.salt, "a salt of its own each time");
    ring.lock();
    let mut data = Vec::new();
    held.answer(&mut data);
    assert_eq!(data.len(), 48);
    let asked = [9u8; HIBERNATE_SALT];
    let mut key = [0u8; 32];
    let salt = hibernate_answer(&data, &asked, true, &mut key).unwrap();
    assert_eq!(salt, held.salt);
    assert_eq!(hibernate_answer(&data, &asked, false, &mut [0; 32]), None, "a resume takes no salt from keyd");
    // The resume: the ring unlocked by the password derives it again.
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    assert_eq!(&key[..], ring.hibernate_key::<Ours>(&salt).unwrap().bytes());
    // An unlocked ring's answer: the key for the salt asked.
    let k = ring.hibernate_key::<Ours>(&asked).unwrap();
    let mut got = [0u8; 32];
    assert_eq!(hibernate_answer(k.bytes(), &asked, false, &mut got), Some(asked));
    assert_eq!(&got[..], k.bytes());
    assert_eq!(hibernate_answer(k.bytes(), &asked, true, &mut got), Some(asked));
    for wrong in [0usize, 16, 31, 33, 47, 49] {
        assert_eq!(hibernate_answer(&vec![1u8; wrong], &asked, true, &mut got), None, "{wrong} bytes");
    }
}

/// keyd-lock-1's fourth review: the key kept at a lock made in keyd's
/// own slot (`hold_in`), not moved there through a Result and an Option -
/// the ring's key for the salt it picked; a locked ring leaves the slot
/// empty.
#[test]
fn a_held_hibernation_key_is_made_where_it_is_kept() {
    let mut disk = Disk::default();
    let mut random = Counter(17);
    let mut ring = Ring::new();
    let mut slot = None;
    assert!(HeldHibernate::hold_in::<Ours>(&mut slot, &ring, &mut random).is_err(), "a locked ring holds nothing");
    assert!(slot.is_none());
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    HeldHibernate::hold_in::<Ours>(&mut slot, &ring, &mut random).unwrap();
    let mut data = Vec::new();
    assert!(give_held(&mut slot, &mut data));
    assert_eq!(data.len(), 48);
    let salt: [u8; HIBERNATE_SALT] = data[..16].try_into().unwrap();
    assert_ne!(salt, [0; HIBERNATE_SALT], "a salt drawn");
    assert_eq!(&data[16..], ring.hibernate_key::<Ours>(&salt).unwrap().bytes());
}

/// keyd-lock-1's third review: the key kept at a lock is given for every
/// image of that lock - each image has its own salt2, so a failed
/// snapshot or write does not use it up - and dropping it wipes it where
/// it lies, not a moved copy.
#[test]
fn a_held_hibernation_key_survives_a_failed_image_and_is_wiped_in_place() {
    let mut disk = Disk::default();
    let mut random = Counter(13);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    let mut held = Some(HeldHibernate::hold::<Ours>(&ring, &mut random).unwrap());
    ring.lock();
    let mut first = Vec::new();
    assert!(give_held(&mut held, &mut first));
    assert_eq!(first.len(), 48);
    let key: [u8; 32] = first[16..].try_into().unwrap();
    let mut again = Vec::new();
    assert!(give_held(&mut held, &mut again), "a retry after a failed image gets the same key");
    assert_eq!(again, first);
    // Dropped where it lies (keyd's `held = None`): the Option's own
    // bytes no longer hold the key. (Read back through a pointer: a
    // test of what is left in memory.)
    drop_held(&mut held);
    assert!(held.is_none());
    // SAFETY: the bytes of a live local, read as bytes.
    let left = unsafe { core::slice::from_raw_parts((&raw const held).cast::<u8>(), core::mem::size_of_val(&held)) };
    assert!(!left.windows(32).any(|w| w == key), "the key left in the Option's storage");
    let mut none = Vec::new();
    assert!(!give_held(&mut held, &mut none), "dropped: nothing to give");
}

/// keyd-lock-1's third review (MaK's salt2, mail 609): an image's key is
/// HKDF-SHA256 of K, with the image's own salt2 as HKDF's salt and the
/// format's info - another salt2, another key, never K itself.
#[test]
fn an_image_key_comes_from_k_and_its_own_salt2() {
    let k = [0x42u8; 32];
    let mut a = [0u8; 32];
    let mut b = [0u8; 32];
    hibernate_image_key::<Ours>(&k, &[1; 16], b"taaj hibernate image v7", &mut a).unwrap();
    hibernate_image_key::<Ours>(&k, &[2; 16], b"taaj hibernate image v7", &mut b).unwrap();
    assert_ne!(a, b, "another salt2, another key");
    assert_ne!(a, k, "never K itself");
    let mut c = [0u8; 32];
    hibernate_image_key::<Ours>(&k, &[1; 16], b"taaj hibernate image v6", &mut c).unwrap();
    assert_ne!(a, c, "another format, another key");
    let mut expect = [0u8; 32];
    Ours::hkdf_sha256(&[1; 16], &k, b"taaj hibernate image v7", &mut expect).unwrap();
    assert_eq!(a, expect);
}

/// A keyd for `passwd`'s order: the user's ring, `unlocked` and held by
/// `channels` sessions; `opens_new`: what trying the new password on it
/// says.
struct PasswdKeyd {
    unlocked: bool,
    channels: u32,
    opens_new: RingTry,
    answer: Option<RewrapSaid>,
    steps: Vec<&'static str>,
}

fn keyd(unlocked: bool, channels: u32) -> PasswdKeyd {
    PasswdKeyd { unlocked, channels, opens_new: RingTry::Forged, answer: None, steps: Vec::new() }
}

fn passwd_with(keyd: &mut PasswdKeyd, write_ok: bool) -> PasswdDone {
    let keyd = core::cell::RefCell::new(keyd);
    passwd(
        &mut || {
            let mut keyd = keyd.borrow_mut();
            keyd.steps.push("rewrap");
            if let Some(answer) = keyd.answer {
                return answer;
            }
            match rewrap_answer(keyd.unlocked, keyd.channels) {
                RewrapAnswer::Rewrap => RewrapSaid::Rewrapped,
                RewrapAnswer::LiveLocked => RewrapSaid::Refused,
                RewrapAnswer::NotLive => RewrapSaid::NotLive,
            }
        },
        &mut || {
            keyd.borrow_mut().steps.push("write");
            write_ok
        },
        &mut || {
            let mut keyd = keyd.borrow_mut();
            keyd.steps.push("try");
            keyd.opens_new
        },
        &mut || {
            keyd.borrow_mut().steps.push("retire");
            true
        },
    )
}

/// keyd-lock-1's second review, bug 2: bob's screen locks after the
/// administrator typed `passwd bob` - while the new password is typed.
/// Nothing is written: the list never says the new password while his
/// live ring opens only with the old.
#[test]
fn passwd_with_a_lock_in_between_changes_nothing() {
    let mut k = keyd(false, 1);
    assert_eq!(passwd_with(&mut k, true), PasswdDone::NothingChanged(RewrapSaid::Refused));
    assert!(!k.steps.contains(&"write"), "the list written before the ring followed: {:?}", k.steps);
    assert!(!k.steps.contains(&"retire"));
    // Unlocked: the ring first, then the list.
    let mut k = keyd(true, 1);
    assert_eq!(passwd_with(&mut k, true), PasswdDone::Changed(RingAfter::Rewrapped));
    assert_eq!(k.steps, ["rewrap", "write"]);
    // The list cannot be written after the ring followed: said, to mend.
    let mut k = keyd(true, 1);
    assert_eq!(passwd_with(&mut k, false), PasswdDone::RingAheadOfList);
    // Logged out, the new password not opening it: the list first
    // written, then the ring set aside.
    let mut k = keyd(false, 0);
    assert_eq!(passwd_with(&mut k, true), PasswdDone::Changed(RingAfter::SetAside(true)));
    assert_eq!(k.steps, ["rewrap", "try", "write", "retire"]);
    let mut k = keyd(false, 0);
    assert_eq!(passwd_with(&mut k, false), PasswdDone::NothingChanged(RewrapSaid::NotLive));
    assert!(!k.steps.contains(&"retire"), "a ring set aside for a password never written");
}

/// keyd-lock-1's third review, bug 1: the mend after a cut (the ring
/// rewrapped, the list not written) is done after the user logged out:
/// the ring already opens with the new password, and is kept - never set
/// aside with its keys.
#[test]
fn passwd_keeps_a_logged_out_ring_the_new_password_opens() {
    let mut k = keyd(false, 0);
    k.opens_new = RingTry::Opens;
    assert_eq!(passwd_with(&mut k, true), PasswdDone::Changed(RingAfter::FollowsAlready));
    assert!(!k.steps.contains(&"retire"), "a ring the new password opens set aside: {:?}", k.steps);
    // No answer to a Rewrap that was sent: unknown, nothing written.
    let mut k = keyd(true, 1);
    k.answer = Some(RewrapSaid::Unknown);
    assert_eq!(passwd_with(&mut k, true), PasswdDone::Unknown);
    assert_eq!(k.steps, ["rewrap"]);
    // No keyring.admin at all: stopped before anything.
    let mut k = keyd(true, 1);
    k.answer = Some(RewrapSaid::NoKeyd);
    assert_eq!(passwd_with(&mut k, true), PasswdDone::NothingChanged(RewrapSaid::NoKeyd));
    assert!(!k.steps.contains(&"write"));
    // keyd refused it outright (its disk, a length): nothing changed.
    let mut k = keyd(true, 1);
    k.answer = Some(RewrapSaid::Failed);
    assert_eq!(passwd_with(&mut k, true), PasswdDone::NothingChanged(RewrapSaid::Failed));
    assert!(!k.steps.contains(&"write"));
}

/// keyd-lock-1's fifth review: a logged-out ring keyd says is DAMAGED
/// (undecodable, bad Argon2 parameters, a check failing) opens with no
/// password: it is set aside after the list is written, said as damaged -
/// never "try again" for ever, which would leave the administrator no way
/// to reset a forgotten password but userdel.
#[test]
fn passwd_sets_aside_a_damaged_logged_out_ring() {
    let mut k = keyd(false, 0);
    k.opens_new = RingTry::Damaged;
    assert_eq!(passwd_with(&mut k, true), PasswdDone::Changed(RingAfter::DamagedSetAside(true)));
    assert_eq!(k.steps, ["rewrap", "try", "write", "retire"]);
    // The list not written: nothing changed, the ring kept.
    let mut k = keyd(false, 0);
    k.opens_new = RingTry::Damaged;
    assert_eq!(passwd_with(&mut k, false), PasswdDone::NothingChanged(RewrapSaid::NotLive));
    assert!(!k.steps.contains(&"retire"));
}

/// keyd-lock-1's fourth review: the new password tried on a logged-out
/// ring is refused for another reason than a wrong password - too soon
/// after the old one was mistyped (keyd's backoff), its table full, its
/// disk, no answer. The ring is never set aside for that (its keys would
/// be lost), and nothing is written: the administrator is told to try
/// again. Only FORGED sets it aside.
#[test]
fn passwd_never_sets_aside_a_ring_it_could_not_try() {
    let mut k = keyd(false, 0);
    k.opens_new = RingTry::Other;
    assert_eq!(passwd_with(&mut k, true), PasswdDone::NotTried);
    assert!(!k.steps.contains(&"retire"), "a ring set aside on a refusal that was not FORGED: {:?}", k.steps);
    assert!(!k.steps.contains(&"write"), "the list written for a ring that could not be tried: {:?}", k.steps);
    // Tried before the list is written: the new password opening it,
    // then the list.
    let mut k = keyd(false, 0);
    k.opens_new = RingTry::Opens;
    assert_eq!(passwd_with(&mut k, true), PasswdDone::Changed(RingAfter::FollowsAlready));
    assert_eq!(k.steps, ["rewrap", "try", "write"]);
    // Opens with it, the list not written: the ring is ahead of the list.
    let mut k = keyd(false, 0);
    k.opens_new = RingTry::Opens;
    assert_eq!(passwd_with(&mut k, false), PasswdDone::LoggedOutRingAheadOfList, "its own message: they are not logged in");
    assert!(!k.steps.contains(&"retire"));
}

/// keyd-lock-1's sixth review: a second set-aside kept the first - each
/// earlier ring moves one place older, and only the oldest of
/// RETIRED_KEEP is dropped, when every name is taken.
#[test]
fn a_set_aside_keeps_the_ones_before_it() {
    let names = retired_names(7);
    assert_eq!(names, ["var/keys/users/7.retired", "var/keys/users/7.retired.1", "var/keys/users/7.retired.2", "var/keys/users/7.retired.3"]);
    let plan = |taken: &[usize]| {
        let names = retired_names(7);
        retire_plan(7, &mut |name| taken.iter().any(|&n| names[n] == name))
    };
    // None before: nothing moved, nothing dropped.
    let p = plan(&[]);
    assert!(p.drop.is_none() && p.moves.is_empty());
    // One before: it becomes .retired.1.
    let p = plan(&[0]);
    assert_eq!(p.drop, None, "the first set-aside ring removed by the second");
    assert_eq!(p.moves, [(names[0].clone(), names[1].clone())]);
    // Two before, in a row: the older first, so nothing is overwritten.
    let p = plan(&[0, 1]);
    assert_eq!(p.drop, None);
    assert_eq!(p.moves, [(names[1].clone(), names[2].clone()), (names[0].clone(), names[1].clone())]);
    // A gap: only the run before it moves.
    let p = plan(&[0, 2]);
    assert_eq!(p.drop, None);
    assert_eq!(p.moves, [(names[0].clone(), names[1].clone())]);
    // .retired free: nothing moves, whatever is older.
    let p = plan(&[1, 2, 3]);
    assert!(p.drop.is_none() && p.moves.is_empty());
    // Every name taken: the oldest dropped, the rest moved older.
    let p = plan(&[0, 1, 2, 3]);
    assert_eq!(p.drop, Some(names[3].clone()));
    assert_eq!(p.moves, [(names[2].clone(), names[3].clone()), (names[1].clone(), names[2].clone()), (names[0].clone(), names[1].clone())]);
}
