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
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        if self.refuse {
            return Err(Error::Storage);
        }
        let bytes = self.files.remove(from).ok_or(Error::NoSuch)?;
        self.files.insert(to.to_string(), bytes);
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
    assert_eq!(Kind::from_u8(6), None);
    for kind in [Kind::Seal, Kind::Sign, Kind::Derive, Kind::SignHybrid, Kind::SignP256] {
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
    assert_eq!(disk.files[RING_FILE].len(), RING3_LENGTH, "a new ring is version 3");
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
/// passphrase makes one a version 3 ring with the same master key - its
/// kept keys open as before, the old passphrase no longer does.
#[test]
fn a_version_1_ring_opens_and_rewrapping_makes_it_version_3() {
    let mut disk = Disk::default();
    let mut random = Counter(21);
    version_1_ring(b"old pass", &mut disk, &mut random);
    let mut ring = Ring::new();
    assert_eq!(ring.unlock::<Ours>(b"wrong", &mut disk, &mut random), Err(Error::Forged));
    assert_eq!(ring.unlock::<Ours>(b"old pass", &mut disk, &mut random), Ok(Unlocked::Opened));
    let kept = ring.make_kept::<Ours>("k", Kind::Seal, &mut disk, &mut random).unwrap();
    let hibernate = ring.hibernate_key::<Ours>(&[3; HIBERNATE_SALT]).unwrap();

    // A version 1 ring is not made version 3 by an unlock: its master key
    // is the passphrase's, and it has its check already.
    assert_eq!(disk.files[RING_FILE][8], 1);
    ring.rewrap::<Ours>(b"new pass", &mut disk, &mut random).unwrap();
    assert_eq!(disk.files[RING_FILE].len(), RING3_LENGTH);
    assert_eq!(disk.files[RING_FILE][8], 3);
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

/// review of k220-k245-1, bug 6: an administrator whose /var/session
/// could not be written still has a session, their ring unlocked - an
/// image then is not the system ring's, which any log-in resumes.
#[test]
fn the_system_ring_seals_no_image_while_a_users_ring_is_open() {
    let mut disk = Disk::default();
    let mut random = Counter(9);
    let mut system = Ring::new();
    system.unlock::<Ours>(b"system", &mut disk, &mut random).unwrap();
    let salt = [3u8; HIBERNATE_SALT];
    let locked = Ring::of_user(1001);
    let mut open = Ring::of_user(1002);
    let mut user_disk = Disk::default();
    open.unlock::<Ours>(b"bob's", &mut user_disk, &mut random).unwrap();
    assert!(system.system_hibernate_key::<Ours>([&locked], &salt).is_ok(), "nobody's session open: the system ring's");
    assert_eq!(system.system_hibernate_key::<Ours>([&locked, &open], &salt).map(|_| ()), Err(Error::WrongKind), "a session open: refused");
    open.lock();
    assert!(system.system_hibernate_key::<Ours>([&locked, &open], &salt).is_ok(), "the session ended: the system ring's again");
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
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        self.0.rename(from, to)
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
    // A version 3 ring's check tells the copy as the ring's: the kept
    // keys are not read at all.
    let mut checked = Ring::new();
    checked.unlock_by_tpm::<Ours>(&key(0x71), &copy, &mut KeysUnreadable(&mut disk)).unwrap();
    // A version 2 ring (no check: as before j102-kernel-1's second
    // review) is told by its first kept key.
    as_version_2(&mut disk);
    let mut later = Ring::new();
    assert_eq!(later.unlock_by_tpm::<Ours>(&key(0x71), &copy, &mut KeysUnreadable(&mut disk)), Err(Error::Storage));
    assert!(!later.is_unlocked());
    assert_eq!(ring.tpm_copy_matches::<Ours>(&key(0x71), &copy, &mut KeysUnreadable(&mut disk)), Err(Error::Storage));
    // With the disk well again, both as before.
    assert!(ring.tpm_copy_matches::<Ours>(&key(0x71), &copy, &mut disk).unwrap());
    later.unlock_by_tpm::<Ours>(&key(0x71), &copy, &mut disk).unwrap();
}

/// A ring's file made version 2 again, as before j102-kernel-1's second
/// review: its check taken away.
fn as_version_2(disk: &mut Disk) {
    let mut file = disk.files[RING_FILE].clone();
    assert_eq!(file[8], 3);
    file[8] = 2;
    file.truncate(RING2_LENGTH);
    disk.files.insert(RING_FILE.to_string(), file);
}

/// A ring with no kept keys (second review: the limit k182-3's journal
/// wrote down is gone) - its version 3 file's check tells its master key
/// - is unlocked by its copy, and the master key is still the ring's: a
/// key made after opens under a passphrase unlock.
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

/// A version 2 ring unlocked when no random bytes can be had: its check
/// cannot be sealed, so the ring opens and its file stays version 2 -
/// nothing half-written - and the next unlock that has random bytes
/// gives it its check (round2-fixes-1: coverage of tpm-forget-2's
/// unlock).
#[test]
fn a_version_2_ring_is_checked_at_the_next_unlock_that_has_random_bytes() {
    let mut disk = Disk::default();
    let mut random = Counter(970);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    as_version_2(&mut disk);
    let before = disk.files[RING_FILE].clone();
    let mut later = Ring::new();
    assert_eq!(later.unlock::<Ours>(b"pass", &mut disk, &mut Empty), Ok(Unlocked::Opened));
    assert!(later.is_unlocked());
    assert_eq!(disk.files[RING_FILE], before, "left at version 2");
    let mut again = Ring::new();
    assert_eq!(again.unlock::<Ours>(b"pass", &mut disk, &mut random), Ok(Unlocked::Opened));
    assert_eq!((disk.files[RING_FILE][8], disk.files[RING_FILE].len()), (3, RING3_LENGTH));
}

/// A version 2 ring with a kept key of its own, and a copy someone
/// planted - their master key under a key the TPM gives them: their
/// master key does not open the ring's kept key (DAMAGED there), so the
/// copy is FORGED; the ring's own copy is taken (round2-fixes-1:
/// coverage of tpm-forget-2's master_of_copy).
#[test]
fn a_planted_copy_does_not_open_a_version_2_rings_kept_key() {
    let mut disk = Disk::default();
    let mut random = Counter(980);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.make_kept::<Ours>("disk", Kind::Seal, &mut disk, &mut random).unwrap();
    ring.keep_tpm_copy::<Ours>(&key(0x73), &[0x3C; 300], &mut disk, &mut random).unwrap();
    let genuine = ring.tpm_copy(&mut disk).unwrap().unwrap();
    let mut their_disk = Disk::default();
    let mut theirs = Ring::new();
    theirs.unlock::<Ours>(b"mine", &mut their_disk, &mut random).unwrap();
    theirs.keep_tpm_copy::<Ours>(&key(0x74), &[0x3C; 300], &mut their_disk, &mut random).unwrap();
    let planted = theirs.tpm_copy(&mut their_disk).unwrap().unwrap();
    as_version_2(&mut disk);
    let mut later = Ring::new();
    assert_eq!(later.unlock_by_tpm::<Ours>(&key(0x74), &planted, &mut disk), Err(Error::Forged));
    assert!(!later.is_unlocked());
    later.unlock_by_tpm::<Ours>(&key(0x73), &genuine, &mut disk).unwrap();
    assert!(later.is_unlocked());
}

/// Staged copies are the system ring's alone: a user's ring, unlocked,
/// is refused and touches nothing - not the system ring's staged copies
/// either (round2-fixes-1: coverage of tpm-forget-2's
/// stage_tpm_copies).
#[test]
fn a_users_ring_stages_no_copies() {
    let mut disk = Disk::default();
    let mut random = Counter(990);
    let mut system = Ring::new();
    system.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    system.stage_tpm_copies::<Ours>((&key(0x61), &[0x61; 300]), Some((&key(0x62), &[0x62; 300])), &mut disk, &mut random).unwrap();
    assert!(disk.files.contains_key(TPM_STAGED_FILE) && disk.files.contains_key(TPM_NEXT_STAGED_FILE));
    let mut user = Ring::of_user(1000);
    user.unlock::<Ours>(b"password", &mut disk, &mut random).unwrap();
    let files = disk.files.clone();
    assert_eq!(user.stage_tpm_copies::<Ours>((&key(1), &[1; 300]), Some((&key(2), &[2; 300])), &mut disk, &mut random), Err(Error::WrongKind));
    assert_eq!(disk.files, files);
}

/// j102-kernel-1, second review: a copy someone wrote - their own master
/// key wrapped under a key the TPM gives them - for a ring with no kept
/// key was taken for the ring's (nothing to try it on). The version 3
/// file's check refuses it; a version 2 ring with no kept key refuses
/// every copy (nothing tells) until its next passphrase unlock, which
/// makes it version 3; the check broken is made anew by that unlock.
#[test]
fn a_planted_copy_is_refused_by_the_rings_check_with_no_kept_key() {
    let mut disk = Disk::default();
    let mut random = Counter(960);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.keep_tpm_copy::<Ours>(&key(0x71), &[0x3C; 300], &mut disk, &mut random).unwrap();
    let genuine = ring.tpm_copy(&mut disk).unwrap().unwrap();
    // Theirs: a ring of their own (another disk), its copy put here.
    let mut their_disk = Disk::default();
    let mut theirs = Ring::new();
    theirs.unlock::<Ours>(b"mine", &mut their_disk, &mut random).unwrap();
    theirs.keep_tpm_copy::<Ours>(&key(0x72), &[0x3C; 300], &mut their_disk, &mut random).unwrap();
    let planted = theirs.tpm_copy(&mut their_disk).unwrap().unwrap();
    let mut later = Ring::new();
    assert_eq!(later.unlock_by_tpm::<Ours>(&key(0x72), &planted, &mut disk), Err(Error::Forged));
    assert!(!later.is_unlocked());
    assert_eq!(ring.tpm_copy_matches::<Ours>(&key(0x72), &planted, &mut disk), Ok(false));
    later.unlock_by_tpm::<Ours>(&key(0x71), &genuine, &mut disk).unwrap();
    // Their kept key planted too, under their master, named to come
    // first: a version 3 ring's check still refuses their copy (a kept
    // key's file proves nothing - /var/keys is theirs to write).
    theirs.make_kept::<Ours>("aaa", Kind::Seal, &mut their_disk, &mut random).unwrap();
    let their_key = alloc::format!("{DIRECTORY}/aaa.key");
    disk.files.insert(their_key.clone(), their_disk.files[&their_key].clone());
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x72), &planted, &mut disk), Err(Error::Forged), "planted with a kept key of theirs");
    disk.files.remove(&their_key);
    // A version 2 ring with no kept key: nothing tells, so nothing is taken.
    as_version_2(&mut disk);
    let mut v2 = Ring::new();
    assert_eq!(v2.unlock_by_tpm::<Ours>(&key(0x72), &planted, &mut disk), Err(Error::Forged));
    assert_eq!(v2.unlock_by_tpm::<Ours>(&key(0x71), &genuine, &mut disk), Err(Error::Forged), "not even the ring's own, until the passphrase");
    // The passphrase's unlock makes it version 3, the same master key.
    v2.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(disk.files[RING_FILE][8], 3);
    assert_eq!(disk.files[RING_FILE].len(), RING3_LENGTH);
    let mut after = Ring::new();
    after.unlock_by_tpm::<Ours>(&key(0x71), &genuine, &mut disk).unwrap();
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x72), &planted, &mut disk), Err(Error::Forged));
    // Its check broken: copies refused; the passphrase writes a new one.
    let mut broken = disk.files[RING_FILE].clone();
    let last = broken.len() - 1;
    broken[last] ^= 1;
    disk.files.insert(RING_FILE.to_string(), broken);
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x71), &genuine, &mut disk), Err(Error::Forged));
    Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    Ring::new().unlock_by_tpm::<Ours>(&key(0x71), &genuine, &mut disk).unwrap();
    // The check opens under no other ring's directory: a user's ring's
    // file put in the system's place is no system ring's check.
    let mut user = Ring::of_user(1000);
    user.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    let user_file = disk.files[&alloc::format!("{}/ring", user_directory(1000))].clone();
    assert_eq!(RingFile::decode(&user_file).unwrap().checks::<Ours>(user.master().unwrap(), DIRECTORY), Some(false));
    assert_eq!(RingFile::decode(&user_file).unwrap().checks::<Ours>(user.master().unwrap(), &user_directory(1000)), Some(true));
    // No ring file at all: damaged, not taken.
    disk.files.remove(RING_FILE);
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x71), &genuine, &mut disk), Err(Error::Damaged));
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
    // ssh-ecdsa-1: a P-256 host key named host.ecdsa-*, and only there.
    assert!(host_key_allowed("host.ecdsa-sha2-nistp256", Kind::SignP256));
    assert!(host_key_allowed("host.ecdsa-x", Kind::SignP256));
    assert!(!host_key_allowed("host.ecdsa-sha2-nistp256", Kind::Sign), "the name fixes the kind");
    assert!(!host_key_allowed("host.ssh-ed25519", Kind::SignP256), "the name fixes the kind");
    assert!(!host_key_allowed("host.ecdsa-", Kind::SignP256), "a prefix alone");
    assert!(!host_key_allowed("host.ecdsa-", Kind::Sign), "nor is it an Ed25519 key's name");
    assert!(!host_key_allowed("ecdsa-sha2-nistp256", Kind::SignP256));
    assert!(!host_key_allowed("host.ecdsa-Bad", Kind::SignP256));
    assert!(!host_key_allowed("host.ecdsa-sha2-nistp256", Kind::Seal));
    assert_eq!(host_key_kind("host.ecdsa-sha2-nistp256"), Kind::SignP256);
    assert_eq!(host_key_kind("host.ssh-ed25519"), Kind::Sign);
    assert_eq!(host_key_kind("host.ecdsa"), Kind::Sign);
    assert!(host_key_name("host.ecdsa-sha2-nistp256") && host_key_name("host.ssh-ed25519"));
    assert!(!host_key_name("host.") && !host_key_name("kernel.sign"));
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

