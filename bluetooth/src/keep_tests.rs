//! The kept bonds' tests (bt-keyring-1): a file service and a keyring
//! made here, each failing as asked, and what the keeper reads, writes,
//! sets aside and says.

use super::*;
use crate::smp::{Address, Bond, Method, Secret};
use std::collections::{BTreeMap, BTreeSet};
use std::string::{String, ToString};
use std::vec::Vec;

#[derive(Default)]
struct Disk {
    files: BTreeMap<String, Vec<u8>>,
    directories: BTreeSet<String>,
    fail_read: bool,
    fail_write: bool,
    fail_rename: bool,
    fail_directory: bool,
    writes: usize,
}

impl Store for Disk {
    fn read(&mut self, path: &str, into: &mut [u8]) -> Read {
        if self.fail_read {
            return Read::Failed;
        }
        match self.files.get(path) {
            None => Read::Missing,
            Some(bytes) if bytes.len() > into.len() => Read::TooLong,
            Some(bytes) => {
                into[..bytes.len()].copy_from_slice(bytes);
                Read::Bytes(bytes.len())
            }
        }
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
        if self.fail_write || !self.directories.contains(parent) {
            return false;
        }
        self.writes += 1;
        self.files.insert(path.to_string(), bytes.to_vec());
        true
    }

    fn rename(&mut self, from: &str, to: &str) -> bool {
        if self.fail_rename {
            return false;
        }
        match self.files.remove(from) {
            Some(bytes) => {
                self.files.insert(to.to_string(), bytes);
                true
            }
            None => false,
        }
    }

    fn make_directory(&mut self, path: &str) -> bool {
        if self.fail_directory {
            return false;
        }
        let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
        if !parent.is_empty() && !self.directories.contains(parent) {
            return false;
        }
        self.directories.insert(path.to_string());
        true
    }
}

/// A seal made here: 24 bytes of nonce, the data with each byte changed,
/// a 16-byte tag over it all. A key `key` of its own: another opens
/// nothing (Forged).
struct Ring {
    key: u8,
    locked: bool,
    failed: bool,
    absent: bool,
    seals: usize,
    /// What the last seal was given, to check no key is left plain.
    last_plain: Vec<u8>,
}

impl Ring {
    fn new(key: u8) -> Ring {
        Ring { key, locked: false, failed: false, absent: false, seals: 0, last_plain: Vec::new() }
    }

    fn state(&self) -> Option<Sealed> {
        if self.absent {
            Some(Sealed::Absent)
        } else if self.locked {
            Some(Sealed::Locked)
        } else if self.failed {
            Some(Sealed::Failed)
        } else {
            None
        }
    }

    fn tag(&self, body: &[u8]) -> [u8; 16] {
        let mut tag = [self.key; 16];
        for (i, &b) in body.iter().enumerate() {
            tag[i % 16] = tag[i % 16].wrapping_mul(31).wrapping_add(b ^ self.key);
        }
        tag
    }
}

