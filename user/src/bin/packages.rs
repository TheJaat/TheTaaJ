//! packages - /system's service (J99, packagefs): the files of every
//! package in use, shown together, read-only, never unpacked.
//!
//! A package stays one file on the disk, as it was signed:
//! `packages/NAME-X.Y.Z.pkg`; `packages/active` says which are in use
//! (pkg::active). For each one in use this service checks the
//! signature against the keys in `packages/trusted`, under the policy in
//! `packages/policy` (pkgsig-pq-1: Ed25519 alone taken, or only hybrid
//! Ed25519 and ML-DSA-65; pkg::active::POLICY) - reading the whole
//! package once, a piece at a time, never holding it (pkg::stream) -
//! and then shows its files at /system in every program given
//! "packages": fileserver's PackageStore, reading a file's bytes from
//! the package when they are asked for.
//!
//! Publishers (publishers-1, docs/design/publishers.md): a package no
//! system key signed may be signed by a publisher's key, one
//! `packages/publishers` lists and that is trusted now (not expired,
//! not revoked) - hybrid alone. Such a package is held to a third-party
//! app's rules (`taaj::signed::publisher_package`: its publisher's
//! namespace, bin/NAME and apps/NAME.entry and published/NAME/ alone,
//! `uses` within ALLOWED, no system name) and laid after the system's
//! packages, so that it loses every clash; a system package's need is
//! never met by one. Its manifest is marked `published-by P` in GRANTS:
//! the starters cut it by their session, and older ones refuse it. What
//! is trusted is read every round, and a change checks every package
//! again; a publisher's key ending wakes the thread, and until then its
//! files are answered "not found". Each change to the publishers
//! trusted goes on the audit log.
//!
//! Startup handles, from init:
//!   1  the request channel (receive only): the file protocol, as fs
//!      speaks it. Nothing here can be changed, whoever asks.
//!   2  "files.look": the disk's files, to read - the packages, the
//!      list and the keys.
//!   3  "crashes", 4 the hold (see packages.service).
//!   5  "audit.out": the audit log (K113, publishers-1).
//!   6  the kernel's clean-pages handle, if given.
//!
//! The packages are read on a thread of their own. Until the first set
//! is read the tree is empty; pings are answered meanwhile (init's
//! watchdog asks from the start). Then the thread watches `packages`:
//! a new list - `pkg add`, `pkg remove`, an update - is read again, and
//! the tree changed in one step. A package whose file has not changed
//! since it was checked is not checked again, while the keys trusted do
//! not change. Every 30 seconds the list
//! is read again all the same: a watch whose events were lost, or whose
//! file service was started again, misses nothing for long.
//!
//! What is not used, and why, goes on the log: a package not signed by
//! a key trusted, changed since it was signed, not the package its file
//! name says, one whose needs are not in use (and those needing it), or
//! one with a file another has. The rest are used: one bad package does
//! not take the others away.
//!
//! A package's file changed in place after its check (by a program with
//! the disk's files to write) is noticed at the next reading of the
//! list - the watch sees the change at once - and checked again then.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use fileserver::packages::{HeldPackage, Holds, Layer, LayerFile, Source};
use fileserver::protocol::{FileMeta, Kind, Status};
use fileserver::{Attribute, PackageStore, Store};
use pkg::active::{self, Active};
use pkg::stream::Index;
use taaj::files::{open, Event, File, FileError, Files, Watch};
use taaj::sync::Mutex;
use taaj::println;

// The request loop, shared with fs, dev and proc.
#[path = "common/serve.rs"]
mod serve;
// A package checked where it lies, as `pkg` checks it.
#[path = "common/packagefile.rs"]
mod packagefile;

taaj::program!(main);

/// How long the thread waits for a change before reading the list
/// again all the same: 30 seconds.
const AGAIN_TICKS: u64 = 3000;
/// After a change, how long it waits for the rest of it - a package
/// written, then the list - before reading: 0.2 seconds.
const SETTLE_TICKS: u64 = 20;
/// With no `packages` directory to watch, how often it looks for one:
/// 2 seconds. The root is not watched for it - every change anywhere
/// on the disk would wake the thread.
const LOOK_TICKS: u64 = 200;