/// What the record is bound to in these tests.
const BOUND: KernelsBound = KernelsBound { epoch: 7, volume: [5; VOLUME_ID] };

/// The kernels that came up (j102-kernel-1, review): kept under the master
/// key, per slot, and what `kernels back` is checked against.
#[test]
fn the_kernels_that_came_up_are_recorded_per_slot_under_the_master_key() {
    let mut disk = Disk::default();
    let mut random = Counter(900);
    let mut ring = Ring::new();
    let a = <Ours as Suite>::sha256(b"kernel A");
    let b = <Ours as Suite>::sha256(b"kernel B");
    // Locked: neither read nor written.
    assert_eq!(ring.record_kernel::<Ours>(b'a', &a, &BOUND, &mut disk, &mut random), Err(Error::Locked));
    assert_eq!(ring.unlock::<Ours>(b"pass", &mut disk, &mut random), Ok(Unlocked::Made));
    let kept = ring.make_kept::<Ours>("disk", Kind::Seal, &mut disk, &mut random).unwrap();
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Ok(None));
    assert_eq!(ring.record_kernel::<Ours>(b'a', &a, &BOUND, &mut disk, &mut random), Ok(true));
    // The same again: nothing written.
    assert_eq!(ring.record_kernel::<Ours>(b'a', &a, &BOUND, &mut disk, &mut random), Ok(false));
    assert_eq!(ring.record_kernel::<Ours>(b'b', &b, &BOUND, &mut disk, &mut random), Ok(true));
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Ok(Some(a)));
    assert_eq!(ring.kernel_recorded::<Ours>(b'b', &BOUND, &mut disk), Ok(Some(b)));
    // A new kernel in B, come up: A's record kept.
    let b2 = <Ours as Suite>::sha256(b"kernel B, updated");
    assert_eq!(ring.record_kernel::<Ours>(b'b', &b2, &BOUND, &mut disk, &mut random), Ok(true));
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Ok(Some(a)));
    assert_eq!(ring.kernel_recorded::<Ours>(b'b', &BOUND, &mut disk), Ok(Some(b2)));
    // Slots are a and b; a zero hash is no kernel's.
    assert_eq!(ring.kernel_recorded::<Ours>(b'c', &BOUND, &mut disk), Err(Error::BadName));
    assert_eq!(ring.record_kernel::<Ours>(b'c', &a, &BOUND, &mut disk, &mut random), Err(Error::BadName));
    assert_eq!(ring.record_kernel::<Ours>(b'a', &[0; 32], &BOUND, &mut disk, &mut random), Err(Error::Length));
    // Nothing in the file reads as either hash: sealed, not merely kept.
    let file = disk.files[KERNELS_FILE].clone();
    assert!(!file.windows(32).any(|w| w == a || w == b2));
    // Read again after a lock and an unlock: the same.
    ring.lock();
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Err(Error::Locked));
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(ring.kernel_recorded::<Ours>(b'b', &BOUND, &mut disk), Ok(Some(b2)));
    // A byte changed: damaged, and a record written over it starts anew.
    let mut changed = file.clone();
    changed[20] ^= 1;
    disk.files.insert(KERNELS_FILE.to_string(), changed);
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Err(Error::Damaged));
    assert_eq!(ring.record_kernel::<Ours>(b'b', &b2, &BOUND, &mut disk, &mut random), Ok(true));
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Ok(None));
    assert_eq!(ring.kernel_recorded::<Ours>(b'b', &BOUND, &mut disk), Ok(Some(b2)));
    // Cut short, or another file's magic: damaged.
    disk.files.insert(KERNELS_FILE.to_string(), file[..file.len() - 1].to_vec());
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Err(Error::Damaged));
    let mut magic = file.clone();
    magic[0] = b'X';
    disk.files.insert(KERNELS_FILE.to_string(), magic);
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Err(Error::Damaged));
    // Another ring's record (another master key) opens nothing here.
    let mut other_disk = Disk::default();
    let mut other = Ring::new();
    other.unlock::<Ours>(b"other", &mut other_disk, &mut random).unwrap();
    other.record_kernel::<Ours>(b'a', &a, &BOUND, &mut other_disk, &mut random).unwrap();
    disk.files.insert(KERNELS_FILE.to_string(), other_disk.files[KERNELS_FILE].clone());
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Err(Error::Damaged));
    // Nor does a kept key's file, sealed under the same master key.
    let mut key_file = disk.files["var/keys/disk.key"].clone();
    key_file[..8].copy_from_slice(b"TAAJKRN2");
    disk.files.insert(KERNELS_FILE.to_string(), key_file);
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Err(Error::Damaged));
    // Second review: bound to the epoch and the volume - a record from
    // before the epoch moved, or from another volume, opens as none;
    // carried to the new epoch, it opens there and no longer at the old.
    ring.record_kernel::<Ours>(b'a', &a, &BOUND, &mut disk, &mut random).unwrap();
    let later = KernelsBound { epoch: BOUND.epoch + 1, ..BOUND };
    let elsewhere = KernelsBound { volume: [9; VOLUME_ID], ..BOUND };
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &later, &mut disk), Err(Error::Damaged));
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &elsewhere, &mut disk), Err(Error::Damaged));
    assert_eq!(ring.rebind_kernels::<Ours>(&BOUND, &later, &mut disk, &mut random), Ok(true));
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &later, &mut disk), Ok(Some(a)));
    assert_eq!(ring.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Err(Error::Damaged), "the old epoch's record is gone");
    // Carried from an epoch it was not sealed for: removed, not kept.
    assert_eq!(ring.rebind_kernels::<Ours>(&BOUND, &later, &mut disk, &mut random), Ok(false));
    assert!(!disk.files.contains_key(KERNELS_FILE));
    assert_eq!(ring.rebind_kernels::<Ours>(&BOUND, &later, &mut disk, &mut random), Ok(false), "none: nothing to carry");
    assert_eq!(ring.rebind_kernels::<Ours>(&later, &later, &mut disk, &mut random), Ok(true), "the same binding: nothing to do");
    // Locked: refused, and the record neither carried nor removed - it
    // opens nobody's way now, but it may be the ring's.
    ring.record_kernel::<Ours>(b'a', &a, &BOUND, &mut disk, &mut random).unwrap();
    let record = disk.files[KERNELS_FILE].clone();
    assert_eq!(Ring::new().rebind_kernels::<Ours>(&BOUND, &later, &mut disk, &mut random), Err(Error::Locked));
    assert_eq!(disk.files[KERNELS_FILE], record);
    drop(kept);
    // A user's ring keeps none.
    let mut user = Ring::of_user(1000);
    user.unlock::<Ours>(b"user", &mut disk, &mut random).unwrap();
    assert_eq!(user.record_kernel::<Ours>(b'a', &a, &BOUND, &mut disk, &mut random), Err(Error::WrongKind));
    assert_eq!(user.kernel_recorded::<Ours>(b'a', &BOUND, &mut disk), Err(Error::WrongKind));
}

#[test]
fn the_copies_are_settled_by_sealing_anew_and_only_while_unlocked() {
    // j102-kernel-1, second review: the first copy unsealed at this
    // start, nothing for the next start, nothing owed - nothing to end.
    assert_eq!(settle(true, false, false, true), Settle::Nothing);
    assert_eq!(settle(true, false, false, false), Settle::Nothing);
    // Anything else ends by sealing anew - a file removed ends nothing if
    // it was copied - which needs the ring.
    for (first, next, owed) in [(false, false, false), (false, true, false), (true, true, false), (true, false, true), (false, true, true)] {
        assert_eq!(settle(first, next, owed, true), Settle::Reseal, "{first} {next} {owed}");
    }
    // Locked: owed. The next start's file goes now only if the first
    // copy unseals at this start - else it may be the only one that
    // unlocks this kernel.
    assert_eq!(settle(true, true, false, false), Settle::Wait { forget_next: true });
    assert_eq!(settle(false, true, false, false), Settle::Wait { forget_next: false });
    assert_eq!(settle(false, false, false, false), Settle::Wait { forget_next: false });
    assert_eq!(settle(true, false, true, false), Settle::Wait { forget_next: false });
}

/// The TPM epoch the ring's file records (j102-kernel-1, third review):
/// none at first, read while locked, written by `record_epoch` - only
/// while unlocked, for the system ring alone - and covered by the ring's
/// check: changed in the file, the TPM's copy is FORGED. A version 2 ring
/// becomes version 3 at the record; a version 1 one has no room; a new
/// passphrase keeps what was recorded.
#[test]
fn the_rings_file_records_the_tpms_epoch_under_its_check() {
    let mut disk = Disk::default();
    let mut random = Counter(1201);
    let mut ring = Ring::new();
    assert_eq!(ring.recorded_epoch(&mut disk), Ok(0), "no file: nothing recorded");
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(ring.recorded_epoch(&mut disk), Ok(0));
    ring.keep_tpm_copy::<Ours>(&key(0x41), &[0x3C; 300], &mut disk, &mut random).unwrap();
    let copy = ring.tpm_copy(&mut disk).unwrap().unwrap();
    assert_eq!(Ring::new().record_epoch::<Ours>(7, &mut disk, &mut random), Err(Error::Locked));
    ring.record_epoch::<Ours>(7, &mut disk, &mut random).unwrap();
    assert_eq!(disk.files[RING_FILE].len(), RING3_LENGTH);
    assert_eq!(Ring::new().recorded_epoch(&mut disk), Ok(7), "read while locked");
    Ring::new().unlock_by_tpm::<Ours>(&key(0x41), &copy, &mut disk).unwrap();
    Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(ring.recorded_epoch(&mut disk), Ok(7), "a passphrase unlock keeps it");
    // The same epoch again: nothing written.
    let before = disk.files[RING_FILE].clone();
    ring.record_epoch::<Ours>(7, &mut disk, &mut random).unwrap();
    assert_eq!(disk.files[RING_FILE], before);
    ring.record_epoch::<Ours>(9, &mut disk, &mut random).unwrap();
    assert_eq!(ring.recorded_epoch(&mut disk), Ok(9));
    // Lowered in the file (to let copies from before the counter back):
    // the check no longer opens, the copy is refused.
    let good = disk.files[RING_FILE].clone();
    let mut lowered = good.clone();
    let at = lowered.len() - 16;
    lowered[at..at + 8].copy_from_slice(&0u64.to_be_bytes());
    disk.files.insert(RING_FILE.to_string(), lowered);
    assert_eq!(Ring::new().recorded_epoch(&mut disk), Ok(0));
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x41), &copy, &mut disk), Err(Error::Forged));
    // Raised in the file, then a new passphrase: what the check does not
    // cover is not believed - UNKNOWN is written (fifth review: not 0),
    // not the changed value.
    let mut raised = good.clone();
    raised[at..at + 8].copy_from_slice(&99u64.to_be_bytes());
    disk.files.insert(RING_FILE.to_string(), raised);
    ring.rewrap::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(ring.recorded_epoch(&mut disk), Ok(UNKNOWN));
    disk.files.insert(RING_FILE.to_string(), good);
    // A new passphrase keeps it; the old one goes.
    ring.rewrap::<Ours>(b"new pass", &mut disk, &mut random).unwrap();
    assert_eq!(ring.recorded_epoch(&mut disk), Ok(9));
    Ring::new().unlock_by_tpm::<Ours>(&key(0x41), &copy, &mut disk).unwrap();
    // A version 2 ring: version 3 at the record.
    as_version_2(&mut disk);
    assert_eq!(ring.recorded_epoch(&mut disk), Ok(0));
    ring.record_epoch::<Ours>(11, &mut disk, &mut random).unwrap();
    assert_eq!((disk.files[RING_FILE][8], ring.recorded_epoch(&mut disk)), (3, Ok(11)));
    Ring::new().unlock_by_tpm::<Ours>(&key(0x41), &copy, &mut disk).unwrap();
    // A user's ring keeps no TPM copy, so records nothing.
    let mut user = Ring::of_user(1000);
    user.unlock::<Ours>(b"theirs", &mut disk, &mut random).unwrap();
    assert_eq!(user.record_epoch::<Ours>(3, &mut disk, &mut random), Err(Error::WrongKind));
    // A version 1 ring: no room.
    let mut old = Disk::default();
    version_1_ring(b"old pass", &mut old, &mut random);
    let mut v1 = Ring::new();
    v1.unlock::<Ours>(b"old pass", &mut old, &mut random).unwrap();
    assert_eq!(v1.recorded_epoch(&mut old), Ok(0));
    assert_eq!(v1.record_epoch::<Ours>(3, &mut old, &mut random), Err(Error::WrongKind));
    // None: it can never record one (and nothing of a seal's safety rests
    // on it: keyring::seal_steps).
    assert_eq!(v1.checked_epochs::<Ours>(&mut old), Ok(Epochs::default()));
}