impl Sealer for Ring {
    fn seal(&mut self, data: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed {
        if let Some(state) = self.state() {
            return state;
        }
        self.seals += 1;
        self.last_plain = data.to_vec();
        out[..24].fill(0x5A);
        for (o, &d) in out[24..24 + data.len()].iter_mut().zip(data) {
            *o = d ^ self.key ^ 0xA5;
        }
        let tag = self.tag(&out[..24 + data.len()]);
        out[24 + data.len()..40 + data.len()].copy_from_slice(&tag);
        Sealed::Done(data.len() + SEAL_EXTRA)
    }

    fn unseal(&mut self, sealed: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed {
        if let Some(state) = self.state() {
            return state;
        }
        if sealed.len() < SEAL_EXTRA {
            return Sealed::Forged;
        }
        let body = &sealed[..sealed.len() - 16];
        if self.tag(body) != sealed[sealed.len() - 16..] {
            return Sealed::Forged;
        }
        let n = body.len() - 24;
        for (o, &s) in out[..n].iter_mut().zip(&body[24..]) {
            *o = s ^ self.key ^ 0xA5;
        }
        Sealed::Done(n)
    }
}

fn le_bond(n: u8) -> Stored {
    Stored {
        peer: Address { bytes: [n, 1, 2, 3, 4, 0xC0 | n], random: true },
        bond: Bond {
            ltk: Secret([0xE0 | n; 16]),
            authenticated: true,
            method: Method::Passkey { initiator_shows: false, typed_by_both: false },
            bonding: true,
            peer_irk: None,
            peer_identity: None,
        },
    }
}

fn classic_bond(n: u8) -> classic::Bond {
    classic::Bond { peer: crate::Address([n, 9, 9, 9, 9, 9]), key: Secret([0xD0 | n; 16]), authenticated: n % 2 == 0, class: 0x00_2540 }
}

type Le = [Option<Stored>; le::BONDS];
type Classic = [Option<classic::Bond>; classic::BONDS];

fn tables() -> (Le, Classic) {
    ([None; le::BONDS], [None; classic::BONDS])
}

fn load(keeper: &mut Keeper, disk: &mut Disk, ring: &mut Ring, notes: &mut Vec<Note>) -> (Load, Vec<Stored>, Vec<classic::Bond>) {
    let (mut le, mut classic) = tables();
    // Stale bonds in the tables given: emptied whatever the load does.
    le[7] = Some(le_bond(0x77));
    classic[7] = Some(classic_bond(0x77));
    let load = keeper.load(disk, ring, &mut le, &mut classic, &mut |n| notes.push(n));
    (load, le.iter().flatten().copied().collect(), classic.iter().flatten().copied().collect())
}

fn store(keeper: &mut Keeper, disk: &mut Disk, ring: &mut Ring, le: &[Stored], classic: &[classic::Bond], notes: &mut Vec<Note>) {
    keeper.store(disk, ring, le, classic, &mut |n| notes.push(n));
}

/// A disk with a table sealed by ring `key` on it.
fn disk_with(le: &[Stored], classic: &[classic::Bond], key: u8) -> Disk {
    let mut disk = Disk::default();
    let mut ring = Ring::new(key);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    assert_eq!(load(&mut keeper, &mut disk, &mut ring, &mut notes).0, Load::Loaded);
    store(&mut keeper, &mut disk, &mut ring, le, classic, &mut notes);
    assert!(disk.files.contains_key(FILE));
    disk.writes = 0;
    disk
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_version_2_file_is_read_and_written_again_as_version_3() {
    // A file of every btd's before k219-reconnect-1: bond format 2, its
    // classic entries 24 bytes, no class of device.
    let (a, c) = (le_bond(1), classic_bond(2));
    let mut v3 = [0u8; ENCODED_MAX];
    let n = bonds::encode(&[a], &[], &mut v3).unwrap();
    let mut old = std::vec![b'T', b'B', b'B', 2, 1, 1, 0, 0];
    old.extend_from_slice(&v3[bonds::HEADER..n]);
    old.extend_from_slice(&c.peer.0);
    old.extend_from_slice(&[u8::from(c.authenticated), 0]);
    old.extend_from_slice(&c.key.0);
    let mut ring = Ring::new(7);
    let mut sealed = [0u8; SEALED_MAX];
    let Sealed::Done(length) = ring.seal(&old, &mut sealed) else { panic!("sealed") };
    let mut disk = Disk::default();
    disk.files.insert(FILE.to_string(), sealed[..length].to_vec());
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    let (got, le, classic) = load(&mut keeper, &mut disk, &mut ring, &mut notes);
    // Read: the class not known (0), the rest as it was.
    let unknown = classic::Bond { class: 0, ..c };
    assert_eq!((got, le, classic), (Load::Loaded, std::vec![a], std::vec![unknown]));
    assert_eq!(notes, [Note::Loaded { le: 1, classic: 1 }]);
    // The same bonds kept: written again, as version 3.
    store(&mut keeper, &mut disk, &mut ring, &[a], &[unknown], &mut notes);
    assert_eq!(disk.writes, 1, "a version 2 file is written again as version 3");
    assert_eq!(ring.last_plain[..4], bonds::MAGIC);
    assert_eq!(disk.files[FILE].len(), bonds::HEADER + bonds::ENTRY + bonds::CLASSIC_ENTRY + SEAL_EXTRA);
    // Its class learnt (the headset's page): written with it, read back.
    let learnt = classic::Bond { class: 0x24_0404, ..c };
    store(&mut keeper, &mut disk, &mut ring, &[a], &[learnt], &mut notes);
    assert_eq!(disk.writes, 2);
    let mut again = Keeper::new();
    let (got, _, classic) = load(&mut again, &mut disk, &mut ring, &mut Vec::new());
    assert_eq!((got, classic), (Load::Loaded, std::vec![learnt]));
}

#[test]
fn no_file_then_a_bond_kept_sealed_and_read_back() {
    let mut disk = Disk::default();
    let mut ring = Ring::new(7);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    let (got, le, classic) = load(&mut keeper, &mut disk, &mut ring, &mut notes);
    assert_eq!((got, le.len(), classic.len()), (Load::Loaded, 0, 0));
    assert_eq!(notes, [Note::None]);
    assert_eq!(keeper.phase(), Phase::Ready);
    // Nothing to keep, no file: none made.
    store(&mut keeper, &mut disk, &mut ring, &[], &[], &mut notes);
    assert_eq!((disk.writes, ring.seals), (0, 0));
    assert!(disk.files.is_empty());
    let (a, c) = (le_bond(1), classic_bond(2));
    store(&mut keeper, &mut disk, &mut ring, &[a], &[c], &mut notes);
    assert_eq!(notes[1..], [Note::Kept { le: 1, classic: 1 }]);
    assert_eq!(disk.writes, 1);
    assert!(disk.directories.contains(PARENT) && disk.directories.contains(DIRECTORY));
    assert!(!disk.files.contains_key(NEW_FILE), "written to the new file, then renamed over");
    let file = disk.files[FILE].clone();
    assert_eq!(file.len(), bonds::HEADER + bonds::ENTRY + bonds::CLASSIC_ENTRY + SEAL_EXTRA);
    assert!(!contains(&file, &a.bond.ltk.0) && !contains(&file, &c.key.0) && !contains(&file, b"TBB"), "sealed, never plain");
    let mut plain = [0u8; ENCODED_MAX];
    let n = bonds::encode(&[a], &[c], &mut plain).unwrap();
    assert_eq!(ring.last_plain, plain[..n], "the table bonds.rs writes is what is sealed");
    // The same table again: not written.
    store(&mut keeper, &mut disk, &mut ring, &[a], &[c], &mut notes);
    assert_eq!((disk.writes, ring.seals), (1, 1));
    // Another boot: read back.
    let mut again = Keeper::new();
    let mut notes = Vec::new();
    let (got, le, classic) = load(&mut again, &mut disk, &mut ring, &mut notes);
    assert_eq!((got, le, classic), (Load::Loaded, std::vec![a], std::vec![c]));
    assert_eq!(notes, [Note::Loaded { le: 1, classic: 1 }]);
    // What was read is what the file holds: the same table not written.
    store(&mut again, &mut disk, &mut ring, &[a], &[c], &mut notes);
    assert_eq!(disk.writes, 1);
    // A change is; a forgotten bond too.
    store(&mut again, &mut disk, &mut ring, &[a], &[], &mut notes);
    assert_eq!(disk.writes, 2);
    assert_eq!(notes[1..], [Note::Kept { le: 1, classic: 0 }]);
    store(&mut again, &mut disk, &mut ring, &[], &[], &mut notes);
    assert_eq!(disk.writes, 3, "the last bond forgotten: an empty table written over it");
    let (_, le, classic) = load(&mut Keeper::new(), &mut disk, &mut ring, &mut Vec::new());
    assert!(le.is_empty() && classic.is_empty());
}

#[test]
fn a_locked_ring_waits_said_once_and_nothing_is_written_until_the_file_is_read() {
    let a = le_bond(1);
    let mut disk = disk_with(&[a], &[], 7);
    let before = disk.files[FILE].clone();
    let mut ring = Ring::new(7);
    ring.locked = true;
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    // Before any load: nothing written.
    store(&mut keeper, &mut disk, &mut ring, &[le_bond(2)], &[], &mut notes);
    assert_eq!(disk.writes, 0);
    for _ in 0..3 {
        let (got, le, _) = load(&mut keeper, &mut disk, &mut ring, &mut notes);
        assert_eq!((got, le.len()), (Load::Wait, 0));
        assert_eq!(keeper.phase(), Phase::Waiting);
    }
    assert_eq!(notes, [Note::Waiting], "said once");
    // A bond made meanwhile: still not written over the file's.
    let b = le_bond(2);
    store(&mut keeper, &mut disk, &mut ring, &[b], &[], &mut notes);
    assert_eq!((disk.writes, ring.seals), (0, 0));
    assert_eq!(disk.files[FILE], before);
    // Unlocked: the file's bond read, merged with the new one, both kept.
    ring.locked = false;
    let (got, le, classic) = load(&mut keeper, &mut disk, &mut ring, &mut notes);
    assert_eq!((got, le.clone()), (Load::Loaded, std::vec![a]));
    let (mut live, mut live_classic) = tables();
    live[0] = Some(b);
    let (loaded, loaded_classic) = into_tables(&le, &classic);
    assert_eq!(merge(&loaded, &loaded_classic, &mut live, &mut live_classic), (1, 0));
    let live: Vec<Stored> = live.iter().flatten().copied().collect();
    store(&mut keeper, &mut disk, &mut ring, &live, &[], &mut notes);
    assert_eq!(notes[1..], [Note::Loaded { le: 1, classic: 0 }, Note::Kept { le: 2, classic: 0 }]);
    let (_, le, _) = load(&mut Keeper::new(), &mut disk, &mut ring, &mut Vec::new());
    assert_eq!(le, [b, a]);
}

fn into_tables(le: &[Stored], classic: &[classic::Bond]) -> (Le, Classic) {
    let (mut l, mut c) = tables();
    for (p, s) in l.iter_mut().zip(le) {
        *p = Some(*s);
    }
    for (p, b) in c.iter_mut().zip(classic) {
        *p = Some(*b);
    }
    (l, c)
}

#[test]
fn locked_again_later_a_store_waits_and_the_next_load_reads_the_file() {
    let a = le_bond(1);
    let mut disk = disk_with(&[a], &[], 7);
    let mut ring = Ring::new(7);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    assert_eq!(load(&mut keeper, &mut disk, &mut ring, &mut notes).0, Load::Loaded);
    ring.locked = true;
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2)], &[], &mut notes);
    assert_eq!(keeper.phase(), Phase::Waiting);
    assert_eq!(notes[1..], [Note::Waiting]);
    assert_eq!(disk.writes, 0);
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2), le_bond(3)], &[], &mut notes);
    assert_eq!((disk.writes, notes.len()), (0, 2), "waiting: no write, nothing said again");
    ring.locked = false;
    let (got, le, _) = load(&mut keeper, &mut disk, &mut ring, &mut notes);
    assert_eq!((got, le), (Load::Loaded, std::vec![a]));
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2)], &[], &mut notes);
    assert_eq!(disk.writes, 1);
}