fn status(error: FileError) -> Status {
    match error {
        FileError::Refused(status) => status,
        FileError::Unreachable(_) => Status::DiskError,
    }
}

/// The package files, opened: each a channel of its own to the file,
/// which follows it through a rename or a removal - a package replaced
/// is read as it was until the new set is in use.
struct Packages {
    files: Vec<Arc<File>>,
    /// Each file's size and change stamp when it was checked
    /// (j29-paged-2): a file held for a paged object is read only while
    /// it is still so (`Held`).
    checked: Vec<(u64, u64)>,
}

/// A package file held for objects paged from one of its files
/// (j29-paged-2): its channel - which follows it through `pkg add`'s
/// rename over it, or a removal, so a replaced package is read as it
/// was - and its size and stamp when checked: written in place since,
/// it is no longer what was signed, and nothing more is read from it.
struct Held {
    file: Arc<File>,
    size: u64,
    stamp: u64,
}

impl HeldPackage for Held {
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.file.read_at(offset, out).map_err(status)
    }
    fn unchanged(&self) -> bool {
        matches!(self.file.stat_timed(), Ok((_, size, stamp, _)) if size == self.size && stamp == self.stamp)
    }
}

impl Source for Packages {
    fn read(&mut self, layer: usize, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        let file = self.files.get(layer).ok_or(Status::DiskError)?;
        file.read_at(offset, out).map_err(status)
    }
}

type Tree = PackageStore<Packages>;

/// What /system shows: the tree, and for each of its layers the time
/// (seconds since 1970) its publisher's key stops being taken, if it is
/// a publisher's and the key has an expiry (publishers-1). A layer past
/// its time is answered "not found" at once - before the thread, which
/// wakes at that time, lays the tree again without it - so a start in
/// between is refused too.
struct Shown {
    tree: Tree,
    ends: Vec<Option<u64>>,
}

impl Shown {
    /// `path` is a file of a layer whose publisher's key has expired.
    fn expired(&self, path: &str) -> bool {
        if self.ends.iter().all(Option::is_none) {
            return false;
        }
        let Ok((layer, _, _)) = self.tree.place(path) else { return false };
        self.ends.get(layer).copied().flatten().is_some_and(|end| now() >= end)
    }

    /// `path`, refused if it is an expired layer's file.
    fn guard(&self, path: &str) -> Result<(), Status> {
        if self.expired(path) {
            Err(Status::NotFound)
        } else {
            Ok(())
        }
    }
}

/// The time of day, seconds since 1970.
fn now() -> u64 {
    taaj::realtime_ns() / 1_000_000_000
}

/// The tree in use, which the thread replaces: every request answered
/// from the tree as it is when it comes. And the files held for paged
/// objects (j29-paged-2: imaged maps a big library paged), which outlive
/// any one tree.
struct Live(Arc<Mutex<Shown>>, Holds<Held>);