/// Whether the TPM's counter stands where the ring recorded it (third
/// review): nothing recorded, any counter or none; recorded, at it or
/// above only.
#[test]
fn a_counter_gone_or_below_the_recorded_epoch_does_not_stand() {
    assert!(counter_stands(0, None));
    assert!(counter_stands(0, Some(0)));
    assert!(counter_stands(0, Some(5)));
    assert!(!counter_stands(5, None), "undefined by something else");
    assert!(!counter_stands(5, Some(4)), "below: reset");
    assert!(!counter_stands(5, Some(0)));
    assert!(counter_stands(5, Some(5)));
    assert!(counter_stands(5, Some(6)));
    assert!(!counter_stands(u64::MAX - 1, Some(u64::MAX - 2)));
    // Unknown (fifth review): only with the counter there.
    assert!(!counter_stands(UNKNOWN, None), "unknown: not taken as never");
    assert!(counter_stands(UNKNOWN, Some(0)));
    assert!(counter_stands(UNKNOWN, Some(9)));
}

/// The copies staged by a seal (third review): beside the copies in
/// place, which stay until promoted; promoting renames each over its
/// file, dropping removes them, forgetting the TPM's copy removes them
/// too; a stage with no next copy removes a next copy staged before.
#[test]
fn staged_copies_take_the_old_ones_place_only_when_promoted() {
    let mut disk = Disk::default();
    let mut random = Counter(1301);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(ring.promote_staged(&mut disk), Ok(false), "nothing staged");
    assert_eq!(ring.drop_staged(&mut disk), Ok(false));
    ring.keep_tpm_copy::<Ours>(&key(0x51), &[0x51; 300], &mut disk, &mut random).unwrap();
    ring.keep_tpm_next::<Ours>(&key(0x52), &[0x52; 300], &mut disk, &mut random).unwrap();
    let (old, old_next) = (disk.files[TPM_FILE].clone(), disk.files[TPM_NEXT_FILE].clone());
    ring.stage_tpm_copies::<Ours>((&key(0x53), &[0x53; 300]), Some((&key(0x54), &[0x54; 300])), &mut disk, &mut random).unwrap();
    assert_eq!((&disk.files[TPM_FILE], &disk.files[TPM_NEXT_FILE]), (&old, &old_next), "the copies in place stay");
    assert_eq!(Ring::new().tpm_staged(&mut disk).unwrap().unwrap().sealed, vec![0x53; 300], "read while locked");
    let locked = Ring::new();
    assert_eq!(locked.stage_tpm_copies::<Ours>((&key(1), &[1; 300]), None, &mut disk, &mut random), Err(Error::Locked));
    assert_eq!(locked.promote_staged(&mut disk), Ok(true), "promoted while locked: only renames");
    assert!(!disk.files.contains_key(TPM_STAGED_FILE) && !disk.files.contains_key(TPM_NEXT_STAGED_FILE));
    assert_eq!(ring.tpm_copy(&mut disk).unwrap().unwrap().sealed, vec![0x53; 300]);
    assert_eq!(ring.tpm_next(&mut disk).unwrap().unwrap().sealed, vec![0x54; 300]);
    let first = ring.tpm_copy(&mut disk).unwrap().unwrap();
    Ring::new().unlock_by_tpm::<Ours>(&key(0x53), &first, &mut disk).unwrap();
    // A next copy staged, then a stage of the first alone: the stale next
    // staged copy goes, and promoting leaves the next file in place.
    ring.stage_tpm_copies::<Ours>((&key(0x55), &[0x55; 300]), Some((&key(0x56), &[0x56; 300])), &mut disk, &mut random).unwrap();
    ring.stage_tpm_copies::<Ours>((&key(0x57), &[0x57; 300]), None, &mut disk, &mut random).unwrap();
    assert!(!disk.files.contains_key(TPM_NEXT_STAGED_FILE));
    ring.promote_staged(&mut disk).unwrap();
    assert_eq!(ring.tpm_copy(&mut disk).unwrap().unwrap().sealed, vec![0x57; 300]);
    assert_eq!(ring.tpm_next(&mut disk).unwrap().unwrap().sealed, vec![0x54; 300]);
    // A crash between the renames: the next one renamed, the first still
    // staged - promoting again finishes it; a next copy staged alone is
    // what tpm_staged reads.
    ring.stage_tpm_copies::<Ours>((&key(0x58), &[0x58; 300]), Some((&key(0x59), &[0x59; 300])), &mut disk, &mut random).unwrap();
    disk.rename(TPM_NEXT_STAGED_FILE, TPM_NEXT_FILE).unwrap();
    assert_eq!(ring.tpm_staged(&mut disk).unwrap().unwrap().sealed, vec![0x58; 300]);
    ring.promote_staged(&mut disk).unwrap();
    assert_eq!(ring.tpm_copy(&mut disk).unwrap().unwrap().sealed, vec![0x58; 300]);
    assert_eq!(ring.tpm_next(&mut disk).unwrap().unwrap().sealed, vec![0x59; 300]);
    let mut lone = Disk::default();
    let mut other = Ring::new();
    other.unlock::<Ours>(b"pass", &mut lone, &mut random).unwrap();
    other.stage_tpm_copies::<Ours>((&key(0x5A), &[0x5A; 300]), Some((&key(0x5B), &[0x5B; 300])), &mut lone, &mut random).unwrap();
    lone.files.remove(TPM_STAGED_FILE);
    assert_eq!(other.tpm_staged(&mut lone).unwrap().unwrap().sealed, vec![0x5B; 300]);
    // Dropped: the copies in place stay.
    ring.stage_tpm_copies::<Ours>((&key(0x5C), &[0x5C; 300]), Some((&key(0x5D), &[0x5D; 300])), &mut disk, &mut random).unwrap();
    assert_eq!(ring.drop_staged(&mut disk), Ok(true));
    assert!(!disk.files.contains_key(TPM_STAGED_FILE) && !disk.files.contains_key(TPM_NEXT_STAGED_FILE));
    assert_eq!(ring.tpm_copy(&mut disk).unwrap().unwrap().sealed, vec![0x58; 300]);
    assert_eq!(ring.tpm_staged(&mut disk), Ok(None));
    // Forgetting the TPM's copy forgets what is staged too.
    ring.stage_tpm_copies::<Ours>((&key(0x5E), &[0x5E; 300]), None, &mut disk, &mut random).unwrap();
    assert_eq!(ring.forget_tpm_copy(&mut disk), Ok(true));
    assert!(!disk.files.contains_key(TPM_STAGED_FILE) && !disk.files.contains_key(TPM_FILE) && !disk.files.contains_key(TPM_NEXT_FILE));
    // Only staged (the first seal cut off after its increment): forgotten.
    ring.stage_tpm_copies::<Ours>((&key(0x5F), &[0x5F; 300]), None, &mut disk, &mut random).unwrap();
    assert_eq!(ring.forget_tpm_copy(&mut disk), Ok(true));
    assert!(!disk.files.contains_key(TPM_STAGED_FILE));
    // A user's ring: none of it.
    let user = Ring::of_user(1000);
    assert_eq!(user.tpm_staged(&mut disk), Ok(None));
    assert_eq!(user.promote_staged(&mut disk), Err(Error::WrongKind));
    assert_eq!(user.drop_staged(&mut disk), Err(Error::WrongKind));
}

/// The counter's value recorded under the ring's check (third review),
/// in the 16-byte form whose second 8 bytes are written as zeros and never
/// read (eighth review: the fourth to seventh reviews' highest epoch
/// sealed for, a file of theirs still opening); kept by a new passphrase,
/// and not believed where the check does not open.
#[test]
fn the_recorded_epoch_is_under_the_check_and_its_second_word_is_not_read() {
    let mut disk = Disk::default();
    let mut random = Counter(1401);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.keep_tpm_copy::<Ours>(&key(0x61), &[0x3C; 300], &mut disk, &mut random).unwrap();
    let copy = ring.tpm_copy(&mut disk).unwrap().unwrap();
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs::default()));
    assert_eq!(Ring::new().record_epoch::<Ours>(7, &mut disk, &mut random), Err(Error::Locked));
    ring.record_epoch::<Ours>(7, &mut disk, &mut random).unwrap();
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs { moved: 7 }));
    let file = disk.files[RING_FILE].clone();
    assert_eq!(file.len(), RING3_LENGTH);
    assert_eq!(&file[file.len() - 8..], &[0; 8], "the second word written as zeros");
    Ring::new().unlock_by_tpm::<Ours>(&key(0x61), &copy, &mut disk).unwrap();
    // A file of de90148e6's (the seventh review): its second word,
    // under its check, opens and is not read.
    let master = ring.master().unwrap();
    let mut words = [0u8; 16];
    words[..8].copy_from_slice(&9u64.to_be_bytes());
    words[8..].copy_from_slice(&74u64.to_be_bytes());
    let check = seal::<Ours>(master, &[MASTER_CHECK_AAD, DIRECTORY.as_bytes(), &words].concat(), MASTER_CHECK_TEXT, &mut random).unwrap();
    let seventh: Vec<u8> = file[..HEADER_LENGTH + WRAPPED_LENGTH].iter().chain(check.iter()).chain(words.iter()).copied().collect();
    disk.files.insert(RING_FILE.to_string(), seventh);
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs { moved: 9 }));
    Ring::new().unlock_by_tpm::<Ours>(&key(0x61), &copy, &mut disk).unwrap();
    ring.rewrap::<Ours>(b"new", &mut disk, &mut random).unwrap();
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs { moved: 9 }), "a new passphrase keeps it");
    let file = disk.files[RING_FILE].clone();
    assert_eq!(&file[file.len() - 8..], &[0; 8]);
    // The second word changed: under the check, so the check does not
    // open, the copy is FORGED, and the epoch is not believed.
    let mut changed = file.clone();
    let at = changed.len() - 1;
    changed[at] = 1;
    disk.files.insert(RING_FILE.to_string(), changed);
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x61), &copy, &mut disk), Err(Error::Forged));
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs::UNKNOWN));
    // The passphrase unlock writes a new check over UNKNOWN, not what the
    // old check did not cover.
    let mut again = Ring::new();
    again.unlock::<Ours>(b"new", &mut disk, &mut random).unwrap();
    assert_eq!(again.checked_epochs::<Ours>(&mut disk), Ok(Epochs::UNKNOWN));
    // Recorded with the check not opening: written as given.
    let mut changed = disk.files[RING_FILE].clone();
    let at = changed.len() - 16;
    changed[at..at + 8].copy_from_slice(&77u64.to_be_bytes());
    disk.files.insert(RING_FILE.to_string(), changed);
    ring.record_epoch::<Ours>(3, &mut disk, &mut random).unwrap();
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs { moved: 3 }));
    // A new passphrase over a file that does not read: UNKNOWN, not none.
    disk.files.insert(RING_FILE.to_string(), vec![1, 2, 3]);
    ring.rewrap::<Ours>(b"after", &mut disk, &mut random).unwrap();
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs::UNKNOWN));
    // Nor over a file gone.
    disk.files.remove(RING_FILE);
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs::UNKNOWN));
    ring.rewrap::<Ours>(b"again", &mut disk, &mut random).unwrap();
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs::UNKNOWN));
}