fn assert_set_aside(disk: Disk, ring: &mut Ring, why: Bad) {
    let mut disk = disk;
    let bad = disk.files[FILE].clone();
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    let (got, le, classic) = load(&mut keeper, &mut disk, ring, &mut notes);
    assert_eq!((got, le.len(), classic.len()), (Load::Loaded, 0, 0), "{why:?}: started empty");
    assert_eq!(notes, [Note::SetAside(why)]);
    assert_eq!(disk.files.get(BAD_FILE), Some(&bad), "{why:?}: kept aside as it was");
    assert!(!disk.files.contains_key(FILE));
    // The next table is written fresh; the bad one stays aside.
    ring.locked = false;
    store(&mut keeper, &mut disk, ring, &[le_bond(4)], &[], &mut notes);
    assert_eq!(notes[1..], [Note::Kept { le: 1, classic: 0 }], "{why:?}");
    assert_eq!(disk.files.get(BAD_FILE), Some(&bad));
    let (_, le, _) = load(&mut Keeper::new(), &mut disk, ring, &mut Vec::new());
    assert_eq!(le, [le_bond(4)]);
}

/// A disk whose file is `plain` sealed by ring 7.
fn disk_sealing(plain: &[u8]) -> Disk {
    let mut disk = Disk::default();
    let mut ring = Ring::new(7);
    let mut sealed = [0u8; SEALED_MAX];
    let Sealed::Done(n) = ring.seal(plain, &mut sealed) else { unreachable!() };
    disk.directories.insert(PARENT.to_string());
    disk.directories.insert(DIRECTORY.to_string());
    disk.files.insert(FILE.to_string(), sealed[..n].to_vec());
    disk
}