impl Store for Live {
    // Not guarded by a publisher's end, as the reads are: a listing (and
    // a stamp, a link) may show an ended publisher's names until the
    // thread wakes at that end and lays the tree without them - its files
    // are "not found" from the moment itself.
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        self.0.lock().tree.list(directory, from, each)
    }
    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        let mut shown = self.0.lock();
        shown.guard(path)?;
        shown.tree.stat(path)
    }
    fn read_only(&self) -> bool {
        true
    }
    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        self.0.lock().tree.stamp(path)
    }
    fn touch(&mut self, name: &str) -> Result<(), Status> {
        self.0.lock().tree.touch(name)
    }
    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        self.0.lock().tree.make_directory(path)
    }
    fn metadata(&mut self, path: &str) -> Result<FileMeta, Status> {
        let mut shown = self.0.lock();
        shown.guard(path)?;
        shown.tree.metadata(path)
    }
    fn read_link(&mut self, path: &str) -> Result<Vec<u8>, Status> {
        let mut shown = self.0.lock();
        shown.guard(path)?;
        shown.tree.read_link(path)
    }
    fn find_link(&mut self, path: &str, last: bool) -> Option<(usize, Vec<u8>)> {
        self.0.lock().tree.find_link(path, last)
    }
    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        let mut shown = self.0.lock();
        shown.guard(name)?;
        shown.tree.read(name, offset, out)
    }
    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        self.0.lock().tree.write(name, offset, data)
    }
    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        self.0.lock().tree.truncate(name, length)
    }
    fn remove(&mut self, name: &str) -> Result<(), Status> {
        self.0.lock().tree.remove(name)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        self.0.lock().tree.rename(from, to)
    }
    // The tree's own: each file's SIGNED_HASH (pkgfs-hash). Not passed
    // on, the trait's default said every file had none, and imaged kept
    // no image and shared no library's pages (night-b19-fix-15).
    fn attributes(&mut self, path: &str) -> Result<Vec<Attribute>, Status> {
        let mut shown = self.0.lock();
        shown.guard(path)?;
        shown.tree.attributes(path)
    }
    // MAP_PAGED of a big file (j29-paged-2): imaged's paged libraries,
    // read from the package as it was checked; never a copy.
    fn holds_files(&self) -> bool {
        true
    }
    fn hold_file(&mut self, path: &str) -> Result<(u64, u64), Status> {
        let held = {
            let mut shown = self.0.lock();
            shown.guard(path)?;
            let (layer, offset, size) = shown.tree.place(path)?;
            let source = shown.tree.source();
            let file = source.files.get(layer).cloned().ok_or(Status::DiskError)?;
            let &(package_size, stamp) = source.checked.get(layer).ok_or(Status::DiskError)?;
            (Held { file, size: package_size, stamp }, offset, size)
        };
        self.1.hold(held.0, held.1, held.2)
    }
    fn read_held(&mut self, id: u64, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.1.read(id, offset, out)
    }
    fn release_hold(&mut self, id: u64) {
        self.1.release(id);
    }
}

/// A package checked, kept while its file stays as it was and the keys
/// taken do not change.
struct Checked {
    size: u64,
    stamp: u64,
    file: Arc<File>,
    layer: Layer,
    index: Index,
    /// Its publisher's name and its key's end, if a publisher signed it
    /// (publishers-1); None for a system package.
    publisher: Option<(String, Option<u64>)>,
    /// The names its menu entries show, lower-cased: a system package's
    /// are never a publisher's too.
    shown: Vec<String>,
}

/// A package's files as a layer of the tree; a link's target read and
/// looked at as `pkg::open` would.
fn layer(index: &Index, file: &File, publisher: Option<&str>) -> Result<Layer, String> {
    let mut files = Vec::with_capacity(index.files.len());
    for entry in &index.files {
        let kind = match entry.kind {
            pkg::Kind::File => Kind::File,
            pkg::Kind::Directory => Kind::Directory,
            pkg::Kind::Link => {
                let mut target = alloc::vec![0u8; entry.size as usize];
                packagefile::read_exactly(file, entry.offset, &mut target)?;
                if !pkg::valid_link_target(&target) {
                    return Err(alloc::format!("{}: a link's target that is not text", entry.path));
                }
                Kind::Symlink
            }
        };
        // Its hash, as signed: /system gives it as SIGNED_HASH (K216).
        files.push(LayerFile { kind, mode: entry.mode, path: entry.path.clone(), offset: entry.offset, size: entry.size, hash: entry.hash });
    }
    // Its manifest, signed with it: /system gives it with each file's
    // hash as GRANTS (J99), what the shell gives a package's program. A
    // publisher's is marked first (publishers-1): a line an older shell
    // or libc refuses, so that they give such a program no names, and a
    // newer one knows to cut them by its session.
    let manifest = match publisher {
        Some(publisher) => alloc::format!("{}{publisher}\n{}", pkg::publishers::MARK, index.manifest),
        None => index.manifest.clone(),
    };
    Ok(Layer { name: index.header.name.clone(), manifest, files })
}

/// A package not used, by its file's size and stamp then - and whether
/// it was for a system name of the disk's (publishers-1): asked again
/// every round, for / and /bin change outside /packages, and an app a
/// file there hid comes back when the file goes. And why, as said: when
/// the keys or the policy change every package is checked again (`stale`),
/// and a refusal for the same reason is not said again (mak-hand-1:
/// packages64-test's "echo hybrid > /packages/policy" said broken's
/// refusal a second time, and the test wants it once).
#[derive(Clone, PartialEq, Eq)]
struct NotUsed {
    size: u64,
    stamp: u64,
    system_name: bool,
    why: String,
    stale: bool,
}