/// Fifth review: a version 3 file cut down to version 2 (the version is
/// in no additional data, and a kept key still opens it) says "never
/// moved", and a copy sealed with an epoch beside it is refused; the
/// third review's 8-byte form still opens, its epoch unknown, and is
/// written in the 16-byte form at the next record.
#[test]
fn a_ring_cut_down_to_version_2_or_in_the_old_form_tells_no_epochs() {
    let mut disk = Disk::default();
    let mut random = Counter(1601);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    ring.make_kept::<Ours>("disk", Kind::Seal, &mut disk, &mut random).unwrap();
    let mut with_epoch = b"TPME".to_vec();
    with_epoch.extend_from_slice(&[0x3C; 296]);
    ring.keep_tpm_copy::<Ours>(&key(0x81), &with_epoch, &mut disk, &mut random).unwrap();
    ring.keep_tpm_next::<Ours>(&key(0x82), &[0x3C; 300], &mut disk, &mut random).unwrap();
    let (copy, legacy) = (ring.tpm_copy(&mut disk).unwrap().unwrap(), ring.tpm_next(&mut disk).unwrap().unwrap());
    ring.record_epoch::<Ours>(8, &mut disk, &mut random).unwrap();
    Ring::new().unlock_by_tpm::<Ours>(&key(0x81), &copy, &mut disk).unwrap();
    let whole = disk.files[RING_FILE].clone();
    // Cut down to version 2.
    as_version_2(&mut disk);
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x81), &copy, &mut disk), Err(Error::Forged), "a copy with an epoch beside a version 2 file");
    Ring::new().unlock_by_tpm::<Ours>(&key(0x82), &legacy, &mut disk).unwrap();
    assert_eq!(Ring::new().recorded_epoch(&mut disk), Ok(0));
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs::default()));
    // The passphrase gives it a check again - over the epoch unknown, not
    // none (sixth review: so a copy with no epoch is tried only with the
    // counter there).
    Ring::new().unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(disk.files[RING_FILE][8], 3);
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs::UNKNOWN));
    assert_eq!(Ring::new().recorded_epoch(&mut disk), Ok(UNKNOWN));
    assert!(!counter_stands(UNKNOWN, None), "a copy with no epoch, the counter undefined");
    // The third review's form: the check over an 8-byte epoch.
    let master = ring.master().unwrap();
    let check = seal::<Ours>(master, &[MASTER_CHECK_AAD, DIRECTORY.as_bytes(), &8u64.to_be_bytes()].concat(), MASTER_CHECK_TEXT, &mut random).unwrap();
    let mut old = whole[..HEADER_LENGTH + WRAPPED_LENGTH].to_vec();
    old.extend_from_slice(&check);
    old.extend_from_slice(&8u64.to_be_bytes());
    assert_eq!(old.len(), RING3_OLD_LENGTH);
    disk.files.insert(RING_FILE.to_string(), old.clone());
    assert_eq!(Ring::new().recorded_epoch(&mut disk), Ok(UNKNOWN));
    Ring::new().unlock_by_tpm::<Ours>(&key(0x81), &copy, &mut disk).unwrap();
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs::UNKNOWN));
    // Its 8 bytes changed: the check does not open.
    let mut changed = old;
    let at = changed.len() - 1;
    changed[at] ^= 1;
    disk.files.insert(RING_FILE.to_string(), changed);
    assert_eq!(Ring::new().unlock_by_tpm::<Ours>(&key(0x81), &copy, &mut disk), Err(Error::Forged));
    disk.files.insert(RING_FILE.to_string(), whole[..HEADER_LENGTH + WRAPPED_LENGTH].iter().chain(check.iter()).chain(8u64.to_be_bytes().iter()).copied().collect());
    ring.record_epoch::<Ours>(10, &mut disk, &mut random).unwrap();
    assert_eq!(disk.files[RING_FILE].len(), RING3_LENGTH);
    assert_eq!(ring.checked_epochs::<Ours>(&mut disk), Ok(Epochs { moved: 10 }));
    Ring::new().unlock_by_tpm::<Ours>(&key(0x81), &copy, &mut disk).unwrap();
}

/// The seal's steps (eighth review): the counter moved on once before
/// anything is sealed, the copies for one above that.
#[test]
fn a_seal_moves_the_counter_on_before_it_seals_for_the_value_above() {
    assert_eq!(seal_steps(0), Some(SealSteps { first: 1, epoch: 2 }));
    assert_eq!(seal_steps(4), Some(SealSteps { first: 5, epoch: 6 }));
    // The counter's end.
    assert_eq!(seal_steps(u64::MAX - 2), Some(SealSteps { first: u64::MAX - 1, epoch: u64::MAX }));
    assert_eq!(seal_steps(u64::MAX - 1), None);
    assert_eq!(seal_steps(u64::MAX), None);
    // TpmForget (ninth review): two on, past a copy one above the counter.
    assert_eq!(forget_target(4), Some(6));
    assert_eq!(forget_target(u64::MAX - 2), Some(u64::MAX));
    assert_eq!(forget_target(u64::MAX - 1), None);
}

/// TpmForget's answer (tpm-forget-2): a counter not moved is never OK or
/// NO_SUCH, so `keyring tpm forget` cannot say the copy is gone when a
/// copy kept elsewhere still unseals; every answer reads back as given.
#[test]
fn tpm_forget_answers_whether_the_counter_moved() {
    let forgot = |removed, counter| Forgot { removed, counter };
    let not_moved = || CounterEnd::NotMoved(String::from("the TPM refused"));
    // The answer, its status and data, and whether `keyring tpm forget`
    // exits 0.
    let cases: [(Forgot, u8, &[u8], bool); 6] = [
        (forgot(true, CounterEnd::Moved), 0, b"moved", true),
        (forgot(true, CounterEnd::Uncounted), 0, b"uncounted", true),
        (forgot(false, CounterEnd::Moved), 7, b"moved", true),
        (forgot(false, CounterEnd::Uncounted), 7, b"uncounted", false),
        (forgot(true, not_moved()), NOT_MOVED, b"removed the TPM refused", false),
        (forgot(false, not_moved()), NOT_MOVED, b"none the TPM refused", false),
    ];
    for (forgot, status, data, done) in cases {
        assert_eq!(forgot.answer(), (status, data.to_vec()), "{forgot:?}");
        assert_eq!(Forgot::read(status, data), Some(forgot.clone()));
        assert_eq!(forgot.ended(), status != NOT_MOVED, "{forgot:?}");
        assert_eq!(forgot.done(), done, "{forgot:?}");
    }
    assert_eq!(NOT_MOVED, 15);
    // Not TpmForget's answers: a ring's NO_SUCH (no data), another status,
    // data that is not one of its words.
    assert_eq!(Forgot::read(7, b""), None);
    assert_eq!(Forgot::read(0, b""), None);
    assert_eq!(Forgot::read(6, b"moved"), None);
    assert_eq!(Forgot::read(0, b"moved "), None);
    assert_eq!(Forgot::read(NOT_MOVED, b"moved"), None);
    assert_eq!(Forgot::read(NOT_MOVED, b"removed"), None);
    assert_eq!(Forgot::read(NOT_MOVED, b"none \xff"), None);
    assert_eq!(Forgot::read(NOT_MOVED, b"none "), Some(forgot(false, CounterEnd::NotMoved(String::new()))));
    // tpmd silent (review): no TPM only if the start's probe was never
    // answered; tpmd silent or restarting after it answered is a counter
    // not moved - exit 1, never "uncounted" and exit 0.
    let why = || String::from("no answer from tpmd");
    assert_eq!(CounterEnd::on_silence(true, why()), CounterEnd::Uncounted);
    assert_eq!(CounterEnd::on_silence(false, why()), CounterEnd::NotMoved(why()));
    assert!(!forgot(true, CounterEnd::on_silence(false, why())).done());
    assert!(!forgot(false, CounterEnd::on_silence(false, why())).done());
}

/// The model (seventh and eighth reviews): the TPM's counter, the ring's
/// file and every copy ever written, kept by an attacker who may also make
/// the file stop telling (its check broken; the passphrase then writes a
/// new one over UNKNOWN), put back any file keyd ever wrote (its check
/// opens: nothing in it is fresh), put a kept copy back as the staged one,
/// or have something else increment the counter; a version 1 ring, whose
/// file records nothing (the seal goes on); a failure injected at every
/// step of every seal - each increment, happening or not, the TPM's seal,
/// the file's write, the staging - and of the start's roll forward; every
/// sequence of up to DEPTH operations. After any seal completes, no copy
/// but its own unseals; a seal with nothing failing always completes; and
/// no move needs more increments than keyd makes (no lockout: at worst
/// the passphrase once, where a fault ended the copies in place).
mod model {
    use super::*;
    use alloc::collections::BTreeSet;
    use alloc::format;
    use alloc::string::String;

    /// The seventh review's reach, scaled down so that every failure point
    /// is tried.
    const REACH: u64 = 3;
    /// Operations in a sequence.
    const DEPTH: usize = 7;

