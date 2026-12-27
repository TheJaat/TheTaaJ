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
//! Startup handles, from init:
//!   1  the request channel (receive only): the file protocol, as fs
//!      speaks it. Nothing here can be changed, whoever asks.
//!   2  "files.look": the disk's files, to read - the packages, the
//!      list and the keys.
//!
//! The packages are read on a thread of their own. Until the first set
//! is read the tree is empty; pings are answered meanwhile (init's
//! watchdog asks from the start). Then the thread watches `packages`:
//! a new list - `pkg add`, `pkg remove`, an update - is read again, and
//! the tree changed in one step. A package whose file has not changed
//! since it was checked is not checked again. Every 30 seconds the list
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

/// The tree in use, which the thread replaces: every request answered
/// from the tree as it is when it comes. And the files held for paged
/// objects (j29-paged-2: imaged maps a big library paged), which outlive
/// any one tree.
struct Live(Arc<Mutex<Tree>>, Holds<Held>);

impl Store for Live {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        self.0.lock().list(directory, from, each)
    }
    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        self.0.lock().stat(path)
    }
    fn read_only(&self) -> bool {
        true
    }
    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        self.0.lock().stamp(path)
    }
    fn touch(&mut self, name: &str) -> Result<(), Status> {
        self.0.lock().touch(name)
    }
    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        self.0.lock().make_directory(path)
    }
    fn metadata(&mut self, path: &str) -> Result<FileMeta, Status> {
        self.0.lock().metadata(path)
    }
    fn read_link(&mut self, path: &str) -> Result<Vec<u8>, Status> {
        self.0.lock().read_link(path)
    }
    fn find_link(&mut self, path: &str, last: bool) -> Option<(usize, Vec<u8>)> {
        self.0.lock().find_link(path, last)
    }
    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.0.lock().read(name, offset, out)
    }
    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        self.0.lock().write(name, offset, data)
    }
    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        self.0.lock().truncate(name, length)
    }
    fn remove(&mut self, name: &str) -> Result<(), Status> {
        self.0.lock().remove(name)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        self.0.lock().rename(from, to)
    }
    // The tree's own: each file's SIGNED_HASH (pkgfs-hash). Not passed
    // on, the trait's default said every file had none, and imaged kept
    // no image and shared no library's pages (night-b19-fix-15).
    fn attributes(&mut self, path: &str) -> Result<Vec<Attribute>, Status> {
        self.0.lock().attributes(path)
    }
    // MAP_PAGED of a big file (j29-paged-2): imaged's paged libraries,
    // read from the package as it was checked; never a copy.
    fn holds_files(&self) -> bool {
        true
    }
    fn hold_file(&mut self, path: &str) -> Result<(u64, u64), Status> {
        let held = {
            let mut tree = self.0.lock();
            let (layer, offset, size) = tree.place(path)?;
            let source = tree.source();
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

/// A package checked, kept while its file stays as it was.
struct Checked {
    size: u64,
    stamp: u64,
    file: Arc<File>,
    layer: Layer,
    index: Index,
}

/// A package's files as a layer of the tree; a link's target read and
/// looked at as `pkg::open` would.
fn layer(index: &Index, file: &File) -> Result<Layer, String> {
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
    // hash as GRANTS (J99), what the shell gives a package's program.
    Ok(Layer { name: index.header.name.clone(), manifest: index.manifest.clone(), files })
}

/// The packages the list names, each checked - or the one checked
/// before, if its file has not changed since. What cannot be used is
/// said on the log and left out. None if the list cannot be read at
/// all: the set in use stays.
fn read_set(files: &Files, cache: &mut BTreeMap<String, Checked>, refused: &mut BTreeMap<String, (u64, u64)>) -> Option<Vec<String>> {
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
    // The keys, read when a package is to be checked: a list read again
    // and found the same - most of them - reads none.
    let mut keys: Option<packagefile::Trust> = None;
    let mut in_use = Vec::new();
    let mut named = Vec::new();
    for (name, version) in &list.packages {
        let path = active::file(name, *version);
        named.push(path.clone());
        let refuse = |refused: &mut BTreeMap<String, (u64, u64)>, size: u64, stamp: u64, why: String| {
            // Said once for each file as it is: a package not used is not
            // read again, nor said again, until its file changes.
            if refused.insert(path.clone(), (size, stamp)) != Some((size, stamp)) {
                println!("[packages] {name} {version}: not used: {why}");
            }
        };
        let Ok(file) = files.open(&path, open::READ) else {
            refuse(refused, u64::MAX, u64::MAX, alloc::format!("/{path} is not there"));
            continue;
        };
        let Ok((_, size, stamp, _)) = file.stat_timed() else {
            refuse(refused, u64::MAX, u64::MAX, alloc::format!("/{path} cannot be read"));
            continue;
        };
        let same = cache.get(&path).is_some_and(|kept| kept.size == size && kept.stamp == stamp);
        if !same {
            cache.remove(&path);
            if refused.get(&path) == Some(&(size, stamp)) {
                continue;
            }
            let keys = keys.get_or_insert_with(|| packagefile::trusted(files, ""));
            let index = match packagefile::check(&file, size, keys) {
                Ok(index) => index,
                Err(why) => {
                    refuse(refused, size, stamp, why);
                    continue;
                }
            };
            if index.header.name != *name || index.header.version != *version {
                refuse(refused, size, stamp, alloc::format!("/{path} is {} {}", index.header.name, index.header.version));
                continue;
            }
            let layer = match layer(&index, &file) {
                Ok(layer) => layer,
                Err(why) => {
                    refuse(refused, size, stamp, why);
                    continue;
                }
            };
            refused.remove(&path);
            cache.insert(path.clone(), Checked { size, stamp, file: Arc::new(file), layer, index });
        }
        in_use.push(path);
    }
    refused.retain(|path, _| named.contains(path));
    // Those the list no longer names are let go.
    cache.retain(|path, _| in_use.contains(path));
    Some(in_use)
}

/// A tree of the packages `paths` names, as many as can be used
/// together: those whose needs are not met left out, then any with a
/// file another has.
fn tree(paths: &[String], cache: &BTreeMap<String, Checked>, stamp: u64) -> Tree {
    let checked: Vec<&Checked> = paths.iter().filter_map(|path| cache.get(path)).collect();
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
            Ok(tree) => return tree,
            Err(clash) => {
                println!("[packages] {}: not used: /{} is {}'s too", clash.second, clash.path, clash.first);
                kept.retain(|package| package.index.header.name != clash.second);
            }
        }
    }
}