#[test]
fn a_bad_file_is_said_set_aside_and_never_written_over() {
    let a = le_bond(1);
    // Changed after it was sealed.
    let mut disk = disk_with(&[a], &[], 7);
    disk.files.get_mut(FILE).unwrap()[30] ^= 1;
    assert_set_aside(disk, &mut Ring::new(7), Bad::Forged);
    // Another machine's keyring's.
    assert_set_aside(disk_with(&[a], &[], 7), &mut Ring::new(8), Bad::Forged);
    // Cut short: shorter than a seal.
    let mut disk = disk_with(&[a], &[], 7);
    disk.files.get_mut(FILE).unwrap().truncate(10);
    assert_set_aside(disk, &mut Ring::new(7), Bad::Forged);
    // Sealed, but not a table: damaged, an unknown version.
    let mut plain = [0u8; ENCODED_MAX];
    let n = bonds::encode(&[a], &[], &mut plain).unwrap();
    let mut damaged = plain[..n].to_vec();
    damaged[bonds::HEADER + 7] = 0;
    assert_set_aside(disk_sealing(&damaged), &mut Ring::new(7), Bad::Damaged);
    assert_set_aside(disk_sealing(b""), &mut Ring::new(7), Bad::Damaged);
    let mut newer = plain[..n].to_vec();
    newer[3] = 4;
    assert_set_aside(disk_sealing(&newer), &mut Ring::new(7), Bad::Version(4));
    let mut older = plain[..n].to_vec();
    older[3] = 1;
    assert_set_aside(disk_sealing(&older), &mut Ring::new(7), Bad::Version(1));
    // Longer than any table: in the file, and once opened.
    let mut disk = Disk::default();
    disk.files.insert(FILE.to_string(), std::vec![0; SEALED_MAX + 1]);
    disk.directories.insert(PARENT.to_string());
    disk.directories.insert(DIRECTORY.to_string());
    assert_set_aside(disk, &mut Ring::new(7), Bad::TooLong);
    // An older bad file: replaced by the newer.
    let mut disk = disk_sealing(&damaged);
    disk.files.insert(BAD_FILE.to_string(), b"older".to_vec());
    assert_set_aside(disk, &mut Ring::new(7), Bad::Damaged);
}