    #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct World {
        counter: u64,
        /// The highest epoch sealed for, as the file tells it (the seventh
        /// review's rule reads it; UNKNOWN where it does not tell).
        sealed: u64,
        /// A version 1 ring: its file records nothing, and reads 0.
        v1: bool,
        /// Every value of `sealed` a genuine file ever said (sorted): the
        /// attacker can put any of them back.
        written: Vec<u64>,
        /// The epoch of the copies staged (written, not yet in place).
        staged: Option<u64>,
        /// Every copy ever written that the counter has not passed (those
        /// never unseal again), in place or staged: the attacker keeps them
        /// all. Sorted.
        copies: Vec<u64>,
        /// The epoch of the copies in place.
        in_place: Option<u64>,
        /// keyd's `first_unseals`: that the copies in place unseal, so
        /// settling seals nothing.
        believed: bool,
    }

    fn insert(list: &mut Vec<u64>, value: u64) {
        if let Err(at) = list.binary_search(&value) {
            list.insert(at, value);
        }
    }

    impl World {
        fn new(counter: u64, sealed: u64, v1: bool, copies: &[u64]) -> World {
            World { counter, sealed, v1, written: alloc::vec![sealed], staged: None, copies: copies.to_vec(), in_place: copies.last().copied(), believed: !copies.is_empty() }
        }
        fn forget_passed(&mut self) {
            let counter = self.counter;
            self.copies.retain(|&copy| copy >= counter);
        }
    }

    /// Where a seal fails: an increment of the first move or of the move
    /// to the epoch (the n-th, happening or not), the TPM's seal, the
    /// file's write, or the staging (its files written, then the write
    /// reported failed).
    #[derive(Clone, Copy, Debug)]
    enum Fail {
        None,
        First(u64, bool),
        Seal,
        Record,
        Stage,
        Move(u64, bool),
    }

    #[derive(Clone, Copy, Debug)]
    enum Op {
        Seal(Fail),
        /// The file made to stop telling.
        Unknown,
        /// A file keyd wrote before put back (its `written[n]`).
        Rollback(usize),
        /// A copy the attacker kept put back as the staged one.
        Restage(usize),
        /// Something else increments the counter.
        Bump,
        /// TpmForget: the copies removed and the counter moved on.
        Forget,
        /// A start's roll forward of staged copies, cut at this increment
        /// (happening or not), or not cut.
        Start(Option<(u64, bool)>),
    }

    struct Rule {
        /// (counter, sealed as the file tells it) -> (first move, epoch).
        plan: fn(u64, u64) -> Option<(Option<u64>, u64)>,
        /// Whether the seal writes its epoch to the file first.
        records: bool,
        /// The most increments one move makes, and the most a staged copy
        /// may be rolled forward by.
        moves: u64,
        /// Where TpmForget moves the counter from its value.
        forget: fn(u64) -> u64,
        /// Whether `first_unseals` is cleared before the seal's first
        /// increment (the ninth review), or only when it completes.
        clears: bool,
    }

    fn eighth(counter: u64, _sealed: u64) -> Option<(Option<u64>, u64)> {
        seal_steps(counter).map(|steps| (Some(steps.first), steps.epoch))
    }

    /// de90148e6's `seal_plan_within`, at REACH.
    fn seventh(counter: u64, sealed: u64) -> Option<(Option<u64>, u64)> {
        if sealed <= counter {
            return Some((None, counter.checked_add(1)?));
        }
        if sealed != UNKNOWN && sealed - counter < REACH {
            return Some((None, sealed + 1));
        }
        let first = if sealed != UNKNOWN && sealed - counter == REACH { sealed } else { counter.checked_add(REACH)? };
        Some((Some(first), first.checked_add(1)?))
    }

    fn forget_ours(counter: u64) -> u64 {
        forget_target(counter).expect("not at the counter's end")
    }
    fn forget_one(counter: u64) -> u64 {
        counter + 1
    }
    const OURS: Rule = Rule { plan: eighth, records: false, moves: 1, forget: forget_ours, clears: true };
    const SEVENTH: Rule = Rule { plan: seventh, records: true, moves: REACH, forget: forget_one, clears: false };
    /// d5fb7fdc0's keyd, before the ninth review: TpmForget one step on,
    /// and `first_unseals` kept through a seal failing past its first
    /// increment.
    const EIGHTH_COMMIT: Rule = Rule { plan: eighth, records: false, moves: 1, forget: forget_one, clears: false };
    const FORGET_ONE: Rule = Rule { forget: forget_one, ..OURS };
    const KEEPS_BELIEF: Rule = Rule { clears: false, ..OURS };

    /// Increments toward `target`, at most `cap`, cut at the `fail`-th:
    /// Ok(true) when there, Ok(false) when cut, Err when the cap would be
    /// passed (keyd refuses: a lockout).
    fn increment(world: &mut World, target: u64, cap: u64, fail: Option<(u64, bool)>) -> Result<bool, String> {
        if target > world.counter && target - world.counter > cap {
            return Err(format!("a move of {} increments, past keyd's {cap}", target - world.counter));
        }
        let mut n = 0;
        while world.counter < target {
            if let Some((at, happened)) = fail {
                if n == at {
                    if happened {
                        world.counter += 1;
                    }
                    return Ok(false);
                }
            }
            world.counter += 1;
            n += 1;
        }
        Ok(true)
    }

    /// One seal as keyd's `seal_copies` makes it. Ok(whether it
    /// completed); Err: a lockout, or a completed seal after which an
    /// older copy still unseals.
    fn seal(world: &mut World, rule: &Rule, fail: Fail) -> Result<bool, String> {
        let before = world.clone();
        let told = if world.v1 { 0 } else { world.sealed };
        let (first, epoch) = (rule.plan)(world.counter, told).ok_or_else(|| format!("no plan from {before:?}"))?;
        if let Some(first) = first {
            let cut = match fail {
                Fail::First(at, happened) => Some((at, happened)),
                _ => None,
            };
            // keyd clears its belief before it asks for the increment
            // (ninth review: an increment whose answer is lost happened).
            if rule.clears {
                world.believed = false;
            }
            let there = increment(world, first, rule.moves, cut)?;
            world.forget_passed();
            if !there || world.counter != first {
                return Ok(false);
            }
        }
        if let Fail::Seal = fail {
            return Ok(false);
        }
        if rule.records {
            // A version 1 file cannot record it: keyd seals all the same.
            if !world.v1 {
                if let Fail::Record = fail {
                    return Ok(false);
                }
                world.sealed = epoch;
                insert(&mut world.written, epoch);
            }
        }
        // Staged: written, so kept, even if the write is then said failed.
        insert(&mut world.copies, epoch);
        world.staged = Some(epoch);
        if let Fail::Stage = fail {
            return Ok(false);
        }
        let cut = match fail {
            Fail::Move(at, happened) => Some((at, happened)),
            _ => None,
        };
        increment(world, epoch, rule.moves, cut)?;
        // keyd reads the counter: at the epoch the seal completed; past
        // it the staged copies go; below, they stay for the start.
        if world.counter != epoch {
            if world.counter > epoch {
                world.staged = None;
            }
            world.forget_passed();
            return Ok(false);
        }
        world.staged = None;
        if let Some(old) = before.copies.iter().find(|&&copy| copy >= epoch) {
            return Err(format!("a copy for {old} still unseals after the seal for {epoch}, from {before:?}"));
        }
        world.forget_passed();
        (world.in_place, world.believed) = (Some(epoch), true);
        Ok(true)
    }

    /// keyd's belief after a step of its own that moved the counter:
    /// `first_unseals` only while the copies in place do unseal (else KernelSettle and TpmForgetNext
    /// would seal nothing, and the next start ask for the passphrase).
    fn belief(world: &World) -> Result<(), String> {
        match (world.believed, world.in_place) {
            (true, Some(epoch)) if epoch >= world.counter => Ok(()),
            (true, _) => Err(format!("keyd believes the copies in place unseal, but the counter passed them: {world:?}")),
            (false, _) => Ok(()),
        }
    }

    /// TpmForget: every file removed, the counter moved `rule.forget` on;
    /// no copy kept anywhere may unseal after it.
    fn forget(world: &mut World, rule: &Rule) -> Result<(), String> {
        let before = world.clone();
        world.counter = (rule.forget)(world.counter);
        (world.staged, world.in_place, world.believed) = (None, None, false);
        world.forget_passed();
        match world.copies.first() {
            Some(copy) => Err(format!("a copy for {copy} still unseals after TpmForget, from {before:?}")),
            None => Ok(()),
        }
    }

    /// The start's roll forward (`staged_fate`, the rule's bound): the
    /// counter moved to the staged epoch, if within it, and the copies put
    /// in place - the cut-off seal completed, so no older copy may unseal
    /// after it; put in place at it (no seal completes there: copies of
    /// seals cut off since may still unseal, as before any start);
    /// dropped if passed or beyond.
    fn start(world: &mut World, rule: &Rule, cut: Option<(u64, bool)>) -> Result<(), String> {
        let Some(staged) = world.staged else { return Ok(()) };
        let before = world.clone();
        if staged > world.counter && staged - world.counter <= rule.moves {
            increment(world, staged, rule.moves, cut)?;
        }
        if world.counter == staged {
            world.staged = None;
            (world.in_place, world.believed) = (Some(staged), true);
            if let Some(old) = before.copies.iter().find(|&&copy| copy > staged && before.counter < staged) {
                return Err(format!("a copy for {old} still unseals after the roll forward to {staged}, from {before:?}"));
            }
        } else {
            if world.counter > staged || staged - world.counter > rule.moves {
                world.staged = None;
            }
            // The start tries the copies in place: keyd believes what it
            // finds.
            world.believed = world.in_place.is_some_and(|epoch| epoch >= world.counter);
        }
        world.forget_passed();
        Ok(())
    }

    fn ops() -> Vec<Op> {
        let mut ops = alloc::vec![Op::Unknown, Op::Bump, Op::Forget, Op::Start(None)];
        ops.extend((0..3).map(Op::Rollback));
        ops.extend((0..3).map(Op::Restage));
        let mut fails = alloc::vec![Fail::None, Fail::Seal, Fail::Record, Fail::Stage];
        for at in 0..REACH {
            for happened in [false, true] {
                fails.push(Fail::First(at, happened));
                fails.push(Fail::Move(at, happened));
                ops.push(Op::Start(Some((at, happened))));
            }
        }
        ops.extend(fails.into_iter().map(Op::Seal));
        ops
    }

    /// A violation in some sequence of up to `depth` operations from
    /// `world`, as (the sequence, what broke). `seen`: (world, depth)
    /// already searched.
    fn search(world: &World, rule: &Rule, depth: usize, trail: &mut Vec<Op>, seen: &mut BTreeSet<(World, usize)>) -> Option<(Vec<Op>, String)> {
        if !seen.insert((world.clone(), depth)) {
            return None;
        }
        // Nothing failing, a seal always completes, and only its own copy
        // unseals after it.
        let mut clean = world.clone();
        match seal(&mut clean, rule, Fail::None) {
            Ok(true) => {}
            Ok(false) => return Some((trail.clone(), format!("a seal with nothing failing did not complete, from {world:?}"))),
            Err(why) => return Some((trail.clone(), why)),
        }
        if depth == 0 {
            return None;
        }
        for op in ops() {
            let mut next = world.clone();
            match op {
                Op::Unknown if next.v1 => continue,
                Op::Unknown => next.sealed = UNKNOWN,
                Op::Rollback(n) => match next.written.get(n) {
                    Some(&sealed) if !next.v1 && sealed != next.sealed => next.sealed = sealed,
                    _ => continue,
                },
                Op::Bump => {
                    next.counter += 1;
                    next.forget_passed();
                }
                Op::Restage(n) => match next.copies.get(n) {
                    Some(&copy) => next.staged = Some(copy),
                    None => continue,
                },
                Op::Start(cut) => {
                    if let Err(why) = start(&mut next, rule, cut) {
                        trail.push(op);
                        return Some((trail.clone(), why));
                    }
                }
                Op::Forget => {
                    if let Err(why) = forget(&mut next, rule) {
                        trail.push(op);
                        return Some((trail.clone(), why));
                    }
                }
                Op::Seal(fail) => {
                    // keyd's belief checked where its own increment moved
                    // the counter (one from outside it cannot know of).
                    let from = next.counter;
                    if let Err(why) = seal(&mut next, rule, fail).and_then(|_| if next.counter > from { belief(&next) } else { Ok(()) }) {
                        trail.push(op);
                        return Some((trail.clone(), why));
                    }
                }
            }
            trail.push(op);
            if let Some(found) = search(&next, rule, depth - 1, trail, seen) {
                return Some(found);
            }
            trail.pop();
        }
        None
    }

    /// Where the search starts: a fresh counter, a seal behind it (its copy
    /// in place), the same with the file not telling, and both as version
    /// 1 rings.
    fn worlds() -> Vec<World> {
        alloc::vec![
            World::new(0, 0, false, &[]),
            World::new(5, 5, false, &[5]),
            World::new(5, UNKNOWN, false, &[5]),
            World::new(0, 0, true, &[]),
            World::new(5, 0, true, &[5]),
        ]
    }

    fn violation(rule: &Rule) -> Option<(Vec<Op>, String)> {
        let mut seen = BTreeSet::new();
        worlds().iter().find_map(|world| search(world, rule, DEPTH, &mut Vec::new(), &mut seen))
    }

    #[test]
    fn after_any_completed_seal_only_its_own_copies_unseal() {
        if let Some((trail, why)) = violation(&OURS) {
            panic!("{why}\nafter {trail:?}");
        }
    }

    /// The model finds what the ninth review found in d5fb7fdc0's keyd:
    /// TpmForget one step on leaves a copy staged by a seal cut between
    /// its increments unsealing; and `first_unseals` kept through a seal
    /// failing past its first increment believes ended copies unseal.
    #[test]
    fn the_eighth_reviews_forget_and_belief_fail_the_model() {
        let (trail, why) = violation(&FORGET_ONE).expect("a forget one step on passes the model");
        assert!(why.contains("after TpmForget"), "{why} after {trail:?}");
        let (trail, why) = violation(&KEEPS_BELIEF).expect("first_unseals kept passes the model");
        assert!(why.contains("keyd believes"), "{why} after {trail:?}");
        assert!(violation(&EIGHTH_COMMIT).is_some());
        // The review's own steps: a seal cut after its staging, then the
        // forget.
        let mut world = World::new(5, 5, false, &[5]);
        assert_eq!(seal(&mut world, &OURS, Fail::Stage), Ok(false));
        assert_eq!(world.copies, [7]);
        assert!(forget(&mut world.clone(), &FORGET_ONE).is_err_and(|why| why.contains("a copy for 7")));
        assert_eq!(forget(&mut world, &OURS), Ok(()));
        // A seal failing at the TPM after its first increment: keyd no
        // longer believes the ended copy in place.
        let mut world = World::new(5, 5, false, &[5]);
        assert_eq!(seal(&mut world, &OURS, Fail::Seal), Ok(false));
        assert_eq!((world.counter, world.believed), (6, false));
        let mut world = World::new(5, 5, false, &[5]);
        assert_eq!(seal(&mut world, &KEEPS_BELIEF, Fail::Seal), Ok(false));
        assert!(belief(&world).is_err());
    }

    /// The model finds what the eighth review found in the seventh
    /// review's rule (de90148e6): a genuine older file put back, and a copy
    /// kept from a cut-off seal unseals after the next one completes.
    #[test]
    fn the_seventh_reviews_rule_fails_the_model() {
        let (trail, why) = violation(&SEVENTH).expect("the seventh review's rule passes the model: the model is too weak");
        assert!(why.contains("still unseals"), "{why} after {trail:?}");
        // The review's own three steps, from a seal behind the counter.
        let mut world = World::new(5, 5, false, &[5]);
        assert_eq!(seal(&mut world, &SEVENTH, Fail::Stage), Ok(false));
        world.sealed = world.written[0];
        assert!(seal(&mut world, &SEVENTH, Fail::None).is_err_and(|why| why.contains("a copy for 6 still unseals after the seal for 6")));
        // And on a version 1 ring, which records nothing: two steps.
        let mut world = World::new(5, 0, true, &[5]);
        assert_eq!(seal(&mut world, &SEVENTH, Fail::Stage), Ok(false));
        assert!(seal(&mut world, &SEVENTH, Fail::None).is_err());
        // The same three steps under this rule: the seal completes, the
        // kept copy ended.
        let mut world = World::new(5, 5, false, &[5]);
        assert_eq!(seal(&mut world, &OURS, Fail::Stage), Ok(false));
        assert_eq!(world.copies, [7]);
        assert_eq!(seal(&mut world, &OURS, Fail::None), Ok(true));
        assert_eq!((world.counter, world.copies.as_slice()), (8, &[8][..]));
    }
}

/// What a start does with staged copies (fourth and eighth reviews): put
/// in place at the counter's value, rolled forward from one below it when
/// whole, dropped otherwise.
#[test]
fn staged_copies_are_promoted_rolled_forward_or_dropped() {
    assert_eq!(staged_fate(Some(5), Some(5), true), StagedFate::Promote);
    assert_eq!(staged_fate(Some(5), Some(5), false), StagedFate::Drop, "not whole: never keyd's, and DAMAGED in place");
    assert_eq!(staged_fate(Some(5), Some(4), true), StagedFate::RollForward);
    assert_eq!(staged_fate(Some(5), Some(4), false), StagedFate::Drop, "not whole");
    assert_eq!(staged_fate(Some(5), Some(6), true), StagedFate::Drop, "passed");
    assert_eq!(staged_fate(Some(5), None, true), StagedFate::Drop, "the counter gone");
    assert_eq!(staged_fate(None, Some(5), true), StagedFate::Drop);
    // More than one above: no seal of keyd's stages those (eighth review).
    assert_eq!(staged_fate(Some(6), Some(4), true), StagedFate::Drop);
    assert_eq!(staged_fate(Some(u64::MAX), Some(4), true), StagedFate::Drop);
    assert_eq!(staged_fate(Some(0), Some(u64::MAX), true), StagedFate::Drop);
}