/// What packages are checked against this round (publishers-1): the
/// system's keys and the publishers' taken now, and a digest of each -
/// when one changes, packages are checked again (a key taken out of
/// packages/trusted, or a publisher removed, expired or revoked, no
/// longer leaves its packages shown because their files did not change).
/// Two digests, so that a publisher added does not hash every system
/// package again: the system's keys are tried first, and a change of the
/// publishers' alone cannot change a system package's answer.
struct Keys {
    system: packagefile::Trust,
    publishers: taaj::signed::Publishers,
    system_digest: [u8; 32],
    publishers_digest: [u8; 32],
}

fn keys(files: &Files) -> Keys {
    let system = packagefile::trusted(files, "");
    let publishers = taaj::signed::publishers(files, "", now());
    let mut text: Vec<u8> = alloc::format!("{:?}\n", system.policy).into_bytes();
    for key in &system.keys {
        text.extend_from_slice(&key.id::<crypto::Chosen>());
    }
    let system_digest = crypto::sha2::sha256(&text);
    let mut text = Vec::new();
    for publisher in &publishers.taken {
        text.extend_from_slice(publisher.line().as_bytes());
        text.push(b'\n');
    }
    Keys { system_digest, publishers_digest: crypto::sha2::sha256(&text), system, publishers }
}

/// The packages the list names, each checked - or the one checked
/// before, if its file has not changed since (and the keys have not:
/// the caller empties `cache` and marks `refused` stale when they do). What cannot
/// be used is said on the log and left out. None if the list cannot be
/// read at all: the set in use stays.
///
/// `last`: the last list read, kept here; when the keys changed and the
/// list cannot be read now, the set is checked again from it (the sixth
/// review: else a publisher removed kept its packages shown, and one
/// renewed kept its old end, while the list stayed unreadable).
fn read_set(files: &Files, keys: &Keys, cache: &mut BTreeMap<String, Checked>, refused: &mut BTreeMap<String, NotUsed>, last: &mut Option<Active>, keys_changed: bool) -> Option<Vec<String>> {
    let list = match read_list(files) {
        Some(list) => {
            *last = Some(list.clone());
            list
        }
        // Not if the file service stopped answering since the keys were
        // read: every package would fail to open, and an empty tree be
        // laid until it came back.
        None if keys_changed && answers(files) => {
            let list = last.clone()?;
            println!("[packages] the keys trusted changed: the packages checked again from the last list read");
            list
        }
        None => return None,
    };
    check_set(files, keys, cache, refused, &list)
}

/// Whether the file service answers: any answer, "not found" too.
fn answers(files: &Files) -> bool {
    !matches!(files.stat(active::DIRECTORY), Err(error) if !matches!(error, FileError::Refused(_)))
}

/// The list of packages in use, as `packages/active` says: empty if
/// there is none; None (said on the log) if it cannot be read.
fn read_list(files: &Files) -> Option<Active> {
    let mut text = Vec::new();
    let list = match files.read(active::LIST, |bytes| text.extend_from_slice(bytes)) {
        Ok(_) => match core::str::from_utf8(&text).ok().map(Active::parse) {
            Some(Ok(list)) => list,
            Some(Err(bad)) => {
                println!("[packages] /{}, line {}: not \"NAME X.Y.Z\": the packages in use stay as they were", active::LIST, bad.0);
                return None;
            }
            None => {
                println!("[packages] /{} is not text: the packages in use stay as they were", active::LIST);
                return None;
            }
        },
        // No list: none in use.
        Err(FileError::Refused(Status::NotFound)) => Active::default(),
        Err(error) => {
            println!("[packages] /{}: {}", active::LIST, error.describe());
            return None;
        }
    };
    Some(list)
}

