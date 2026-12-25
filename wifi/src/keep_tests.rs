//! The networks kept (k218-wifi-1): the table's form, and the keeper's
//! decisions against a file service and keyring made here - a locked
//! ring, a bad file, a failure, nothing written before the file is read.

use super::*;
use alloc::string::{String, ToString};
use alloc::vec;

/// A file service in memory; each call can be made to fail.
#[derive(Default)]
struct Disk {
    files: Vec<(String, Vec<u8>)>,
    read_fails: bool,
    write_fails: bool,
    rename_fails: bool,
    writes: usize,
}

impl Disk {
    fn get(&self, path: &str) -> Option<&Vec<u8>> {
        self.files.iter().find(|(p, _)| p == path).map(|(_, b)| b)
    }

    fn put(&mut self, path: &str, bytes: &[u8]) {
        self.files.retain(|(p, _)| p != path);
        self.files.push((path.to_string(), bytes.to_vec()));
    }
}

impl Store for Disk {
    fn read(&mut self, path: &str, into: &mut [u8]) -> Read {
        if self.read_fails {
            return Read::Failed;
        }
        match self.get(path) {
            None => Read::Missing,
            Some(bytes) if bytes.len() > into.len() => Read::TooLong,
            Some(bytes) => {
                into[..bytes.len()].copy_from_slice(bytes);
                Read::Bytes(bytes.len())
            }
        }
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        if self.write_fails {
            return false;
        }
        self.writes += 1;
        self.put(path, bytes);
        true
    }

    fn rename(&mut self, from: &str, to: &str) -> bool {
        if self.rename_fails {
            return false;
        }
        let Some(bytes) = self.get(from).cloned() else { return false };
        self.files.retain(|(p, _)| p != from);
        self.put(to, &bytes);
        true
    }

    fn make_directory(&mut self, _path: &str) -> bool {
        true
    }
}

/// A keyring: "sealing" is a key byte XORed in and a 40-byte tag of it
/// in front; another key byte is another machine's.
struct Ring {
    key: u8,
    state: Option<Sealed>,
}

impl Ring {
    fn open() -> Ring {
        Ring { key: 0x5a, state: None }
    }
}