/// Both staged copies read (fourth review): each if there, DAMAGED for one
/// keyd did not write, none for a user's ring.
#[test]
fn both_staged_copies_are_read() {
    let mut disk = Disk::default();
    let mut random = Counter(1501);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"pass", &mut disk, &mut random).unwrap();
    assert_eq!(ring.staged_copies(&mut disk), Ok((None, None)));
    ring.stage_tpm_copies::<Ours>((&key(0x71), &[0x71; 300]), Some((&key(0x72), &[0x72; 300])), &mut disk, &mut random).unwrap();
    let (first, next) = Ring::new().staged_copies(&mut disk).unwrap();
    assert_eq!((first.unwrap().sealed, next.unwrap().sealed), (vec![0x71; 300], vec![0x72; 300]));
    disk.files.insert(TPM_NEXT_STAGED_FILE.to_string(), vec![1, 2, 3]);
    assert_eq!(ring.staged_copies(&mut disk), Err(Error::Damaged));
    assert_eq!(Ring::of_user(1000).staged_copies(&mut disk), Ok((None, None)));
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
    let narrow = Some(&b"keyring.wifi opens, makes and waits for a Wi-Fi key alone: a sealing key named wifi.*, or a client certificate's signing key named wifi.eap.* (opened, not made)"[..]);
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
    // k218-eap-1: a client certificate's signing key, wifi.eap.*, opened
    // and waited for - never made here (it is imported on keyring.admin).
    assert_eq!(wifi_refuses(&encoded(|b| Open { name: "wifi.eap.ann" }.encode(b))), None);
    assert_eq!(wifi_refuses(&encoded(|b| WaitUnlocked { name: "wifi.eap.ann" }.encode(b))), None);
    for kind in [1u8, 2, 3, 4, 5] {
        assert_eq!(wifi_refuses(&encoded(|b| Make { kind, name: "wifi.eap.ann" }.encode(b))), narrow, "Make kind {kind}");
    }
    assert_eq!(wifi_refuses(&encoded(|b| Open { name: "wifi.eap." }.encode(b))), narrow, "no name after the prefix");
    assert_eq!(wifi_refuses(&encoded(|b| Open { name: "wifi.eap.Ann" }.encode(b))), narrow, "not a valid name");
}

#[test]
fn keyring_wifi_reaches_client_certificates_signing_keys() {
    assert!(wifi_key_allowed("wifi.eap.ann", Kind::Sign));
    // k218-eap-2: P-256 too (tls signs ECDSA client certificates).
    assert!(wifi_key_allowed("wifi.eap.ann", Kind::SignP256));
    assert!(!wifi_key_allowed("wifi.networks", Kind::SignP256), "other wifi.* keys seal");
    assert!(!wifi_key_allowed("wifi.eap.ann", Kind::Seal), "a wifi.eap.* key signs");
    assert!(!wifi_key_allowed("wifi.eap.ann", Kind::SignHybrid));
    assert!(!wifi_key_allowed("wifi.eap.ann", Kind::Derive));
    assert!(wifi_signs(Kind::Sign) && wifi_signs(Kind::SignP256));
    assert!(!wifi_signs(Kind::Seal) && !wifi_signs(Kind::Derive) && !wifi_signs(Kind::SignHybrid));
    assert!(!wifi_key_allowed("wifi.eap.", Kind::Sign));
    assert!(!wifi_key_allowed("wifi.networks", Kind::Sign), "other wifi.* keys seal");
    assert_eq!(WIFI_EAP_PREFIX, "wifi.eap.");
}

#[test]
fn a_client_certificates_key_had_on_keyring_wifi_signs_alone() {
    // Sign of every_request's "a package" refused too: not a TLS 1.3
    // client CertificateVerify's content (k218-eap-2).
    let allowed = ["Public", "Describe"];
    for kind in [Kind::Sign, Kind::SignP256] {
        for (what, message) in every_request() {
            let refused = wifi_key_refuses(&message, kind);
            assert_eq!(refused.is_none(), allowed.contains(&what), "{what} {kind:?}");
            if what == "Sign" {
                assert_eq!(refused, Some(&b"a client certificate's key had on keyring.wifi signs a TLS 1.3 client CertificateVerify alone"[..]), "{kind:?}");
            } else if !allowed.contains(&what) {
                assert_eq!(refused, Some(&b"a client certificate's key had on keyring.wifi signs alone"[..]), "{what} {kind:?}");
            }
        }
    }
}

/// What a TLS 1.3 client's CertificateVerify signs (RFC 8446, 4.4.3):
/// 64 spaces, the role, a zero byte, a transcript hash.
fn client_verify(hash: usize) -> alloc::vec::Vec<u8> {
    let mut content = alloc::vec![b' '; 64];
    content.extend_from_slice(b"TLS 1.3, client CertificateVerify");
    content.push(0);
    content.extend((0..hash).map(|n| n as u8));
    content
}

/// k218-eap-2: a client certificate's key had on keyring.wifi signs a
/// TLS 1.3 client CertificateVerify's content alone - a SHA-256 or
/// SHA-384 transcript hash - and nothing near it: the server's role,
/// TLS 1.2's, another hash length, a space short, no zero byte, bytes
/// after. So wlan's channel is no signing oracle for another protocol.
#[test]
fn keyring_wifi_signs_a_client_certificate_verify_alone() {
    use protocols::keyring::Sign;
    let sign = |data: &[u8]| encoded(|b| Sign { data }.encode(b));
    for hash in [32, 48] {
        assert!(is_client_certificate_verify(&client_verify(hash)), "{hash}");
        for kind in [Kind::Sign, Kind::SignP256] {
            assert_eq!(wifi_key_refuses(&sign(&client_verify(hash)), kind), None, "{hash} {kind:?}");
        }
    }
    let mut refused: alloc::vec::Vec<(&str, alloc::vec::Vec<u8>)> = alloc::vec::Vec::new();
    for hash in [0, 1, 20, 31, 33, 47, 49, 64] {
        refused.push(("another hash length", client_verify(hash)));
    }
    let mut server = client_verify(32);
    server[64..97].copy_from_slice(b"TLS 1.3, server CertificateVerify");
    refused.push(("the server's role", server));
    let mut short = client_verify(32);
    short.remove(0);
    refused.push(("63 spaces", short));
    let mut tab = client_verify(32);
    tab[10] = b'\t';
    refused.push(("not all spaces", tab));
    let mut no_zero = client_verify(32);
    no_zero[97] = 1;
    refused.push(("no zero byte", no_zero));
    let mut lower = client_verify(32);
    lower[64] = b't';
    refused.push(("another role", lower));
    refused.push(("nothing", alloc::vec::Vec::new()));
    refused.push(("the head alone", client_verify(0)[..98].to_vec()));
    refused.push(("an SSH session id", alloc::vec![7; 32]));
    for (what, data) in refused {
        assert!(!is_client_certificate_verify(&data), "{what}");
        for kind in [Kind::Sign, Kind::SignP256] {
            assert!(wifi_key_refuses(&sign(&data), kind).is_some(), "{what} {kind:?}");
        }
    }
    // A sealing key had on keyring.wifi still signs nothing.
    assert!(wifi_key_refuses(&sign(&client_verify(32)), Kind::Seal).is_some());
}