/// The thread: reads the set, puts it in use, and again whenever the
/// directory changes.
fn keep_reading(files: Files, live: Arc<Mutex<Tree>>) {
    // Its private root at the start, not part-way through a later
    // reading of the set: a handle opened after boot64-test's first `ps`
    // is one it counts as left behind (`Files::open_private_root`).
    files.open_private_root();
    let mut cache: BTreeMap<String, Checked> = BTreeMap::new();
    // The packages not used, by file: its size and stamp when it was.
    let mut refused: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut generation = 1u64;
    let mut said = None;
    // What the tree in use was made of: each package's file, its size
    // and change stamp. A list read again and found the same keeps the
    // tree - and its files' stamps, which `make` compares.
    let mut made_of: Option<Vec<(String, u64, u64)>> = None;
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
        let read = read_set(&files, &mut cache, &mut refused).filter(|paths| {
            let now: Vec<(String, u64, u64)> = paths.iter().filter_map(|path| cache.get(path).map(|kept| (path.clone(), kept.size, kept.stamp))).collect();
            let changed = made_of.as_ref() != Some(&now);
            made_of = Some(now);
            changed
        });
        if let Some(paths) = read {
            generation += 1;
            let tree = tree(&paths, &cache, generation);
            let names: Vec<String> = tree
                .packages()
                .iter()
                .filter_map(|name| cache.values().find(|kept| kept.index.header.name == *name))
                .map(|kept| alloc::format!("{} {}", kept.index.header.name, kept.index.header.version))
                .collect();
            let summary = if names.is_empty() { String::from("none") } else { names.join(", ") };
            *live.lock() = tree;
            if said.as_ref() != Some(&summary) {
                println!("[packages] in use at /system: {summary}");
                said = Some(summary);
            }
        }
        let Some(watching) = watch.as_ref() else {
            taaj::sleep(LOOK_TICKS);
            continue;
        };
        let start = taaj::ticks();
        match watching.next(AGAIN_TICKS) {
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
            None if taaj::ticks().saturating_sub(start) >= AGAIN_TICKS => {}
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
    let live = Arc::new(Mutex::new(empty));
    let kept = Arc::clone(&live);
    if taaj::thread::spawn(move || keep_reading(Files::new(look), kept)).is_err() {
        println!("[packages] no thread to read the packages on");
        return 2;
    }
    // The kernel's clean-pages handle (clean-pager-1), the fifth, after
    // the hold: big files - rustc's libraries - paged (MAP_PAGED).
    serve::clean_right("packages", taaj::startup_handle(4), true);
    println!("[packages] ready: /system, read-only");
    serve::serve("packages", &mut Live(live, Holds::default()), requests, None)
}