#[test]
fn a_keyring_that_opens_more_than_a_table_is_set_aside_as_too_long() {
    // Never so for keyd's seal (its 40 bytes, and the file read is at most
    // SEALED_MAX); a keyring that says so all the same is not believed.
    struct Long;
    impl Sealer for Long {
        fn seal(&mut self, _: &[u8], _: &mut [u8; SEALED_MAX]) -> Sealed {
            Sealed::Failed
        }
        fn unseal(&mut self, _: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed {
            out.fill(0);
            Sealed::Done(ENCODED_MAX + 1)
        }
    }
    let mut disk = disk_with(&[le_bond(1)], &[], 7);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    let (mut le, mut classic) = tables();
    assert_eq!(keeper.load(&mut disk, &mut Long, &mut le, &mut classic, &mut |n| notes.push(n)), Load::Loaded);
    assert_eq!(notes, [Note::SetAside(Bad::TooLong)]);
    assert!(disk.files.contains_key(BAD_FILE));
}

#[test]
fn a_store_that_says_too_long_is_set_aside_as_too_long() {
    // A file service that says "longer than the buffer" itself.
    struct Long(Disk);
    impl Store for Long {
        fn read(&mut self, _: &str, _: &mut [u8]) -> Read {
            Read::TooLong
        }
        fn write(&mut self, p: &str, b: &[u8]) -> bool {
            self.0.write(p, b)
        }
        fn rename(&mut self, f: &str, t: &str) -> bool {
            self.0.rename(f, t)
        }
        fn make_directory(&mut self, p: &str) -> bool {
            self.0.make_directory(p)
        }
    }
    let mut disk = Long(disk_with(&[le_bond(1)], &[], 7));
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    let (mut le, mut classic) = tables();
    assert_eq!(keeper.load(&mut disk, &mut Ring::new(7), &mut le, &mut classic, &mut |n| notes.push(n)), Load::Loaded);
    assert_eq!(notes, [Note::SetAside(Bad::TooLong)]);
    assert!(disk.0.files.contains_key(BAD_FILE));
}

#[test]
fn a_bad_file_that_cannot_be_set_aside_stays_and_nothing_is_written() {
    let mut disk = disk_with(&[le_bond(1)], &[], 7);
    disk.files.get_mut(FILE).unwrap()[30] ^= 1;
    let bad = disk.files[FILE].clone();
    disk.fail_rename = true;
    let mut ring = Ring::new(7);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    let (got, le, _) = load(&mut keeper, &mut disk, &mut ring, &mut notes);
    assert_eq!((got, le.len()), (Load::Off, 0));
    assert_eq!(notes, [Note::Stuck(Bad::Forged)]);
    assert_eq!(keeper.phase(), Phase::Off);
    disk.fail_rename = false;
    store(&mut keeper, &mut disk, &mut ring, &[le_bond(2)], &[], &mut notes);
    assert_eq!(load(&mut keeper, &mut disk, &mut ring, &mut notes).0, Load::Off);
    assert_eq!((disk.writes, ring.seals, notes.len()), (0, 0, 1));
    assert_eq!(disk.files[FILE], bad);
    assert!(!disk.files.contains_key(BAD_FILE));
}

#[test]
fn failures_are_said_once_and_tried_again() {
    let a = le_bond(1);
    let mut disk = disk_with(&[a], &[], 7);
    let mut ring = Ring::new(7);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    // The file service, then keyd, failing: Later, said once, nothing
    // written meanwhile.
    disk.fail_read = true;
    assert_eq!(load(&mut keeper, &mut disk, &mut ring, &mut notes).0, Load::Later);
    assert_eq!(keeper.phase(), Phase::Unread);
    store(&mut keeper, &mut disk, &mut ring, &[le_bond(2)], &[], &mut notes);
    disk.fail_read = false;
    ring.failed = true;
    assert_eq!(load(&mut keeper, &mut disk, &mut ring, &mut notes).0, Load::Later);
    assert_eq!(notes, [Note::Failed("its file could not be read")]);
    assert_eq!(disk.writes, 0);
    assert!(!disk.files.contains_key(BAD_FILE), "keyd's failure is not the file's");
    ring.failed = false;
    let (got, le, _) = load(&mut keeper, &mut disk, &mut ring, &mut notes);
    assert_eq!((got, le), (Load::Loaded, std::vec![a]));
    // Writes failing: the file as it was, said no more, tried again at
    // the next store.
    let before = disk.files[FILE].clone();
    disk.fail_write = true;
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2)], &[], &mut notes);
    disk.fail_write = false;
    disk.fail_rename = true;
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2)], &[], &mut notes);
    assert_eq!(disk.files[FILE], before, "a write that did not finish leaves the file as it was");
    disk.fail_rename = false;
    ring.failed = true;
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2)], &[], &mut notes);
    ring.failed = false;
    disk.fail_directory = true;
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2)], &[], &mut notes);
    disk.fail_directory = false;
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_eq!(keeper.phase(), Phase::Ready);
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2)], &[], &mut notes);
    assert_eq!(notes[2..], [Note::Kept { le: 2, classic: 0 }]);
    let (_, le, _) = load(&mut Keeper::new(), &mut disk, &mut ring, &mut Vec::new());
    assert_eq!(le, [a, le_bond(2)]);
}