/// Each package of `list` checked (or kept from `cache`): the paths of
/// those that may be used.
fn check_set(files: &Files, keys: &Keys, cache: &mut BTreeMap<String, Checked>, refused: &mut BTreeMap<String, NotUsed>, list: &Active) -> Option<Vec<String>> {
    let mut in_use = Vec::new();
    let mut named = Vec::new();
    for (name, version) in &list.packages {
        let path = active::file(name, *version);
        named.push(path.clone());
        let refuse_for = |refused: &mut BTreeMap<String, NotUsed>, size: u64, stamp: u64, system_name: bool, why: String| {
            // Said once for each file as it is: a package not used is not
            // read again, nor said again, until its file changes.
            let said = match refused.get(&path) {
                None => false,
                // Checked again for new keys: said again only if the
                // reason is new.
                Some(was) if was.stale => was.why == why,
                Some(was) => (was.size, was.stamp) == (size, stamp),
            };
            refused.insert(path.clone(), NotUsed { size, stamp, system_name, why: why.clone(), stale: false });
            if !said {
                println!("[packages] {name} {version}: not used: {why}");
            }
        };
        let refuse = |refused: &mut BTreeMap<String, NotUsed>, size: u64, stamp: u64, why: String| refuse_for(refused, size, stamp, false, why);
        let Ok(file) = files.open(&path, open::READ) else {
            refuse(refused, u64::MAX, u64::MAX, alloc::format!("/{path} is not there"));
            continue;
        };
        let Ok((_, size, stamp, _)) = file.stat_timed() else {
            refuse(refused, u64::MAX, u64::MAX, alloc::format!("/{path} cannot be read"));
            continue;
        };
        let same = cache.get(&path).is_some_and(|kept| kept.size == size && kept.stamp == stamp);
        // A publisher's package's name is held against the disk's
        // system names every round (publishers-1): /, /bin and
        // var/packages change outside /packages, unwatched.
        if same {
            if let Some(why) = cache.get(&path).filter(|kept| kept.publisher.is_some()).and_then(|_| taaj::signed::system_name(files, "", name)) {
                cache.remove(&path);
                refuse_for(refused, size, stamp, true, alloc::format!("{why}: no publisher's package may take it"));
                continue;
            }
        }
        if !same {
            cache.remove(&path);
            if let Some(was) = refused.get(&path).filter(|was| !was.stale && (was.size, was.stamp) == (size, stamp)) {
                if !was.system_name || taaj::signed::system_name(files, "", name).is_some() {
                    continue;
                }
            }
            let (index, signer) = match packagefile::check_either(&file, size, &keys.system, &keys.publishers) {
                Ok(checked) => checked,
                Err(why) => {
                    refuse(refused, size, stamp, why);
                    continue;
                }
            };
            if index.header.name != *name || index.header.version != *version {
                refuse(refused, size, stamp, alloc::format!("/{path} is {} {}", index.header.name, index.header.version));
                continue;
            }
            // A publisher's (publishers-1): held to a third-party app's
            // rules, whoever put it in the list.
            let publisher = match signer {
                packagefile::Signer::System => None,
                packagefile::Signer::Publisher(publisher, end) => {
                    let entry = match packagefile::entry_bytes(&file, &index) {
                        Ok(entry) => entry,
                        Err(why) => {
                            refuse(refused, size, stamp, why);
                            continue;
                        }
                    };
                    if let Err(why) = taaj::signed::publisher_package(files, "", &index, &publisher, entry.as_deref()) {
                        let system_name = taaj::signed::system_name(files, "", name).is_some();
                        refuse_for(refused, size, stamp, system_name, alloc::format!("published by {publisher}: {why}"));
                        continue;
                    }
                    Some((publisher, end))
                }
            };
            let layer = match layer(&index, &file, publisher.as_ref().map(|(name, _)| name.as_str())) {
                Ok(layer) => layer,
                Err(why) => {
                    refuse(refused, size, stamp, why);
                    continue;
                }
            };
            if let Some((publisher, _)) = &publisher {
                println!("[packages] {name} {version}: published by {publisher}");
            }
            let shown = packagefile::entries_shown(&file, &index);
            refused.remove(&path);
            cache.insert(path.clone(), Checked { size, stamp, file: Arc::new(file), layer, index, publisher, shown });
        }
        in_use.push(path);
    }
    refused.retain(|path, _| named.contains(path));
    // Those the list no longer names are let go.
    cache.retain(|path, _| in_use.contains(path));
    Some(in_use)
}