#[test]
fn a_key_had_on_keyring_wifi_seals_and_unseals_alone() {
    let allowed = ["Seal", "Unseal", "Describe"];
    for (what, message) in every_request() {
        let refused = wifi_key_refuses(&message, Kind::Seal);
        assert_eq!(refused.is_none(), allowed.contains(&what), "{what}");
        if !allowed.contains(&what) {
            assert_eq!(refused, Some(&b"a key had on keyring.wifi seals and unseals alone"[..]), "{what}");
        }
    }
    assert!(wifi_key_refuses(&[], Kind::Seal).is_some());
    assert!(wifi_key_refuses(&[], Kind::Sign).is_some());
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

/// keyd-lock-1's review, point 5, with k180-hib-1: what is kept through
/// a screen lock is the public halves of K_lock's two key pairs, K_lock
/// being the ring's own key for keyd's salt - so an image sealed to them
/// opens only with K_lock again, which only the unlocked ring (the
/// password) gives - and it says salt, X25519, ML-KEM.
#[test]
fn held_public_halves_are_the_ring_s_for_its_own_salt() {
    let mut disk = Disk::default();
    let mut random = Counter(11);
    let mut ring = Ring::new();
    assert!(HeldHibernate::hold::<Ours>(&ring, &mut random).is_err(), "a locked ring holds nothing");
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    let held = HeldHibernate::hold::<Ours>(&ring, &mut random).unwrap();
    let other = HeldHibernate::hold::<Ours>(&ring, &mut random).unwrap();
    assert_ne!(held.salt, other.salt, "a salt of its own each time");
    assert_ne!(held.x25519, other.x25519, "and so keys of its own");
    ring.lock();
    let mut data = Vec::new();
    held.answer(&mut data);
    assert_eq!(data.len(), HELD_ANSWER);
    assert_eq!(HELD_ANSWER, 16 + 32 + 1184);
    let mut key = [0u8; 32];
    let Some(HibernateAnswer::SealTo { salt, x25519, mlkem }) = hibernate_answer(&data, true, &mut key) else { panic!("not public halves") };
    assert_eq!(key, [0; 32], "no key in a locked ring's answer");
    assert_eq!((salt, x25519, &mlkem[..]), (held.salt, held.x25519, &held.mlkem[..]));
    assert_eq!(hibernate_answer(&data, false, &mut [0; 32]), None, "a resume takes no salt from keyd");
    // The image's K, sealed to them while the ring is locked.
    let mut k = [0u8; 32];
    let mut sealed = [0u8; LOCK_SEALED];
    hibernate_seal_to::<Ours>(&x25519, &mlkem, &[0x5a; 64], &mut k, &mut sealed).unwrap();
    assert_ne!(k, [0; 32]);
    // The resume: the ring unlocked by the password gives K_lock for the
    // salt, and K comes back from it.
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    let k_lock = ring.hibernate_key::<Ours>(&salt).unwrap();
    let mut opened = [0u8; 32];
    hibernate_unseal::<Ours>(k_lock.bytes().try_into().unwrap(), &sealed, &mut opened);
    assert_eq!(opened, k);
    assert_ne!(&k[..], k_lock.bytes(), "K is not K_lock");
    // Another salt's K_lock (another lock's, or a wrong ring) opens
    // nothing: another K, which the header's tag refuses.
    let wrong = ring.hibernate_key::<Ours>(&other.salt).unwrap();
    let mut not = [0u8; 32];
    hibernate_unseal::<Ours>(wrong.bytes().try_into().unwrap(), &sealed, &mut not);
    assert_ne!(not, k);
    // An unlocked ring's answer: the key for the salt asked.
    let asked = [9u8; HIBERNATE_SALT];
    let k = ring.hibernate_key::<Ours>(&asked).unwrap();
    let mut got = [0u8; 32];
    assert_eq!(hibernate_answer(k.bytes(), false, &mut got), Some(HibernateAnswer::Key));
    assert_eq!(&got[..], k.bytes());
    assert_eq!(hibernate_answer(k.bytes(), true, &mut got), Some(HibernateAnswer::Key));
    // keyd-lock-1's 48 bytes (salt and K_lock) are no answer now.
    for wrong in [0usize, 16, 31, 33, 47, 48, 49, HELD_ANSWER - 1, HELD_ANSWER + 1] {
        assert_eq!(hibernate_answer(&vec![1u8; wrong], true, &mut got), None, "{wrong} bytes");
    }
}

/// keyd-lock-1's fourth review: what is kept at a lock is made in keyd's
/// own slot (`hold_in`), not moved there through a Result and an Option -
/// the public halves of the ring's key for the salt it picked; a locked
/// ring leaves the slot empty.
#[test]
fn held_public_halves_are_made_where_they_are_kept() {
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
    assert_eq!(data.len(), HELD_ANSWER);
    let salt: [u8; HIBERNATE_SALT] = data[..16].try_into().unwrap();
    assert_ne!(salt, [0; HIBERNATE_SALT], "a salt drawn");
    let k_lock = ring.hibernate_key::<Ours>(&salt).unwrap();
    let (mut x25519, mut mlkem) = ([0u8; 32], [0u8; crypto::mlkem::EK]);
    lock_publics::<Ours>(k_lock.bytes().try_into().unwrap(), &mut x25519, &mut mlkem);
    assert_eq!(&data[16..48], &x25519[..]);
    assert_eq!(&data[48..], &mlkem[..]);
    // The halves are K_lock's: its X25519 private key and ML-KEM seed,
    // each HKDF of K_lock with its own info - neither K_lock nor the other.
    let (mut secret, mut seed) = ([0u8; 32], [0u8; 64]);
    lock_secrets::<Ours>(k_lock.bytes().try_into().unwrap(), &mut secret, &mut seed);
    assert_eq!(Ours::x25519_public(&secret), x25519);
    assert_eq!(Ours::mlkem768_keypair(&seed).1, mlkem);
    assert_ne!(&secret[..], k_lock.bytes());
    assert_ne!(&seed[..32], &secret[..]);
}

/// keyd-lock-1's third review, with k180-hib-1: what is kept at a lock is
/// given for every image of that lock - each image has its own
/// ephemeral keys and salt2, so a failed snapshot or write does not use
/// it up - and no secret is in it: not K_lock, nor either private half.
#[test]
fn held_public_halves_survive_a_failed_image_and_hold_no_secret() {
    let mut disk = Disk::default();
    let mut random = Counter(13);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    let mut held = Some(HeldHibernate::hold::<Ours>(&ring, &mut random).unwrap());
    let mut first = Vec::new();
    assert!(give_held(&mut held, &mut first));
    assert_eq!(first.len(), HELD_ANSWER);
    let salt: [u8; HIBERNATE_SALT] = first[..16].try_into().unwrap();
    let k_lock = ring.hibernate_key::<Ours>(&salt).unwrap();
    let (mut secret, mut seed) = ([0u8; 32], [0u8; 64]);
    lock_secrets::<Ours>(k_lock.bytes().try_into().unwrap(), &mut secret, &mut seed);
    let (dk, _) = Ours::mlkem768_keypair(&seed);
    ring.lock();
    let mut again = Vec::new();
    assert!(give_held(&mut held, &mut again), "a retry after a failed image gets the same halves");
    assert_eq!(again, first);
    // Two images of one lock: two K, each opened by K_lock alone.
    let Some(HibernateAnswer::SealTo { x25519, mlkem, .. }) = hibernate_answer(&first, true, &mut [0; 32]) else { panic!() };
    let (mut k1, mut k2, mut s1, mut s2) = ([0u8; 32], [0u8; 32], [0u8; LOCK_SEALED], [0u8; LOCK_SEALED]);
    hibernate_seal_to::<Ours>(&x25519, &mlkem, &[1; 64], &mut k1, &mut s1).unwrap();
    hibernate_seal_to::<Ours>(&x25519, &mlkem, &[2; 64], &mut k2, &mut s2).unwrap();
    assert_ne!(k1, k2);
    let (mut o1, mut o2) = ([0u8; 32], [0u8; 32]);
    hibernate_unseal::<Ours>(k_lock.bytes().try_into().unwrap(), &s1, &mut o1);
    hibernate_unseal::<Ours>(k_lock.bytes().try_into().unwrap(), &s2, &mut o2);
    assert_eq!((o1, o2), (k1, k2), "each opened by K_lock alone");
    // What is kept, read back as bytes: no secret in it.
    let kept_bytes = |held: &Option<HeldHibernate>| -> Vec<u8> {
        // SAFETY: the bytes of a live local, read as bytes.
        unsafe { core::slice::from_raw_parts((held as *const Option<HeldHibernate>).cast::<u8>(), core::mem::size_of_val(held)) }.to_vec()
    };
    let secrets: [&[u8]; 5] = [k_lock.bytes(), &secret, &seed[..32], &seed[32..], &dk.as_bytes()[..32]];
    let bytes = kept_bytes(&held);
    for s in secrets {
        assert!(!bytes.windows(32).any(|w| w == s), "a secret in what keyd keeps");
    }
    drop_held(&mut held);
    assert!(held.is_none());
    let mut none = Vec::new();
    assert!(!give_held(&mut held, &mut none), "dropped: nothing to give");
}

/// k180-hib-1: what an image's header carries for its K is bound to it -
/// any bit of the ephemeral key or of the ciphertext changed gives
/// another K (never an error, never a panic: the header's tag refuses
/// it) - and public halves that are no keys are refused when sealing.
#[test]
fn a_sealed_k_changed_anywhere_opens_as_another_k() {
    let mut disk = Disk::default();
    let mut random = Counter(19);
    let mut ring = Ring::new();
    ring.unlock::<Ours>(b"correct horse", &mut disk, &mut random).unwrap();
    let held = HeldHibernate::hold::<Ours>(&ring, &mut random).unwrap();
    let k_lock = ring.hibernate_key::<Ours>(&held.salt).unwrap();
    let k_lock: &[u8; 32] = k_lock.bytes().try_into().unwrap();
    let (mut k, mut sealed) = ([0u8; 32], [0u8; LOCK_SEALED]);
    hibernate_seal_to::<Ours>(&held.x25519, &held.mlkem, &[7; 64], &mut k, &mut sealed).unwrap();
    let mut opened = [0u8; 32];
    hibernate_unseal::<Ours>(k_lock, &sealed, &mut opened);
    assert_eq!(opened, k);
    // The same coins, the same K and bytes: K is a function of them.
    let (mut k_again, mut sealed_again) = ([0u8; 32], [0u8; LOCK_SEALED]);
    hibernate_seal_to::<Ours>(&held.x25519, &held.mlkem, &[7; 64], &mut k_again, &mut sealed_again).unwrap();
    assert_eq!((k_again, sealed_again), (k, sealed));
    // Every byte in turn: the ephemeral key's (0..32), the ciphertext's.
    // (Byte 31's top bit is masked by X25519 itself, RFC 7748: that case
    // gives another K only because the combiner's info holds the
    // ephemeral key's bytes - as it should, binding what is on the disk.)
    for at in 0..LOCK_SEALED {
        let mut changed = sealed;
        changed[at] ^= 0x80;
        let mut got = [0u8; 32];
        hibernate_unseal::<Ours>(k_lock, &changed, &mut got);
        assert_ne!(got, k, "byte {at} changed, the same K");
    }
    // A small-order ephemeral key (zeros): an X25519 secret of zeros, no
    // panic, and another K.
    let mut small = sealed;
    small[..32].fill(0);
    let mut got = [0u8; 32];
    hibernate_unseal::<Ours>(k_lock, &small, &mut got);
    assert_ne!(got, k);
    // Sealing to halves that are no keys: refused, nothing made.
    let (mut none_k, mut none_sealed) = ([0u8; 32], [0u8; LOCK_SEALED]);
    assert_eq!(hibernate_seal_to::<Ours>(&[0; 32], &held.mlkem, &[7; 64], &mut none_k, &mut none_sealed), Err(crypto::Error::BadKey), "an X25519 key of small order");
    assert_eq!(hibernate_seal_to::<Ours>(&held.x25519, &[0xff; crypto::mlkem::EK], &[7; 64], &mut none_k, &mut none_sealed), Err(crypto::Error::BadKey), "an ML-KEM key failing FIPS 203's check");
    assert_eq!((none_k, none_sealed), ([0; 32], [0; LOCK_SEALED]));
    // K needs both secrets: the combiner over the same ciphertexts with
    // either secret changed gives another K.
    let mut both = [0u8; 32];
    lock_combine::<Ours>(&[1; 32], &[2; 32], &sealed, &held.x25519, &mut both);
    for (m, x) in [([3; 32], [2; 32]), ([1; 32], [3; 32])] {
        let mut one = [0u8; 32];
        lock_combine::<Ours>(&m, &x, &sealed, &held.x25519, &mut one);
        assert_ne!(one, both);
    }
    let mut other_lock = [0u8; 32];
    lock_combine::<Ours>(&[1; 32], &[2; 32], &sealed, &[9; 32], &mut other_lock);
    assert_ne!(other_lock, both, "bound to the lock's public key");
}

/// k180-hib-1: keyd seals with `Chosen` (mlkem-native for ML-KEM-768)
/// and `hibernate` opens with it; ours gives the same bytes - an image
/// sealed by one suite opens with the other, both ways.
#[cfg(feature = "audited")]
#[test]
fn a_sealed_k_opens_with_either_suite() {
    use crypto::Chosen;
    let k_lock = [0x33u8; 32];
    let (mut x_ours, mut ek_ours, mut x_chosen, mut ek_chosen) = ([0u8; 32], [0u8; crypto::mlkem::EK], [0u8; 32], [0u8; crypto::mlkem::EK]);
    lock_publics::<Ours>(&k_lock, &mut x_ours, &mut ek_ours);
    lock_publics::<Chosen>(&k_lock, &mut x_chosen, &mut ek_chosen);
    assert_eq!((x_ours, ek_ours), (x_chosen, ek_chosen));
    for coins in [[0u8; 64], [0xa5; 64]] {
        let (mut k, mut sealed) = ([0u8; 32], [0u8; LOCK_SEALED]);
        hibernate_seal_to::<Chosen>(&x_chosen, &ek_chosen, &coins, &mut k, &mut sealed).unwrap();
        let (mut k2, mut sealed2) = ([0u8; 32], [0u8; LOCK_SEALED]);
        hibernate_seal_to::<Ours>(&x_ours, &ek_ours, &coins, &mut k2, &mut sealed2).unwrap();
        assert_eq!((k, sealed), (k2, sealed2));
        let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
        hibernate_unseal::<Ours>(&k_lock, &sealed, &mut a);
        hibernate_unseal::<Chosen>(&k_lock, &sealed, &mut b);
        assert_eq!((a, b), (k, k));
    }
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
    // K is 32 bytes: anything else is refused, the output untouched.
    for short in [&k[..31], &[0x42u8; 33][..], &[][..]] {
        let mut out = [7u8; 32];
        assert_eq!(hibernate_image_key::<Ours>(short, &[1; 16], b"taaj hibernate image v7", &mut out), Err(Error::Length));
        assert_eq!(out, [7u8; 32]);
    }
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
    // No ring at all (NO_SUCH): only the list is written - nothing to
    // try or set aside; the list not written, nothing changed.
    let mut k = keyd(false, 0);
    k.answer = Some(RewrapSaid::NoRing);
    assert_eq!(passwd_with(&mut k, true), PasswdDone::Changed(RingAfter::None));
    assert_eq!(k.steps, ["rewrap", "write"]);
    let mut k = keyd(false, 0);
    k.answer = Some(RewrapSaid::NoRing);
    assert_eq!(passwd_with(&mut k, false), PasswdDone::NothingChanged(RewrapSaid::NoRing));
    assert_eq!(k.steps, ["rewrap", "write"]);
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

// ---- ECDSA P-256 signing keys (ecdsa-keyd-1) ----

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

/// P-256's order n, and n - 1.
const N: &str = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551";
const N_MINUS_1: &str = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632550";

/// RFC 6979's A.2.5 key, and its public key.
const RFC6979_KEY: &str = "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721";
const RFC6979_PUBLIC: &str = "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299";

/// The generator of P-256, x then y (SEC 2, 2.4.2).
const P256_G: [u8; 64] = [
    0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4, 0x40, 0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33, 0xa0, 0xf4, 0xa1, 0x39, 0x45, 0xd8, 0x98, 0xc2, 0x96,
    0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a, 0x7c, 0x0f, 0x9e, 0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6, 0x40, 0x68, 0x37, 0xbf, 0x51, 0xf5,
];

fn p256_key(text: &str) -> Secret {
    Secret::of(&hex(text)).unwrap()
}

/// Bytes given in turn, then refused: for drawing keys out of range.
struct Given(Vec<[u8; 32]>);

impl Random for Given {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error> {
        if self.0.is_empty() {
            return Err(Error::Random);
        }
        let next = self.0.remove(0);
        out.copy_from_slice(&next[..out.len()]);
        Ok(())
    }
}

/// `signature` (r || s) checked as ECDSA P-256 over SHA-256(`message`) by
/// the public key keyd gave (0x04 || x || y), by `S`'s verifier.
fn p256_checks<S: Suite>(public: &[u8], message: &[u8], signature: &[u8; 64]) -> bool {
    assert_eq!((public.len(), public[0]), (P256_PUBLIC, 0x04));
    let point: [u8; 64] = public[1..].try_into().unwrap();
    S::ecdsa_p256_verify(&point, &S::sha256(message), &crypto::ecdsa::encode_der(signature)).is_ok()
}

/// RFC 6979's A.2.5 signatures with SHA-256, byte for byte: "sample" and
/// "test" - the nonce is the RFC's, so the bytes are fixed.
fn p256_rfc6979<S: Suite>() {
    let key = p256_key(RFC6979_KEY);
    let public = public_key::<S>(&key, Kind::SignP256).unwrap();
    assert_eq!(public, [&[0x04][..], &hex(RFC6979_PUBLIC)].concat(), "{}", S::NAME);
    for (message, rs) in [
        ("sample", "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"),
        ("test", "f1abb023518351cd71d881567b1ea663ed3efcf6c5132b354f28d3b0b7d38367019f4113742a2b14bd25926b49c649155f267e60d3814b4c0cc84250e46f0083"),
    ] {
        let signature = sign_p256::<S>(&key, Kind::SignP256, message.as_bytes()).unwrap();
        assert_eq!(signature.to_vec(), hex(rs), "{}: RFC 6979 A.2.5, SHA-256, {message}", S::NAME);
        assert!(p256_checks::<Ours>(&public, message.as_bytes(), &signature));
        assert!(!p256_checks::<Ours>(&public, b"other", &signature));
    }
}

#[test]
fn a_p256_key_signs_as_rfc_6979_says() {
    p256_rfc6979::<Ours>();
    #[cfg(feature = "audited")]
    p256_rfc6979::<Audited>();
}

/// Every message of Wycheproof's ecdsa_secp256r1_sha256 cases (the empty
/// one, the long ones, the hashes that are zero or n mod n), signed by a
/// key the ring made: each signature checks, by both suites' verifiers,
/// and is the same from either suite.
fn p256_wycheproof_messages<S: Suite>() {
    let mut disk = Disk::default();
    let mut random = Counter(500);
    let mut ring = Ring::new();
    ring.unlock::<S>(b"pass", &mut disk, &mut random).unwrap();
    let key = ring.make_kept::<S>("tls.server", Kind::SignP256, &mut disk, &mut random).unwrap();
    let public = public_key::<S>(&key, Kind::SignP256).unwrap();
    let mut count = 0;
    for line in include_str!("../../crypto/tests/vectors/wycheproof-ecdsa-p256-sha256.txt").lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        if fields[0] != "test" {
            continue;
        }
        let message = if fields[1] == "-" { Vec::new() } else { hex(fields[1]) };
        let signature = sign_p256::<S>(&key, Kind::SignP256, &message).unwrap();
        assert!(p256_checks::<Ours>(&public, &message, &signature), "{}: {}", S::NAME, fields[1]);
        #[cfg(feature = "audited")]
        {
            assert!(p256_checks::<Audited>(&public, &message, &signature));
            assert_eq!(sign_p256::<Audited>(&key, Kind::SignP256, &message), Ok(signature), "one nonce, either suite");
        }
        // Deterministic: the same message, the same signature.
        if count % 50 == 0 {
            assert_eq!(sign_p256::<S>(&key, Kind::SignP256, &message), Ok(signature));
        }
        count += 1;
    }
    assert!(count > 400, "{count}");
}

#[test]
fn a_kept_p256_key_signs_every_wycheproof_message() {
    p256_wycheproof_messages::<Ours>();
    #[cfg(feature = "audited")]
    p256_wycheproof_messages::<Audited>();
}

#[test]
fn a_new_p256_key_is_drawn_again_until_it_is_in_range() {
    let n: [u8; 32] = hex(N).try_into().unwrap();
    let good: [u8; 32] = hex(RFC6979_KEY).try_into().unwrap();
    // Zero, n and above: drawn again; the first in range is the key.
    let key = make_for(Kind::SignP256, &mut Given(vec![[0; 32], n, [0xff; 32], good])).unwrap();
    assert_eq!(key.bytes(), good);
    // n - 1 and 1 are keys.
    let top: [u8; 32] = hex(N_MINUS_1).try_into().unwrap();
    assert_eq!(make_for(Kind::SignP256, &mut Given(vec![top])).unwrap().bytes(), top);
    let mut one = [0u8; 32];
    one[31] = 1;
    assert_eq!(make_for(Kind::SignP256, &mut Given(vec![one])).unwrap().bytes(), one);
    // A generator that never gives one in range: refused after 8 draws,
    // not looped on; 7 refused then a good one is still a key.
    assert_eq!(make_for(Kind::SignP256, &mut Given(vec![[0xff; 32]; 20])).map(|_| ()), Err(Error::Random));
    let mut seven = vec![n; 7];
    seven.push(good);
    assert_eq!(make_for(Kind::SignP256, &mut Given(seven)).unwrap().bytes(), good);
    let mut eight = vec![n; 8];
    eight.push(good);
    assert_eq!(make_for(Kind::SignP256, &mut Given(eight)).map(|_| ()), Err(Error::Random));
    // No random bytes at all, or none the second time.
    assert_eq!(make_for(Kind::SignP256, &mut Empty).map(|_| ()), Err(Error::Random));
    assert_eq!(make_for(Kind::SignP256, &mut Given(vec![n])).map(|_| ()), Err(Error::Random));
    // Other kinds take the bytes as they come: all ones is a seal key.
    assert_eq!(make_for(Kind::Seal, &mut Given(vec![[0xff; 32]])).unwrap().bytes(), [0xff; 32]);
    // Many keys from a real generator: all in range, all different.
    let mut random = Counter(900);
    let keys: Vec<Vec<u8>> = (0..64).map(|_| make_for(Kind::SignP256, &mut random).unwrap().bytes().to_vec()).collect();
    for (at, key) in keys.iter().enumerate() {
        assert!(public_key::<Ours>(&Secret::of(key).unwrap(), Kind::SignP256).is_ok());
        assert!(!keys[..at].contains(key));
    }
}

fn p256_imports_and_kept<S: Suite>() {
    let mut disk = Disk::default();
    let mut random = Counter(600);
    let mut ring = Ring::new();
    ring.unlock::<S>(b"pass", &mut disk, &mut random).unwrap();
    // Out of range: refused, nothing kept.
    let mut one = [0u8; 32];
    one[31] = 1;
    for bad in [[0u8; 32], hex(N).try_into().unwrap(), [0xff; 32]] {
        assert_eq!(ring.import_kept::<S>("bad", Kind::SignP256, &Secret::new(bad), &mut disk, &mut random), Err(Error::Length));
    }
    // And a 64-byte secret.
    let long = make_for(Kind::SignHybrid, &mut random).unwrap();
    assert_eq!(ring.import_kept::<S>("bad", Kind::SignP256, &long, &mut disk, &mut random), Err(Error::Length));
    assert_eq!(ring.names(&mut disk).unwrap(), Vec::<String>::new());
    // In range: kept, the RFC's key as it was outside.
    ring.import_kept::<S>("rfc", Kind::SignP256, &p256_key(RFC6979_KEY), &mut disk, &mut random).unwrap();
    ring.import_kept::<S>("top", Kind::SignP256, &p256_key(N_MINUS_1), &mut disk, &mut random).unwrap();
    ring.import_kept::<S>("one", Kind::SignP256, &Secret::new(one), &mut disk, &mut random).unwrap();
    let made = ring.make_kept::<S>("host.ecdsa", Kind::SignP256, &mut disk, &mut random).unwrap();
    // Nothing secret on the disk.
    for file in disk.files.values() {
        for secret in [made.bytes(), &hex(RFC6979_KEY)[..]] {
            assert!(!file.windows(32).any(|w| w == secret));
        }
    }
    // A new keyd: the same keys and kinds; the RFC's still signs its bytes.
    let mut ring = Ring::new();
    ring.unlock::<S>(b"pass", &mut disk, &mut random).unwrap();
    let (kind, rfc) = ring.open_kept::<S>("rfc", &mut disk).unwrap();
    assert_eq!((kind, rfc.bytes()), (Kind::SignP256, &hex(RFC6979_KEY)[..]));
    assert_eq!(&sign_p256::<S>(&rfc, kind, b"sample").unwrap()[..4], [0xef, 0xd4, 0x8b, 0x2a]);
    let (kind, again) = ring.open_kept::<S>("host.ecdsa", &mut disk).unwrap();
    assert_eq!((kind, again.bytes()), (Kind::SignP256, made.bytes()));
    // n - 1's public key is -G: G's x, and p - G's y.
    let top = public_key::<S>(&ring.open_kept::<S>("top", &mut disk).unwrap().1, Kind::SignP256).unwrap();
    assert_eq!(&top[1..33], &P256_G[..32]);
    assert_ne!(&top[33..], &P256_G[32..]);
    // 1's is G.
    let g = public_key::<S>(&ring.open_kept::<S>("one", &mut disk).unwrap().1, Kind::SignP256).unwrap();
    assert_eq!(&g[1..], &P256_G[..]);
    // A kept P-256 key whose sealed bytes are not a private key (only a
    // keyd with another rule could have written one): damaged, not used.
    ring.keep::<S>("zero", Kind::SignP256, &Secret::new([0; 32]), &mut disk, &mut random).unwrap();
    assert_eq!(ring.open_kept::<S>("zero", &mut disk).map(|_| ()), Err(Error::Damaged));
}

#[test]
fn p256_keys_are_imported_kept_and_opened_only_in_range() {
    p256_imports_and_kept::<Ours>();
    #[cfg(feature = "audited")]
    p256_imports_and_kept::<Audited>();
}

#[test]
fn p256_keys_derived_are_in_range_and_the_same_each_time() {
    let k = key(7);
    let a = derive::<Ours>(&k, Kind::SignP256, b"tls").unwrap();
    assert_eq!(a.bytes(), derive::<Ours>(&k, Kind::SignP256, b"tls").unwrap().bytes());
    assert_ne!(a.bytes(), derive::<Ours>(&k, Kind::SignP256, b"ssh").unwrap().bytes());
    // Not the Ed25519 key of the same context: the kind is in the info.
    assert_ne!(a.bytes(), derive::<Ours>(&k, Kind::Sign, b"tls").unwrap().bytes());
    // FIPS 186-5's A.2.1: 48 bytes c of HKDF's output, and the key
    // (c mod (n - 1)) + 1. Both worked out with Python's hmac and integers,
    // not with this code: HKDF-SHA256(DERIVE_SALT, 32 sevens, 05 "tls",
    // 48), then `c % (n - 1) + 1`.
    let mut wide = [0u8; 48];
    <Ours as Suite>::hkdf_sha256(DERIVE_SALT, k.bytes(), &[&[Kind::SignP256 as u8][..], b"tls"].concat(), &mut wide).unwrap();
    assert_eq!(wide.to_vec(), hex("20b895833d495f29f196e5b3755bf2c8151738c0f5728bf6ebceb4e3b51d96b495ad0b7d9e15e65dc117bf926e4016c3"));
    assert_eq!(a.bytes(), hex("3504b8b1cc0f96459caad71af8b8a902ca6e649f9a7b154f40244ce20a755144"));
    assert_eq!(a.bytes(), crypto::p256::Scalar::from_wide_nonzero(&wide).to_bytes());
    assert_ne!(a.bytes(), &wide[..32]);
    // HKDF's 48 bytes do not stay behind the key's 32 in its buffer.
    assert!(a.bytes[32..].iter().all(|&byte| byte == 0), "the wide bytes wiped");
    // Many contexts: every one a key that signs and checks.
    for n in 0..32u8 {
        let d = derive::<Ours>(&k, Kind::SignP256, &[n]).unwrap();
        assert!(fits(Kind::SignP256, &d));
        let signature = sign_p256::<Ours>(&d, Kind::SignP256, b"m").unwrap();
        assert!(p256_checks::<Ours>(&public_key::<Ours>(&d, Kind::SignP256).unwrap(), b"m", &signature));
    }
    #[cfg(feature = "audited")]
    assert_eq!(a.bytes(), derive::<Audited>(&k, Kind::SignP256, b"tls").unwrap().bytes());
}

#[test]
fn p256_keys_sign_only_as_p256_keys() {
    let p256 = p256_key(RFC6979_KEY);
    // A P-256 key signs no signature block: docs/signatures.md has none.
    assert_eq!(sign_block::<Ours>(&p256, Kind::SignP256, b"c", &[0; DIGEST], &mut Counter(1)).map(|_| ()), Err(Error::WrongKind));
    // sign_p256 is for P-256 keys alone.
    for kind in [Kind::Seal, Kind::Sign, Kind::Derive, Kind::SignHybrid] {
        assert_eq!(sign_p256::<Ours>(&p256, kind, b"m"), Err(Error::WrongKind), "{kind:?}");
    }
    // Out of range, or the wrong length: refused, never signed with.
    for bad in [Secret::new([0; 32]), p256_key(N), make_for(Kind::SignHybrid, &mut Counter(2)).unwrap()] {
        assert_eq!(sign_p256::<Ours>(&bad, Kind::SignP256, b"m"), Err(Error::Length));
        assert_eq!(public_key::<Ours>(&bad, Kind::SignP256), Err(Error::Length));
    }
    // Its public key is 65 bytes, unlike a Sign key's 32 of the same bytes.
    assert_eq!(public_key::<Ours>(&p256, Kind::SignP256).unwrap().len(), P256_PUBLIC);
    assert_eq!(public_key::<Ours>(&p256, Kind::Sign).unwrap().len(), 32);
    assert_eq!(Kind::SignP256.secret_length(), 32);
    assert_eq!(Kind::SignP256.name(), "sign-p256");
}

#[test]
fn keyring_wireguard_reaches_wireguard_sealing_keys_alone() {
    use protocols::keyring::*;
    assert!(wireguard_key_allowed("wireguard.keys", Kind::Seal));
    for name in ["wireguard.", "wireguard", "wireguardkeys", "wifi.keys", "wireguard.Keys", "bluetooth.keys", ""] {
        assert!(!wireguard_key_allowed(name, Kind::Seal), "{name}");
    }
    for kind in [Kind::Sign, Kind::Derive, Kind::SignHybrid, Kind::SignP256] {
        assert!(!wireguard_key_allowed("wireguard.keys", kind), "{kind:?}");
    }
    // (every_request's Make and Open name another key: refused here; the
    // wireguard.keys ones are below.)
    let allowed = ["Version", "Ping", "State", "WaitUnlocked"];
    for (what, message) in every_request() {
        let refused = wireguard_refuses(&message);
        assert_eq!(refused.is_none(), allowed.contains(&what), "{what}: {:?}", refused.map(|r| core::str::from_utf8(r).unwrap()));
    }
    assert_eq!(wireguard_refuses(&encoded(|b| Open { name: "wireguard.keys" }.encode(b))), None);
    assert_eq!(wireguard_refuses(&encoded(|b| Make { kind: 1, name: "wireguard.keys" }.encode(b))), None);
    let narrow = Some(&b"keyring.wireguard opens, makes and waits for a WireGuard key alone: a sealing key named wireguard.*"[..]);
    for name in ["host.ssh-ed25519", "wifi.networks", "bluetooth.bonds", "wireguard.", "wireguard.Bad"] {
        assert_eq!(wireguard_refuses(&encoded(|b| Open { name }.encode(b))), narrow, "Open {name}");
        assert_eq!(wireguard_refuses(&encoded(|b| Make { kind: 1, name }.encode(b))), narrow, "Make {name}");
    }
    assert_eq!(wireguard_refuses(&encoded(|b| Make { kind: 2, name: "wireguard.keys" }.encode(b))), narrow);
    assert_eq!(wireguard_refuses(&encoded(|b| Make { kind: 1, name: "" }.encode(b))), narrow);
    assert_eq!(wireguard_refuses(&encoded(|b| Make { kind: 1, name: "wireguard.keys" }.encode(b))), None);
    assert_eq!(wireguard_refuses(&encoded(|b| Open { name: "wireguard.keys" }.encode(b))), None);
    // Its keys seal and unseal alone.
    for (what, message) in every_request() {
        assert_eq!(wireguard_key_refuses(&message).is_none(), ["Seal", "Unseal", "Describe"].contains(&what), "{what}");
    }
}