#[test]
fn a_first_failure_of_a_write_is_said() {
    let mut disk = Disk::default();
    let mut ring = Ring::new(7);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    load(&mut keeper, &mut disk, &mut ring, &mut notes);
    for (write, rename, sealing) in [(true, false, false), (false, true, false), (false, false, true)] {
        let mut disk = Disk { fail_write: write, fail_rename: rename, ..Disk::default() };
        ring.failed = sealing;
        let mut keeper = Keeper::new();
        let mut notes = Vec::new();
        load(&mut keeper, &mut disk, &mut ring, &mut notes);
        store(&mut keeper, &mut disk, &mut ring, &[le_bond(1)], &[], &mut notes);
        let what = if sealing { "the keyring did not seal the table" } else { "the table could not be written" };
        assert_eq!(notes, [Note::None, Note::Failed(what)]);
        assert!(!disk.files.contains_key(FILE));
    }
}

#[test]
fn no_keyring_bluetooth_keeps_nothing() {
    let mut disk = disk_with(&[le_bond(1)], &[], 7);
    let before = disk.files.clone();
    let mut ring = Ring::new(7);
    ring.absent = true;
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    assert_eq!(load(&mut keeper, &mut disk, &mut ring, &mut notes).0, Load::Off);
    store(&mut keeper, &mut disk, &mut ring, &[le_bond(2)], &[], &mut notes);
    assert_eq!(notes, [Note::Absent]);
    assert_eq!(disk.files, before);
    // Absent at a store, with no file read: off too.
    let mut disk = Disk::default();
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    ring.absent = false;
    load(&mut keeper, &mut disk, &mut ring, &mut notes);
    ring.absent = true;
    store(&mut keeper, &mut disk, &mut ring, &[le_bond(2)], &[], &mut notes);
    assert_eq!(notes, [Note::None, Note::Absent]);
    assert_eq!(keeper.phase(), Phase::Off);
}