/// A tree of the packages `paths` names, as many as can be used
/// together, and each layer's end (Shown): the system's packages first,
/// then the publishers' (publishers-1) - so that a path both have is
/// always a clash the publisher's loses; a publisher's package a system
/// package needs left out (a system package's need is never met by a
/// publisher's); then those whose needs are not met; then any with a
/// file another has.
fn tree(paths: &[String], cache: &BTreeMap<String, Checked>, stamp: u64) -> Shown {
    let mut checked: Vec<&Checked> = paths.iter().filter_map(|path| cache.get(path)).collect();
    checked.sort_by_key(|kept| kept.publisher.is_some());
    let needed_by_system: Vec<(String, String)> = checked
        .iter()
        .filter(|kept| kept.publisher.is_none())
        .flat_map(|kept| kept.index.header.needs.iter().map(|need| (need.name.clone(), kept.index.header.name.clone())))
        .collect();
    checked.retain(|kept| match (&kept.publisher, needed_by_system.iter().find(|(needed, _)| *needed == kept.index.header.name)) {
        (Some((publisher, _)), Some((_, by))) => {
            println!("[packages] {}: not used: the system's {by} needs a package of that name, and {publisher} published this one", kept.index.header.name);
            false
        }
        _ => true,
    });
    // A publisher's menu entry showing a system package's entry's name
    // (case ignored) is left out: the menu keeps the first of a name,
    // and the sorting may put the publisher's first.
    let system_shown: Vec<&String> = checked.iter().filter(|kept| kept.publisher.is_none()).flat_map(|kept| kept.shown.iter()).collect();
    checked.retain(|kept| match (&kept.publisher, kept.shown.iter().find(|name| system_shown.contains(name))) {
        (Some((publisher, _)), Some(name)) => {
            println!("[packages] {}: not used: its menu entry shows \"{name}\", a system package's entry's name, and {publisher} published it", kept.index.header.name);
            false
        }
        _ => true,
    });
    let headers: Vec<&pkg::Header> = checked.iter().map(|kept| &kept.index.header).collect();
    let (kept, left_out) = pkg::active::usable(&headers);
    for why in left_out {
        let wanted = why.least.map(|least| alloc::format!(" {least} or later")).unwrap_or_default();
        let have = why.have.map(|have| alloc::format!(" (it is {have})")).unwrap_or_default();
        println!("[packages] {}: not used: it needs {}{wanted}, not in use{have}", why.package, why.needs);
    }
    let mut kept: Vec<&Checked> = kept.into_iter().map(|at| checked[at]).collect();
    loop {
        let layers: Vec<Layer> = kept.iter().map(|kept| kept.layer.clone()).collect();
        let source = Packages {
            files: kept.iter().map(|kept| Arc::clone(&kept.file)).collect(),
            checked: kept.iter().map(|kept| (kept.size, kept.stamp)).collect(),
        };
        match PackageStore::new(&layers, source, stamp) {
            Ok(tree) => return Shown { tree, ends: kept.iter().map(|kept| kept.publisher.as_ref().and_then(|(_, end)| *end)).collect() },
            Err(clash) => {
                println!("[packages] {}: not used: /{} is {}'s too", clash.second, clash.path, clash.first);
                kept.retain(|package| package.index.header.name != clash.second);
            }
        }
    }
}

/// The audit log's channel (K113; publishers-1): 0 if none was given.
static AUDIT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Says `line` in the log and the audit log: what the service takes as
/// publishers, whoever changed the list.
fn audit(line: &str) {
    println!("[packages] {line}");
    let channel = AUDIT.load(core::sync::atomic::Ordering::Relaxed);
    if channel != 0 {
        let mut record = alloc::vec![abi::audit::RECORD];
        record.extend_from_slice(alloc::format!("packages: {line}").as_bytes());
        let _ = taaj::send(channel, &record, &[]);
    }
}