impl Sealer for Ring {
    fn seal(&mut self, data: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed {
        if let Some(state) = self.state {
            return state;
        }
        out[..SEAL_EXTRA].fill(self.key);
        for (o, d) in out[SEAL_EXTRA..].iter_mut().zip(data) {
            *o = d ^ self.key;
        }
        Sealed::Done(data.len() + SEAL_EXTRA)
    }

    fn unseal(&mut self, sealed: &[u8], out: &mut [u8; SEALED_MAX]) -> Sealed {
        if let Some(state) = self.state {
            return state;
        }
        if sealed.len() < SEAL_EXTRA || sealed[..SEAL_EXTRA].iter().any(|&b| b != self.key) {
            return Sealed::Forged;
        }
        for (o, s) in out.iter_mut().zip(&sealed[SEAL_EXTRA..]) {
            *o = s ^ self.key;
        }
        Sealed::Done(sealed.len() - SEAL_EXTRA)
    }
}

fn known(ssid: &str, passphrase: &str) -> Known {
    Known { ssid: ssid.as_bytes().to_vec(), passphrase: passphrase.as_bytes().to_vec() }
}

fn table(networks: &[Known]) -> Vec<u8> {
    let mut out = [0u8; ENCODED_MAX];
    let n = encode(networks, &mut out).unwrap();
    out[..n].to_vec()
}

/// The table sealed as Ring::open seals, on the disk.
fn on_disk(networks: &[Known]) -> Disk {
    let mut disk = Disk::default();
    let mut sealed = [0u8; SEALED_MAX];
    let Sealed::Done(n) = Ring::open().seal(&table(networks), &mut sealed) else { panic!() };
    disk.put(FILE, &sealed[..n]);
    disk
}

fn run(keeper: &mut Keeper, disk: &mut Disk, ring: &mut Ring) -> (Load, Vec<Note>) {
    let mut notes = Vec::new();
    let load = keeper.load(disk, ring, &mut |note| notes.push(note));
    (load, notes)
}

fn store(keeper: &mut Keeper, disk: &mut Disk, ring: &mut Ring) -> Vec<Note> {
    let mut notes = Vec::new();
    keeper.store(disk, ring, &mut |note| notes.push(note));
    notes
}

/// What the file holds, unsealed and decoded.
fn file(disk: &Disk) -> Vec<Known> {
    let mut plain = [0u8; SEALED_MAX];
    let Sealed::Done(n) = Ring::open().unseal(disk.get(FILE).unwrap(), &mut plain) else { panic!("not sealed") };
    decode(&plain[..n]).unwrap()
}

#[test]
fn a_table_round_trips_and_a_bad_one_is_refused() {
    let networks = [known("TheTaaJ-sim", "taaj-wifi-test"), known("caf\u{e9}", &"x".repeat(63))];
    let bytes = table(&networks);
    assert_eq!(&bytes[..8], b"TWN\x01\x02\0\0\0");
    assert_eq!(decode(&bytes).unwrap(), networks);
    // Empty, and the largest.
    assert_eq!(decode(&table(&[])).unwrap(), []);
    let most: Vec<Known> = (0..NETWORKS_MAX).map(|n| Known { ssid: vec![b'a' + n as u8; 32], passphrase: vec![b'p'; 63] }).collect();
    assert_eq!(table(&most).len(), ENCODED_MAX);
    assert_eq!(decode(&table(&most)).unwrap().len(), NETWORKS_MAX);
    // More than a table holds, or a network WPA does not allow: not
    // written.
    let mut out = [0u8; ENCODED_MAX];
    let mut too_many = most.clone();
    too_many.push(known("one more", "passphrase"));
    assert_eq!(encode(&too_many, &mut out), None);
    for bad in [known("", "passphrase"), known("short", "seven77"), known("tab", "pass\tphrase")] {
        assert_eq!(encode(&[bad], &mut out), None);
    }
    // Refused, each.
    let mut version = bytes.clone();
    version[3] = 2;
    assert_eq!(decode(&version), Err(Refused::Version(2)));
    let mut cases: Vec<Vec<u8>> = Vec::new();
    cases.push(bytes[..7].to_vec());
    let mut magic = bytes.clone();
    magic[0] = b'X';
    cases.push(magic);
    let mut count = bytes.clone();
    count[4] = 3;
    cases.push(count);
    let mut many = bytes.clone();
    many[4] = NETWORKS_MAX as u8 + 1;
    cases.push(many);
    let mut padding = bytes.clone();
    padding[6] = 1;
    cases.push(padding);
    cases.push([&bytes[..], &[0]].concat());
    cases.push(bytes[..bytes.len() - 1].to_vec());
    // Raw entries: a name twice, an empty name, a passphrase too short.
    let entry = |ssid: &[u8], pass: &[u8]| [&[ssid.len() as u8][..], ssid, &[pass.len() as u8], pass].concat();
    let raw = |entries: &[Vec<u8>]| [&[b'T', b'W', b'N', 1, entries.len() as u8, 0, 0, 0][..], &entries.concat()].concat();
    cases.push(raw(&[entry(b"same", b"passphrase"), entry(b"same", b"passphrase2")]));
    cases.push(raw(&[entry(b"", b"passphrase")]));
    cases.push(raw(&[entry(b"name", b"short")]));
    cases.push(raw(&[entry(&[b'n'; 33], b"passphrase")]));
    for (n, case) in cases.iter().enumerate() {
        assert_eq!(decode(case), Err(Refused::Damaged), "case {n}");
    }
}

#[test]
fn kept_then_loaded_by_the_next_wlan() {
    let (mut disk, mut ring) = (Disk::default(), Ring::open());
    let mut keeper = Keeper::new();
    assert_eq!(run(&mut keeper, &mut disk, &mut ring), (Load::Loaded, vec![Note::None]));
    // Nothing kept: no file made.
    assert!(store(&mut keeper, &mut disk, &mut ring).is_empty());
    assert_eq!(disk.writes, 0);
    assert!(keeper.add(b"TheTaaJ-sim", b"taaj-wifi-test"));
    assert_eq!(store(&mut keeper, &mut disk, &mut ring), [Note::Kept(1)]);
    // Sealed on the disk: no passphrase in the clear; no .new left.
    let sealed = disk.get(FILE).unwrap();
    assert!(!sealed.windows(14).any(|w| w == b"taaj-wifi-test"));
    assert!(disk.get(NEW_FILE).is_none());
    // Unchanged: not written again.
    assert!(store(&mut keeper, &mut disk, &mut ring).is_empty());
    assert_eq!(disk.writes, 1);
    // A new passphrase for it replaces the old.
    assert!(keeper.add(b"TheTaaJ-sim", b"another passphrase"));
    assert_eq!(store(&mut keeper, &mut disk, &mut ring), [Note::Kept(1)]);
    assert_eq!(file(&disk), [known("TheTaaJ-sim", "another passphrase")]);

    // The next start reads it.
    let mut next = Keeper::new();
    assert_eq!(run(&mut next, &mut disk, &mut ring), (Load::Loaded, vec![Note::Loaded(1)]));
    assert_eq!(next.passphrase(b"TheTaaJ-sim"), Some(&b"another passphrase"[..]));
    assert_eq!(next.passphrase(b"elsewhere"), None);
    // Loaded twice: nothing read again.
    assert_eq!(run(&mut next, &mut disk, &mut ring), (Load::Loaded, vec![]));
    // Forgotten: written without it.
    assert!(next.forget(b"TheTaaJ-sim"));
    assert!(!next.forget(b"TheTaaJ-sim"), "not kept now");
    assert_eq!(store(&mut next, &mut disk, &mut ring), [Note::Kept(0)]);
    assert_eq!(file(&disk), []);
}

#[test]
fn a_locked_ring_waits_and_nothing_is_written_before_the_file_is_read() {
    let mut disk = on_disk(&[known("home", "home passphrase"), known("old", "old passphrase"), known("work", "work passphrase")]);
    let mut ring = Ring { state: Some(Sealed::Locked), ..Ring::open() };
    let mut keeper = Keeper::new();
    assert_eq!(run(&mut keeper, &mut disk, &mut ring), (Load::Wait, vec![Note::Waiting]));
    assert_eq!(keeper.phase(), Phase::Waiting);
    // Said once.
    assert_eq!(run(&mut keeper, &mut disk, &mut ring), (Load::Wait, vec![]));
    // Meanwhile: a new passphrase for "home", "old" forgotten, "cafe"
    // joined and kept. Nothing is written yet.
    assert!(keeper.add(b"home", b"new home passphrase"));
    assert!(keeper.forget(b"old"), "maybe in the file");
    assert!(keeper.add(b"cafe", b"cafe passphrase"));
    assert!(store(&mut keeper, &mut disk, &mut ring).is_empty());
    assert_eq!(disk.writes, 0);
    // Unlocked: the file's added to the run's, the run's newer; the
    // forgotten left out; then all written.
    ring.state = None;
    assert_eq!(run(&mut keeper, &mut disk, &mut ring), (Load::Loaded, vec![Note::Loaded(3)]));
    let names: Vec<&[u8]> = keeper.networks().iter().map(|k| k.ssid.as_slice()).collect();
    assert_eq!(names, [&b"home"[..], b"cafe", b"work"]);
    assert_eq!(keeper.passphrase(b"home"), Some(&b"new home passphrase"[..]));
    assert_eq!(store(&mut keeper, &mut disk, &mut ring), [Note::Kept(3)]);
    assert_eq!(file(&disk), [known("home", "new home passphrase"), known("cafe", "cafe passphrase"), known("work", "work passphrase")]);
    // Locked again at a store: waiting, the change kept for later.
    ring.state = Some(Sealed::Locked);
    assert!(keeper.add(b"later", b"later passphrase"));
    assert!(store(&mut keeper, &mut disk, &mut ring).is_empty(), "waiting was said once already");
    assert_eq!(keeper.phase(), Phase::Waiting);
    ring.state = None;
    assert_eq!(run(&mut keeper, &mut disk, &mut ring).0, Load::Loaded);
    assert_eq!(store(&mut keeper, &mut disk, &mut ring), [Note::Kept(4)]);
}

#[test]
fn a_bad_file_is_set_aside_or_left_alone() {
    let good = on_disk(&[known("home", "home passphrase")]);
    let sealed = good.get(FILE).unwrap().clone();
    // Another machine's keyring (or changed): Forged.
    let other = |disk: &mut Disk| {
        let mut ring = Ring { key: 0x77, state: None };
        let mut keeper = Keeper::new();
        let result = run(&mut keeper, disk, &mut ring);
        (keeper, result)
    };
    let mut disk = on_disk(&[known("home", "home passphrase")]);
    let (mut keeper, result) = other(&mut disk);
    assert_eq!(result, (Load::Loaded, vec![Note::SetAside(Bad::Forged)]));
    assert_eq!(disk.get(BAD_FILE), Some(&sealed));
    assert!(disk.get(FILE).is_none());
    // Ready: a network kept now is written (under its own key).
    assert!(keeper.add(b"new", b"new passphrase"));
    assert_eq!(store(&mut keeper, &mut disk, &mut Ring { key: 0x77, state: None }), [Note::Kept(1)]);

    // Damaged, another version, too long: each set aside, said why.
    let seal = |plain: &[u8]| {
        let mut out = [0u8; SEALED_MAX];
        let Sealed::Done(n) = Ring::open().seal(plain, &mut out) else { panic!() };
        out[..n].to_vec()
    };
    let mut version = table(&[known("home", "home passphrase")]);
    version[3] = 9;
    for (bytes, why) in [(seal(b"TWN\x01garbage"), Bad::Damaged), (seal(&version), Bad::Version(9)), (vec![0x5a; SEALED_MAX + 1], Bad::TooLong)] {
        let mut disk = Disk::default();
        disk.put(FILE, &bytes);
        let mut keeper = Keeper::new();
        assert_eq!(run(&mut keeper, &mut disk, &mut Ring::open()), (Load::Loaded, vec![Note::SetAside(why)]));
        assert_eq!(keeper.phase(), Phase::Ready);
    }
    // Cannot be set aside: Off - nothing written this run, the file as
    // it was.
    let mut disk = on_disk(&[known("home", "home passphrase")]);
    disk.rename_fails = true;
    let (mut keeper, result) = other(&mut disk);
    assert_eq!(result, (Load::Off, vec![Note::Stuck(Bad::Forged)]));
    assert!(keeper.add(b"new", b"new passphrase"));
    assert!(store(&mut keeper, &mut disk, &mut Ring::open()).is_empty());
    assert_eq!((disk.get(FILE), disk.writes), (Some(&sealed), 0));
    assert_eq!(run(&mut keeper, &mut disk, &mut Ring::open()), (Load::Off, vec![]));
}

#[test]
fn failures_are_said_once_and_tried_again_and_no_keyring_is_off() {
    let mut disk = on_disk(&[known("home", "home passphrase")]);
    disk.read_fails = true;
    let mut keeper = Keeper::new();
    let (load, notes) = run(&mut keeper, &mut disk, &mut Ring::open());
    assert_eq!((load, keeper.phase()), (Load::Later, Phase::Unread));
    assert!(matches!(notes[..], [Note::Failed(_)]));
    // Not read: a network kept now is not written over the file, which
    // has others.
    assert!(keeper.add(b"cafe", b"cafe passphrase"));
    disk.read_fails = false;
    assert!(store(&mut keeper, &mut disk, &mut Ring::open()).is_empty());
    assert_eq!(disk.writes, 0);
    // keyd failing: Later too, not said again.
    assert_eq!(run(&mut keeper, &mut disk, &mut Ring { state: Some(Sealed::Failed), ..Ring::open() }), (Load::Later, vec![]));
    // Then it works: both kept.
    assert_eq!(run(&mut keeper, &mut disk, &mut Ring::open()), (Load::Loaded, vec![Note::Loaded(1)]));
    assert_eq!(keeper.networks().len(), 2);
    // A store that fails (the seal, then the write) changes nothing on
    // the disk; the next one writes.
    let mut keeper = Keeper::new();
    let mut disk = Disk::default();
    run(&mut keeper, &mut disk, &mut Ring::open());
    keeper.add(b"home", b"home passphrase");
    let notes = store(&mut keeper, &mut disk, &mut Ring { state: Some(Sealed::Failed), ..Ring::open() });
    assert!(matches!(notes[..], [Note::Failed(_)]));
    disk.write_fails = true;
    assert!(store(&mut keeper, &mut disk, &mut Ring::open()).is_empty(), "said once");
    assert!(disk.get(FILE).is_none());
    disk.write_fails = false;
    assert_eq!(store(&mut keeper, &mut disk, &mut Ring::open()), [Note::Kept(1)]);
    // No keyring.wifi: Off, at the load or at a store.
    let mut keeper = Keeper::new();
    let mut disk = on_disk(&[known("home", "home passphrase")]);
    assert_eq!(run(&mut keeper, &mut disk, &mut Ring { state: Some(Sealed::Absent), ..Ring::open() }), (Load::Off, vec![Note::Absent]));
    let mut keeper = Keeper::new();
    let mut disk = Disk::default();
    run(&mut keeper, &mut disk, &mut Ring::open());
    keeper.add(b"home", b"home passphrase");
    assert_eq!(store(&mut keeper, &mut disk, &mut Ring { state: Some(Sealed::Absent), ..Ring::open() }), [Note::Absent]);
    assert_eq!(keeper.phase(), Phase::Off);
}

#[test]
fn what_may_be_kept_and_what_is_said() {
    let mut keeper = Keeper::new();
    assert!(!keeper.add(b"", b"passphrase"));
    assert!(!keeper.add(&[b'n'; 33], b"passphrase"));
    assert!(!keeper.add(b"name", b"short"));
    assert!(!keeper.add(b"name", &[b'p'; 64]));
    for n in 0..NETWORKS_MAX as u8 {
        assert!(keeper.add(&[b'a' + n], b"passphrase"));
    }
    assert!(!keeper.add(b"one more", b"passphrase"), "full");
    assert!(keeper.add(b"a", b"replaced passphrase"), "a new passphrase for one kept fits");
    assert!(passphrase_allowed(b"12345678") && !passphrase_allowed(b"1234567") && !passphrase_allowed("caf\u{e9} au lait".as_bytes()));
    // An open network is kept with no passphrase (k218-wifi-2), and
    // round-trips so; a short one is still refused.
    let mut keeper = Keeper::new();
    assert!(keeper.add(b"library", b"") && keeper.networks()[0].is_open());
    assert!(!known("home", "secret passphrase").is_open());
    let networks = [known("library", ""), known("home", "secret passphrase")];
    let mut out = [0u8; ENCODED_MAX];
    let length = encode(&networks, &mut out).unwrap();
    assert_eq!(decode(&out[..length]).unwrap(), networks);
    assert!(secret_allowed(b"") && !secret_allowed(b"short"));
    // No passphrase in what is said or formatted.
    let shown = alloc::format!("{:?}", known("home", "secret passphrase"));
    assert_eq!(shown, "Known(home)");
    for note in [Note::Waiting, Note::None, Note::Loaded(1), Note::Loaded(2), Note::SetAside(Bad::Version(3)), Note::Stuck(Bad::Forged), Note::Kept(1), Note::Failed("x"), Note::Absent] {
        let text = note.to_string();
        assert!(!text.contains("passphrase ") && !text.is_empty(), "{text}");
    }
    assert_eq!(Note::Loaded(2).to_string(), "2 networks kept, loaded from /var/wifi/networks");
    assert_eq!(Note::Kept(1).to_string(), "1 network kept in /var/wifi/networks, sealed by the keyring");
}