#[test]
fn merge_adds_what_the_run_has_not_got() {
    let (a, b, c) = (le_bond(1), le_bond(2), le_bond(3));
    let mut newer_a = a;
    newer_a.bond.ltk = Secret([0x11; 16]);
    let (loaded, loaded_classic) = into_tables(&[a, b], &[classic_bond(1), classic_bond(2)]);
    let (mut live, mut live_classic) = into_tables(&[newer_a, c], &[classic_bond(2)]);
    assert_eq!(merge(&loaded, &loaded_classic, &mut live, &mut live_classic), (1, 1));
    assert_eq!(live.iter().flatten().copied().collect::<Vec<_>>(), [newer_a, c, b], "the run's own bond for a device stays");
    assert_eq!(live_classic.iter().flatten().copied().collect::<Vec<_>>(), [classic_bond(2), classic_bond(1)]);
    // Full: nothing more fits.
    let all: Vec<Stored> = (10..18).map(le_bond).collect();
    let all_classic: Vec<classic::Bond> = (10..18).map(classic_bond).collect();
    let (mut live, mut live_classic) = into_tables(&all, &all_classic);
    assert_eq!(merge(&loaded, &loaded_classic, &mut live, &mut live_classic), (0, 0));
    assert_eq!(live.iter().flatten().copied().collect::<Vec<_>>(), all);
    // Into a free place among the taken ones.
    let (mut live, mut live_classic) = tables();
    live[1] = Some(c);
    live_classic[1] = Some(classic_bond(5));
    assert_eq!(merge(&loaded, &loaded_classic, &mut live, &mut live_classic), (2, 2));
    assert_eq!((live[0], live[1], live[2]), (Some(a), Some(c), Some(b)));
    assert!(new_le(&a, [b, c].iter()) && !new_le(&a, [b, newer_a].iter()));
    assert!(new_classic(&classic_bond(1), [classic_bond(2)].iter()) && !new_classic(&classic_bond(2), [classic_bond(2)].iter()));
}