/// What changed in the publishers taken, from `was` (None: the first
/// round) to `now`, said once each: a publisher taken, one no longer
/// taken and why, and a list that was not read.
fn say_publishers(was: Option<&taaj::signed::Publishers>, now: &taaj::signed::Publishers) {
    let shown = |p: &pkg::publishers::Publisher| {
        let expires = p.expires.map_or(String::from("never"), pkg::publishers::date_text);
        alloc::format!("{} ({}), expires {expires}, added by {}", p.name, pkg::publishers::hex(&p.id), p.added_by)
    };
    let before = |name: &str| was.and_then(|was| was.taken.iter().find(|p| p.name == name));
    for publisher in &now.taken {
        if before(&publisher.name).is_none_or(|old| old.line() != publisher.line()) {
            audit(&alloc::format!("publisher trusted: {}", shown(publisher)));
        }
    }
    for (publisher, why) in &now.not_taken {
        let said = was.is_some_and(|was| was.not_taken.iter().any(|(old, old_why)| old.line() == publisher.line() && old_why == why));
        if !said {
            audit(&alloc::format!("publisher not trusted: {} - {why}", shown(publisher)));
        }
    }
    // A list that cannot be read says so once below, not each publisher
    // as removed (the code review).
    if let Some(was) = was.filter(|_| now.refused.is_none()) {
        for old in &was.taken {
            let still = now.taken.iter().any(|p| p.name == old.name) || now.not_taken.iter().any(|(p, _)| p.name == old.name);
            if !still {
                audit(&alloc::format!("publisher no longer trusted: {} - removed from /{}", shown(old), pkg::publishers::LIST));
            }
        }
    }
    if now.refused.is_some() && was.is_none_or(|was| was.refused != now.refused) {
        audit(&alloc::format!("no publisher trusted: {}", now.refused.as_deref().unwrap_or_default()));
    }
}