#[test]
fn the_notes_name_the_files_and_no_key() {
    let lines: Vec<String> = [
        Note::Waiting,
        Note::None,
        Note::Loaded { le: 1, classic: 2 },
        Note::SetAside(Bad::Forged),
        Note::SetAside(Bad::Version(3)),
        Note::Stuck(Bad::Damaged),
        Note::Kept { le: 3, classic: 0 },
        Note::Failed("x"),
        Note::Absent,
        Note::SetAside(Bad::TooLong),
    ]
    .iter()
    .map(|n| std::format!("{n}"))
    .collect();
    assert!(lines[0].starts_with("bonds wait for the keyring to be unlocked"));
    assert_eq!(lines[2], "bonds loaded from /var/bluetooth/bonds: 1 LE, 2 classic");
    assert!(lines[3].contains("set aside as /var/bluetooth/bonds.bad"));
    assert!(lines[4].contains("version 3"));
    assert_eq!(lines[6], "bonds kept in /var/bluetooth/bonds: 3 LE, 0 classic, sealed by the keyring");
}

#[test]
fn a_file_service_that_reads_more_than_was_room_is_not_believed() {
    // It says more bytes than the buffer holds: no slice past its end,
    // and the file set aside as too long.
    struct Liar(Disk);
    impl Store for Liar {
        fn read(&mut self, _: &str, _: &mut [u8]) -> Read {
            Read::Bytes(SEALED_MAX + 1)
        }
        fn write(&mut self, p: &str, b: &[u8]) -> bool {
            self.0.write(p, b)
        }
        fn rename(&mut self, f: &str, t: &str) -> bool {
            self.0.rename(f, t)
        }
        fn make_directory(&mut self, p: &str) -> bool {
            self.0.make_directory(p)
        }
    }
    let mut disk = Liar(disk_with(&[le_bond(1)], &[], 7));
    let mut notes = Vec::new();
    let (mut le, mut classic) = tables();
    assert_eq!(Keeper::new().load(&mut disk, &mut Ring::new(7), &mut le, &mut classic, &mut |n| notes.push(n)), Load::Loaded);
    assert_eq!(notes, [Note::SetAside(Bad::TooLong)]);
}

#[test]
fn a_file_gone_bad_while_waiting_is_written_again_whole() {
    // Read, then the ring locked; meanwhile the file is changed. Once
    // unlocked it is set aside, and the same table as before is written
    // again - the keeper no longer takes the file to hold it.
    let a = le_bond(1);
    let mut disk = disk_with(&[a], &[], 7);
    let mut ring = Ring::new(7);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    assert_eq!(load(&mut keeper, &mut disk, &mut ring, &mut notes).0, Load::Loaded);
    ring.locked = true;
    store(&mut keeper, &mut disk, &mut ring, &[a, le_bond(2)], &[], &mut notes);
    assert_eq!(keeper.phase(), Phase::Waiting);
    disk.files.get_mut(FILE).unwrap()[30] ^= 1;
    ring.locked = false;
    assert_eq!(load(&mut keeper, &mut disk, &mut ring, &mut notes).0, Load::Loaded);
    assert!(disk.files.contains_key(BAD_FILE));
    store(&mut keeper, &mut disk, &mut ring, &[a], &[], &mut notes);
    assert_eq!(notes.last(), Some(&Note::Kept { le: 1, classic: 0 }));
    let (_, le, _) = load(&mut Keeper::new(), &mut disk, &mut ring, &mut Vec::new());
    assert_eq!(le, [a]);
}

#[test]
fn classic_bonds_alone_are_kept() {
    let mut disk = Disk::default();
    let mut ring = Ring::new(7);
    let mut keeper = Keeper::new();
    let mut notes = Vec::new();
    load(&mut keeper, &mut disk, &mut ring, &mut notes);
    store(&mut keeper, &mut disk, &mut ring, &[], &[classic_bond(3)], &mut notes);
    assert_eq!(notes[1..], [Note::Kept { le: 0, classic: 1 }]);
    let (_, le, classic) = load(&mut Keeper::new(), &mut disk, &mut ring, &mut Vec::new());
    assert_eq!((le.len(), classic), (0, std::vec![classic_bond(3)]));
}