/// The thread: reads the set, puts it in use, and again whenever the
/// directory changes - or a publisher's key in use expires.
fn keep_reading(files: Files, live: Arc<Mutex<Shown>>) {
    // Its private root at the start, not part-way through a later
    // reading of the set: a handle opened after boot64-test's first `ps`
    // is one it counts as left behind (`Files::open_private_root`).
    files.open_private_root();
    let mut cache: BTreeMap<String, Checked> = BTreeMap::new();
    // The packages not used, by file: its size and stamp when it was.
    let mut refused: BTreeMap<String, NotUsed> = BTreeMap::new();
    let mut generation = 1u64;
    let mut said = None;
    // What the tree in use was made of: each package's file, its size
    // and change stamp. A list read again and found the same keeps the
    // tree - and its files' stamps, which `make` compares.
    let mut made_of: Option<Vec<(String, u64, u64)>> = None;
    // The keys of the last round (publishers-1): a change checks every
    // package again.
    let mut last_keys: Option<Keys> = None;
    // The last list read, and whether the tree is still to be laid again
    // for a change of the keys (the sixth review).
    let mut last_list: Option<Active> = None;
    let mut relay = false;
    // When the first publisher's key in the tree in use ends.
    let mut deadline: Option<u64> = None;
    // One watch, kept: made again only when the directory is made, or
    // removed or moved away, or the file service restarted. A watch made
    // every round would leave the service a channel to close each time.
    let mut watch: Option<Watch> = None;
    loop {
        // Watched from before the reading: a change made while it reads
        // is not missed.
        if watch.is_none() {
            watch = files.watch(active::DIRECTORY).ok();
        }
        // The keys are read only while the file service answers, before
        // and after: the reads below take a failure for no key, and keys
        // read in a file service's restart would refuse every package and
        // empty /system until it came back (the code review). A publisher's
        // end is kept meanwhile by the tree's own guard.
        // Any answer counts - "not found" too: a disk with no /packages
        // is laid as no packages, as before (the second code review).
        if !answers(&files) {
            taaj::sleep(LOOK_TICKS);
            continue;
        }
        let keys = keys(&files);
        if !answers(&files) {
            taaj::sleep(LOOK_TICKS);
            continue;
        }
        say_publishers(last_keys.as_ref().map(|was| &was.publishers), &keys.publishers);
        // The keys changed: packages checked again, and the tree laid
        // again even if its files did not change - a publisher's new
        // expiry, or name, is the new tree's (the fifth review). The
        // system's keys changed: every package; the publishers' alone:
        // the publishers' packages, and those refused (one may be a new
        // publisher's now).
        let system_changed = last_keys.as_ref().is_some_and(|was| was.system_digest != keys.system_digest);
        let keys_changed = system_changed || last_keys.as_ref().is_some_and(|was| was.publishers_digest != keys.publishers_digest);
        if system_changed {
            cache.clear();
        } else if keys_changed {
            cache.retain(|_, kept| kept.publisher.is_none());
        }
        if keys_changed {
            refused.values_mut().for_each(|was| was.stale = true);
        }
        // Laid again until a tree is, once the keys changed.
        relay |= keys_changed;
        let read = read_set(&files, &keys, &mut cache, &mut refused, &mut last_list, relay).filter(|paths| {
            let now: Vec<(String, u64, u64)> = paths.iter().filter_map(|path| cache.get(path).map(|kept| (path.clone(), kept.size, kept.stamp))).collect();
            let changed = relay || made_of.as_ref() != Some(&now);
            made_of = Some(now);
            changed
        });
        last_keys = Some(keys);
        if let Some(paths) = read {
            generation += 1;
            let shown = tree(&paths, &cache, generation);
            relay = false;
            // When the first publisher's key in the tree ends: woken then.
            deadline = shown.ends.iter().flatten().copied().min();
            let names: Vec<String> = shown
                .tree
                .packages()
                .iter()
                .filter_map(|name| cache.values().find(|kept| kept.index.header.name == *name))
                .map(|kept| alloc::format!("{} {}", kept.index.header.name, kept.index.header.version))
                .collect();
            let summary = if names.is_empty() { String::from("none") } else { names.join(", ") };
            *live.lock() = shown;
            if said.as_ref() != Some(&summary) {
                println!("[packages] in use at /system: {summary}");
                said = Some(summary);
            }
        }
        // The wait: AGAIN_TICKS, or until the first key in use ends.
        let wait = deadline.map_or(AGAIN_TICKS, |end| end.saturating_sub(now()).saturating_mul(abi::TICKS_PER_SECOND).clamp(abi::TICKS_PER_SECOND, AGAIN_TICKS));
        let Some(watching) = watch.as_ref() else {
            taaj::sleep(LOOK_TICKS.min(wait));
            continue;
        };
        let start = taaj::ticks();
        match watching.next(wait) {
            Some(event) => {
                // The rest of the change: a package, then its list.
                let mut gone = itself_gone(&event);
                while let Some(event) = watching.next(SETTLE_TICKS) {
                    gone |= itself_gone(&event);
                }
                if gone {
                    watch = None;
                }
            }
            // Nothing for the whole wait: read again all the same. Back
            // sooner with nothing: the service is gone - watch anew.
            None if taaj::ticks().saturating_sub(start) >= wait => {}
            None => {
                watch = None;
                taaj::sleep(SETTLE_TICKS);
            }
        }
    }
}

/// Whether the event says the watched directory itself went: removed,
/// or moved away.
fn itself_gone(event: &Event) -> bool {
    matches!(event, Event::Removed(name) | Event::Renamed(name, _) if name.is_empty())
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[packages] started without a request channel");
        return 1;
    };
    let Some(look) = taaj::startup_handle(1) else {
        println!("[packages] started without the disk's files");
        return 1;
    };
    let empty = PackageStore::new(&[], Packages { files: Vec::new(), checked: Vec::new() }, 1).expect("no layers, no clash");
    let live = Arc::new(Mutex::new(Shown { tree: empty, ends: Vec::new() }));
    // The audit log (K113), the fifth handle: the publishers it takes are
    // said there (publishers-1).
    if let Some(audit) = taaj::startup_handle(4) {
        AUDIT.store(audit, core::sync::atomic::Ordering::Relaxed);
    }
    let kept = Arc::clone(&live);
    if taaj::thread::spawn(move || keep_reading(Files::new(look), kept)).is_err() {
        println!("[packages] no thread to read the packages on");
        return 2;
    }
    // The kernel's clean-pages handle (clean-pager-1), the sixth, after
    // the audit log's: big files - rustc's libraries - paged (MAP_PAGED).
    serve::clean_right("packages", taaj::startup_handle(5), true);
    println!("[packages] ready: /system, read-only");
    serve::serve("packages", &mut Live(live, Holds::default()), requests, None)
}
