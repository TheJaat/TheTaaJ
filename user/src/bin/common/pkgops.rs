//! The packages in use, changed (J99, J101, J102): `pkg`'s code for
//! adding, removing, fetching and updating, shared with the Software
//! window's service, `softwared` (appstore-1,
//! docs/design/software-window.md) - one implementation of every
//! change, whoever asks for it.
//!
//! Moved here from `pkg.rs` unchanged in what it does, but for three
//! things the Software window's design review found:
//!
//! - **One change at a time** (`lock`): every change holds the file
//!   service's write lock on `/packages/lock` (`pkgdisk::LOCK`), from
//!   before it reads the set in use until its clean-up is done - `pkg`,
//!   `softwared` and `pkgboot` alike. Two changes at once each read the
//!   list, and the second's RENAME undid the first's; and one's
//!   `switch::collect` could remove the other's package between its copy
//!   and its switch. The lock is let go when its holder's channel closes
//!   - a crash too.
//! - **Fetched into /packages, checked there** (`fetch_and_add`): a
//!   package was fetched into /tmp, checked through one open file and
//!   copied by its path again - and an administrator's /tmp is the whole
//!   temporary file service, which a program given `tmp` there can
//!   write. Now each goes straight to `/packages/NAME-X.Y.Z.pkg.part`,
//!   which only the disk's writer can touch, is checked there and
//!   renamed: the bytes checked are the bytes put in use. `pkg add`'s
//!   files too are copied first and checked as copied.
//! - **An update's record tidied** (`tidy`): an update writes its record
//!   and takes a snapshot before it fetches; cut off before its switch,
//!   both stayed, and the next update removed the record and so lost
//!   the snapshot's name for good. A record with no set kept is now
//!   let go with its snapshot first.
//!
//! What it says goes to a [`Report`]: `pkg` prints it, as it always
//! has; `softwared` answers it as progress. What fails is a
//! [`Failure`]: whether the repository could not be reached, something
//! did not check, or the change could not be made.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use fileserver::protocol::{self, Status};
use pkg::active::{self, Active};
use pkg::fetch::{Download, Source};
use pkg::record::{self, Record};
use pkg::repo::{self, Index, Listed, Seen};
use pkg::signature::PublicKey;
use pkg::switch;
use pkg::{Header, Version};
use taaj::files::{open, FileError, Files};

use super::https;
use super::packagefile;
use super::pkgdisk::{at_root, Lock, OnDisk};

/// Where what a change says goes.
pub trait Report {
    /// A line of what was done, as `pkg` prints it after "pkg: ".
    fn say(&mut self, line: &str);
    /// A line of what went wrong but did not stop it.
    fn warn(&mut self, line: &str);
    /// A package being fetched: `done` of its `total` bytes.
    fn progress(&mut self, _step: &str, _done: u64, _total: u64) {}
}

/// Why a change was not made. Nothing was changed, whichever.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The repository could not be reached, or stopped answering.
    Unreachable(String),
    /// Something did not check: a signature, a hash, an index's
    /// sequence or expiry, a description.
    Refused(String),
    /// The change could not be made: needs, the disk, a name not in use.
    Failed(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Unreachable(why) | Failure::Refused(why) | Failure::Failed(why) => f.write_str(why),
        }
    }
}

impl From<Failure> for String {
    fn from(failure: Failure) -> String {
        alloc::format!("{failure}")
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Failure {
        Failure::Failed(why)
    }
}

/// A check a change's caller makes of each package before it is put in
/// use, beside its signature: the whole checked index - its header, its
/// manifest, its files (what they carry, the design review's). `softwared`
/// holds each to the repository's description of it.
pub type Vet<'a> = &'a dyn Fn(&pkg::stream::Index) -> Result<(), String>;

/// How long a change waits for another's, at most: `pkg` until it is
/// interrupted (Ctrl+C), `softwared` - which does one change at a time,
/// and must go on answering - for `seconds`.
// `pkg` waits one way, `softwared` the other: each binary builds one.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum Patience {
    Interruptible,
    Seconds(u64),
}

/// The lock every change holds (`pkgdisk::lock`), waited for - and said
/// - if another holds it. (Users' views never show it: every session's
/// view is opened with `etc/private` listing it, `session::names`.)
pub fn lock(files: &Files, patience: Patience, report: &mut dyn Report) -> Result<Lock, Failure> {
    const WAITING: &str = "waiting for another change to the packages";
    match patience {
        Patience::Interruptible => super::pkgdisk::lock(files, &mut || report.say(WAITING), &mut || true).map_err(|why| Failure::Failed(alloc::format!("{why} (waiting for another change to the packages)"))),
        Patience::Seconds(seconds) => {
            for waited in 0..=seconds {
                if let Some(held) = super::pkgdisk::try_lock(files).map_err(|error| Failure::Failed(error.why))? {
                    return Ok(held);
                }
                if waited == 0 {
                    report.say(WAITING);
                }
                // Said as seconds, with no total: a progress of bytes it is
                // not (code review round 1 - it was shown, and spoken, as
                // a download).
                report.progress(&alloc::format!("{WAITING} ({waited} s of at most {seconds})"), 0, 0);
                if waited < seconds {
                    taaj::sleep(abi::TICKS_PER_SECOND);
                }
            }
            Err(Failure::Failed(alloc::format!("another change has held the packages for {} minutes: try again later", seconds / 60)))
        }
    }
}

/// The list in use: empty if there is none yet.
pub fn read_list(files: &Files) -> Result<Active, String> {
    let mut text = Vec::new();
    match files.read(&at_root(active::LIST), |bytes| text.extend_from_slice(bytes)) {
        Ok(_) => {}
        Err(FileError::Refused(Status::NotFound)) => return Ok(Active::default()),
        Err(error) => return Err(alloc::format!("/{}: {}", active::LIST, error.describe())),
    }
    let text = core::str::from_utf8(&text).map_err(|_| alloc::format!("/{} is not text", active::LIST))?;
    Active::parse(text).map_err(|bad| alloc::format!("/{}, line {}: not \"NAME X.Y.Z\"", active::LIST, bad.0))
}

/// What a package in use says it is, from the front of its file - not
/// checked: for saying, never for trusting.
pub fn peek(files: &Files, name: &str, version: Version) -> Result<Header, String> {
    let path = at_root(&active::file(name, version));
    let mut front = Vec::new();
    let _ = files.read_from(&path, 0, |bytes| front.extend_from_slice(bytes)).map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
    pkg::peek_header(&front).map_err(|error| alloc::format!("{path}: {error}"))
}

/// `list` put in use (pkg::switch): with `keep`, an update, the set it
/// replaces kept. Then the package files no list names are removed.
fn put_in_use(files: &Files, list: &Active, keep: bool, report: &mut dyn Report) -> Result<(), String> {
    switch::switch(&mut OnDisk(files), list, keep)?;
    // In use now: a clean-up that fails is said, and left for the next.
    if let Err(why) = switch::collect(&mut OnDisk(files)) {
        report.warn(&alloc::format!("in use, but the old packages are not removed: {why}"));
    }
    Ok(())
}

/// The publisher whose key the package in use as `name` at `version`
/// says signed it - its signature block's key id, unchecked - if one in
/// `publishers` (the list as it is, expired ones too). For keeping the
/// system's choices (what an update fetches, what meets a system
/// package's need) off publishers' packages (publishers-1's second
/// review): a package that claims a publisher's key and does not check
/// is shown by no one either way. Reads the last BLOCK bytes only.
/// (publishers-1's, moved here from pkg.rs beside appstore-1's
/// operations when mak-hand-1 put the two together.)
#[allow(dead_code)] // `pkg list`'s; softwared says nothing of publishers yet
pub fn claimed_publisher(files: &Files, publishers: &pkg::publishers::List, name: &str, version: Version) -> Option<String> {
    if publishers.publishers.is_empty() {
        return None;
    }
    let id = claimed_id(files, name, version)?;
    publishers.publishers.iter().find(|publisher| publisher.id == id).map(|publisher| publisher.name.clone())
}

/// The key id the package in use as `name` at `version` claims, unchecked.
pub fn claimed_id(files: &Files, name: &str, version: Version) -> Option<[u8; 32]> {
    let file = files.open(&at_root(&active::file(name, version)), open::READ).ok()?;
    let size = file.size().ok()?;
    let mut tail = alloc::vec![0u8; pkg::signature::BLOCK];
    packagefile::read_exactly(&file, size.checked_sub(tail.len() as u64)?, &mut tail).ok()?;
    pkg::signature::claimed_id(&tail)
}

/// The names in `list` whose packages are not the system's: their
/// signature blocks claim no key the system trusts (a publisher's, one
/// removed, or anyone's) - never counted for the system's choices
/// (publishers-1's third review: a removed publisher's package left in
/// use was taken for the system's).
pub fn published_in_use(files: &Files, list: &Active) -> Vec<String> {
    let system: Vec<[u8; 32]> = packagefile::trusted(files, "/").keys.iter().map(|key| key.id::<crypto::Chosen>()).collect();
    list.packages.iter().filter(|(name, version)| claimed_id(files, name, *version).is_none_or(|id| !system.contains(&id))).map(|(name, _)| name.clone()).collect()
}

/// `list` as the system sees it: without the publishers' packages.
pub fn system_only(list: &Active, published: &[String]) -> Active {
    Active { packages: list.packages.iter().filter(|(name, _)| !published.contains(name)).cloned().collect() }
}

/// The names in use an update takes from `index`: those it has newer
/// versions of (`repo::newer`), and every one a publisher's package
/// holds that the index has - the system's to take, whatever the
/// versions (publishers-1's second review: a publisher never keeps a
/// system package or its update out by taking its name first).
#[allow(dead_code)] // `pkg update`'s; softwared's update names its packages itself
pub fn newer(files: &Files, index: &Index, list: &Active) -> Vec<String> {
    let published = published_in_use(files, list);
    list.packages.iter().filter(|(name, version)| index.find(name).is_some_and(|listed| listed.version > *version || published.contains(name))).map(|(name, _)| name.clone()).collect()
}

/// Who signed the package in use as `name` at `version`: its file
/// checked as the service checks it - the signer's key, and its
/// publisher's name if a publisher's. None if it does not check now.
fn signer_in_use(files: &Files, keys: &packagefile::Trust, publishers: &taaj::signed::Publishers, name: &str, version: Version) -> Option<(pkg::PublicKey, Option<String>)> {
    let path = at_root(&active::file(name, version));
    let file = files.open(&path, open::READ).ok()?;
    let size = file.size().ok()?;
    let (index, signer) = packagefile::check_either(&file, size, keys, publishers).ok()?;
    Some((index.signer, match signer {
        packagefile::Signer::System => None,
        packagefile::Signer::Publisher(publisher, _) => Some(publisher),
    }))
}

/// A publisher's package checked as the packages service will check it
/// (publishers-1), and against what is in use: its own rules
/// (`taaj::signed::publisher_package`); continuity - a name in use, or
/// kept by an update, is replaced only by a package the same key signed,
/// never an older version; no system package in use needs its name.
fn publisher_add(files: &Files, keys: &packagefile::Trust, publishers: &taaj::signed::Publishers, file: &taaj::files::File, index: &pkg::stream::Index, publisher: &str) -> Result<(), String> {
    let entry = packagefile::entry_bytes(file, index)?;
    taaj::signed::publisher_package(files, "/", index, publisher, entry.as_deref())?;
    let clear = |which: &str, name: &str| if which == "in use" { alloc::format!("pkg remove {name}") } else { String::from("pkg confirm") };
    let name = &index.header.name;
    let list = read_list(files)?;
    let kept = switch::read(&mut OnDisk(files), switch::PREVIOUS).ok().flatten().unwrap_or_default();
    for (set, which) in [(&list, "in use"), (&kept, "kept by an update")] {
        let Some(version) = set.version(name) else { continue };
        match signer_in_use(files, keys, publishers, name, version) {
            Some((key, _)) if key == index.signer => {
                if which == "in use" && index.header.version < version {
                    return Err(alloc::format!("{name} {version} is in use: a publisher's package is never replaced by an older version (pkg remove {name} first)"));
                }
            }
            Some((_, None)) => return Err(alloc::format!("{name} {version} {which} is the system's: no publisher's package replaces it")),
            // What clears it: the list in use, `pkg remove`; the set an
            // update kept, `pkg confirm` (the code review).
            Some((_, Some(other))) => return Err(alloc::format!("{name} {version} {which} was published by {other}: only the key that signed it may replace it ({})", clear(which, name))),
            None => return Err(alloc::format!("{name} {version} {which} does not check now: {} first", clear(which, name))),
        }
    }
    for (other, version) in &list.packages {
        let needs_it = peek(files, other, *version).is_ok_and(|header| header.needs.iter().any(|need| need.name == *name));
        if needs_it && signer_in_use(files, keys, publishers, other, *version).is_some_and(|(_, publisher)| publisher.is_none()) {
            return Err(alloc::format!("the system's {other} needs a package named {name}: a publisher's never meets a system package's need"));
        }
    }
    Ok(())
}

/// Whether every package of `list` would have what it needs: `added`
/// as given, the others as their files say. `published`: the names of
/// `list` and `added` a publisher's package holds - a system package's
/// need is never met by one (the service leaves such a package out), so
/// the system's packages are held to it among themselves too.
fn needs_met(files: &Files, list: &Active, added: &[Header], published: &[String]) -> Result<(), String> {
    let mut headers: Vec<Header> = added.to_vec();
    for (name, version) in &list.packages {
        if !added.iter().any(|header| header.name == *name) {
            headers.push(peek(files, name, *version)?);
        }
    }
    let all: Vec<&Header> = headers.iter().collect();
    let system: Vec<&Header> = headers.iter().filter(|header| !published.contains(&header.name)).collect();
    match active::unmet(&all).or_else(|| active::unmet(&system)) {
        None => Ok(()),
        Some(why) => {
            let wanted = why.least.map(|least| alloc::format!(" {least} or later")).unwrap_or_default();
            let have = why.have.map(|have| alloc::format!(" ({have} is)")).unwrap_or_else(|| String::from(", which is not in use"));
            Err(alloc::format!("{} needs {}{wanted}{have}", why.package, why.needs))
        }
    }
}

/// `from` copied to `to`, a megabyte a request (as `cp` copies).
fn copy(files: &Files, from: &str, to: &str) -> Result<(), String> {
    files.write(to, &[]).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
    let mut held: Vec<u8> = Vec::new();
    let mut written: Result<u64, FileError> = Ok(0);
    files
        .read(from, |piece| {
            if written.is_ok() {
                held.extend_from_slice(piece);
                if held.len() >= protocol::WRITE_FROM_MAX {
                    written = files.append(to, &held);
                    held.clear();
                }
            }
        })
        .map_err(|error| alloc::format!("{from}: {}", error.describe()))?;
    if written.is_ok() && !held.is_empty() {
        written = files.append(to, &held);
    }
    written.map(|_| ()).map_err(|error| alloc::format!("{to}: {}", error.describe()))
}

/// A package to add: a file of the caller's (`pkg add`), copied into
/// /packages before it is checked, or one fetched there already.
// `softwared` only fetches: `Copy` is `pkg add`'s.
#[allow(dead_code)]
pub enum Adding {
    Copy(String),
    Fetched(String),
}

/// Each of `adding` checked in /packages - signed by a key trusted, and
/// `vet`'s check - and put in use as one change; with `listed`, each
/// must also be the package its entry (the same place) says. Nothing is
/// in use until all have checked; a part not put in use is removed.
pub fn add(files: &Files, adding: &[Adding], listed: Option<&[Listed]>, keep: bool, vet: Option<Vet>, report: &mut dyn Report) -> Result<(), Failure> {
    let keys = packagefile::trusted(files, "/");
    // A publisher's key signs its own packages too (publishers-1).
    let publishers = taaj::signed::publishers(files, "/", now());
    if keys.keys.is_empty() && publishers.taken.is_empty() {
        return Err(Failure::Refused(alloc::format!("no keys trusted in /{} and no publishers: nothing can be added", active::TRUSTED)));
    }
    match files.make_directory(&at_root(active::DIRECTORY)) {
        Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
        Err(error) => return Err(Failure::Failed(alloc::format!("/{}: {}", active::DIRECTORY, error.describe()))),
    }
    let mut parts: Vec<String> = Vec::new();
    let done = add_parts(files, adding, listed, keep, vet, (&keys, &publishers), &mut parts, report);
    // Whatever is left under a part's name was not put in use.
    for part in &parts {
        let _ = files.remove(part);
    }
    done
}

#[allow(clippy::too_many_arguments)]
fn add_parts(files: &Files, adding: &[Adding], listed: Option<&[Listed]>, keep: bool, vet: Option<Vet>, (keys, publishers): (&packagefile::Trust, &taaj::signed::Publishers), parts: &mut Vec<String>, report: &mut dyn Report) -> Result<(), Failure> {
    // Each into /packages under a part's name, then checked there:
    // what is checked is what is renamed into place.
    let mut added: Vec<(String, Header)> = Vec::new();
    // What is said of publishers' packages, once all have checked
    // (publishers-1), and which of them are publishers'.
    let mut said: Vec<String> = Vec::new();
    let mut publishers_added: Vec<String> = Vec::new();
    for (n, one) in adding.iter().enumerate() {
        let (part, shown) = match one {
            Adding::Copy(path) => {
                let part = at_root(&alloc::format!("{}/adding-{n}.pkg.part", active::DIRECTORY));
                parts.push(part.clone());
                copy(files, path, &part)?;
                (part, path.clone())
            }
            Adding::Fetched(part) => {
                parts.push(part.clone());
                (part.clone(), part.clone())
            }
        };
        let file = files.open(&part, open::READ).map_err(|error| Failure::Failed(alloc::format!("{shown}: {}", error.describe())))?;
        let size = file.size().map_err(|error| Failure::Failed(alloc::format!("{shown}: {}", error.describe())))?;
        let (index, signer) = packagefile::check_either(&file, size, keys, publishers).map_err(|why| Failure::Refused(alloc::format!("{shown}: {why}")))?;
        if let Some(entry) = listed.and_then(|listed| listed.get(added.len())) {
            entry.matches(&index.header).map_err(|why| Failure::Refused(alloc::format!("{shown}: {why}")))?;
        }
        if let Some(vet) = vet {
            vet(&index).map_err(Failure::Refused)?;
        }
        if added.iter().any(|(_, header)| header.name == index.header.name) {
            return Err(Failure::Failed(alloc::format!("{shown}: {} is added twice", index.header.name)));
        }
        if let packagefile::Signer::Publisher(publisher, _) = &signer {
            publisher_add(files, keys, publishers, &file, &index, publisher).map_err(|why| Failure::Refused(alloc::format!("{shown}: published by {publisher}: {why}")))?;
            // What it will be given, as Android's install screen says it:
            // in a user's session all of it; elsewhere only what reaches
            // no disk (pkg::publishers::OUTSIDE_USER).
            let names: Vec<&str> = match taaj::signed::package_names(&index.manifest) {
                taaj::signed::Packaged::Signed(uses) => uses.iter().map(|&(name, _)| name).collect(),
                _ => Vec::new(),
            };
            let id = publishers.by_key(&index.signer).map(|p| pkg::publishers::hex(&p.id)).unwrap_or_default();
            said.push(alloc::format!("{} {} is published by {publisher} ({id}); it asks for {}", index.header.name, index.header.version, if names.is_empty() { String::from("no names") } else { names.join(", ") }));
            publishers_added.push(index.header.name.clone());
        } else {
            // A system package may replace a publisher's of its name: the
            // system's always wins (the design's "never squatted").
            let list = read_list(files)?;
            if let Some(version) = list.version(&index.header.name) {
                if let Some((_, Some(publisher))) = signer_in_use(files, keys, publishers, &index.header.name, version) {
                    said.push(alloc::format!("the system's {} {} replaces {publisher}'s package of that name", index.header.name, index.header.version));
                }
            }
        }
        added.push((part, index.header));
    }
    for line in &said {
        report.say(line);
    }
    let mut list = read_list(files)?;
    let mut replaced = Vec::new();
    for (_, header) in &added {
        if let Some(old) = list.with(&header.name, header.version) {
            replaced.push((header.name.clone(), old, header.version));
        }
    }
    let headers: Vec<Header> = added.iter().map(|(_, header)| header.clone()).collect();
    let mut published: Vec<String> = published_in_use(files, &list).into_iter().filter(|name| !added.iter().any(|(_, header)| header.name == *name)).collect();
    published.extend(publishers_added);
    needs_met(files, &list, &headers, &published)?;
    for (part, header) in &added {
        let to = at_root(&active::file(&header.name, header.version));
        files.rename(part, &to).map_err(|error| Failure::Failed(alloc::format!("{to}: {}", error.describe())))?;
        parts.retain(|p| p != part);
    }
    put_in_use(files, &list, keep, report)?;
    for (_, header) in &added {
        match replaced.iter().find(|(name, ..)| *name == header.name) {
            Some((_, old, _)) if *old != header.version => report.say(&alloc::format!("{} {} in use, in place of {old}", header.name, header.version)),
            Some(_) => report.say(&alloc::format!("{} {} in use again", header.name, header.version)),
            None => report.say(&alloc::format!("{} {} in use", header.name, header.version)),
        }
    }
    Ok(())
}

pub fn remove(files: &Files, names: &[String], report: &mut dyn Report) -> Result<(), Failure> {
    let mut list = read_list(files)?;
    let mut gone = Vec::new();
    for name in names {
        let version = list.without(name).ok_or_else(|| alloc::format!("{name} is not in use"))?;
        gone.push((name.clone(), version));
    }
    let published = published_in_use(files, &list);
    needs_met(files, &list, &[], &published)?;
    put_in_use(files, &list, false, report)?;
    for (name, version) in &gone {
        report.say(&alloc::format!("{name} {version} no longer in use"));
    }
    Ok(())
}

/// `bytes` as the whole of `path`: written beside it, then in its place.
pub fn put_whole(files: &Files, path: &str, bytes: &[u8]) -> Result<(), String> {
    let part = alloc::format!("{path}.part");
    files.write(&part, &[]).map_err(|error| alloc::format!("{part}: {}", error.describe()))?;
    for piece in bytes.chunks(protocol::WRITE_FROM_MAX) {
        files.append(&part, piece).map_err(|error| alloc::format!("{part}: {}", error.describe()))?;
    }
    files.rename(&part, path).map_err(|error| alloc::format!("{path}: {}", error.describe()))
}

/// A file of the machine's, read whole if it is at most `max` bytes.
pub fn read_at_most(files: &Files, path: &str, max: usize) -> Result<Vec<u8>, String> {
    let file = files.open(path, open::READ).map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
    let size = file.size().map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
    if size > max as u64 {
        return Err(alloc::format!("{path}: {size} bytes, more than {max}"));
    }
    let mut bytes = alloc::vec![0u8; size as usize];
    packagefile::read_exactly(&file, 0, &mut bytes).map_err(|why| alloc::format!("{path}: {why}"))?;
    Ok(bytes)
}

/// The certificates an HTTPS repository's server may be under.
fn anchors(files: &Files) -> Vec<Vec<u8>> {
    let directory = at_root(repo::ANCHORS);
    let mut names = Vec::new();
    let _ = files.list(&directory, |name, kind, _| {
        if kind == fileserver::protocol::Kind::File && name.ends_with(".der") {
            names.push(String::from(name));
        }
    });
    let mut anchors = Vec::new();
    for name in names {
        if let Ok(der) = read_at_most(files, &alloc::format!("{directory}/{name}"), 64 * 1024) {
            anchors.push(der);
        }
    }
    anchors
}

/// `file` of the repository at `source`, as a person would name it.
pub fn shown(source: &Source, file: &str) -> String {
    match source {
        Source::Https { .. } => alloc::format!("{source}{file}"),
        Source::Directory(_) => source.locate(file),
    }
}

/// `file` of the repository at `source`, whole, at most `max` bytes.
/// Not got: Unreachable - bigger than `max`: Refused.
pub fn get_whole(files: &Files, source: &Source, file: &str, max: usize) -> Result<Vec<u8>, Failure> {
    match source {
        Source::Directory(_) => {
            let path = source.locate(file);
            match files.size(&path) {
                Ok(size) if size > max as u64 => return Err(Failure::Refused(alloc::format!("{path}: {size} bytes, more than {max}"))),
                Ok(_) => {}
                Err(error) => return Err(Failure::Unreachable(alloc::format!("{path}: {}", error.describe()))),
            }
            read_at_most(files, &path, max).map_err(Failure::Unreachable)
        }
        Source::Https { host, port, .. } => {
            let anchors = anchors(files);
            if anchors.is_empty() {
                return Err(Failure::Refused(alloc::format!("no certificates in /{}: no HTTPS server can be trusted", repo::ANCHORS)));
            }
            let mut bytes = Vec::new();
            let mut too_big = false;
            https::get(host, *port, &anchors, &source.locate(file), &mut |piece| {
                if bytes.len() + piece.len() > max {
                    too_big = true;
                    return Err(alloc::format!("{file}: more than {max} bytes"));
                }
                bytes.extend_from_slice(piece);
                Ok(())
            })
            .map_err(|why| {
                let why = alloc::format!("{}: {why}", shown(source, file));
                if too_big { Failure::Refused(why) } else { Failure::Unreachable(why) }
            })?;
            Ok(bytes)
        }
    }
}

/// The package `listed` from `source`, into `to`: checked as it comes
/// against the index's size and SHA-256 (fetch::Download). Its progress
/// said to `report`.
pub fn get_package(files: &Files, source: &Source, listed: &Listed, to: &str, report: &mut dyn Report) -> Result<(), Failure> {
    let from = source.locate(&listed.file());
    let name = shown(source, &listed.file());
    let step = alloc::format!("fetching {} {}", listed.name, listed.version);
    let mut download = Download::new(listed);
    files.write(to, &[]).map_err(|error| Failure::Failed(alloc::format!("{to}: {}", error.describe())))?;
    let mut held: Vec<u8> = Vec::new();
    // What went wrong inside the fetch: not the connection's doing.
    let mut refused: Option<String> = None;
    let mut failed: Option<String> = None;
    let mut got = 0u64;
    let mut said = u64::MAX;
    let mut take = |piece: &[u8], held: &mut Vec<u8>| -> Result<(), String> {
        if let Err(bad) = download.update(piece) {
            let why = alloc::format!("{name}: {bad}");
            refused = Some(why.clone());
            return Err(why);
        }
        held.extend_from_slice(piece);
        if held.len() >= protocol::WRITE_FROM_MAX {
            if let Err(error) = files.append(to, held) {
                let why = alloc::format!("{to}: {}", error.describe());
                failed = Some(why.clone());
                return Err(why);
            }
            held.clear();
        }
        got += piece.len() as u64;
        // A report a sixteenth of the way, at most.
        let now = got * 16 / listed.size.max(1);
        if now != said {
            said = now;
            report.progress(&step, got, listed.size);
        }
        Ok(())
    };
    let fetched: Result<(), String> = match source {
        Source::Directory(_) => (|| {
            let file = files.open(&from, open::READ).map_err(|error| alloc::format!("{from}: {}", error.describe()))?;
            let mut piece = alloc::vec![0u8; protocol::READ_MAX];
            let mut at = 0u64;
            loop {
                let n = file.read_at(at, &mut piece).map_err(|error| alloc::format!("{from}: {}", error.describe()))?;
                if n == 0 {
                    break;
                }
                take(&piece[..n], &mut held)?;
                at += n as u64;
            }
            Ok(())
        })(),
        Source::Https { host, port, .. } => {
            let anchors = anchors(files);
            https::get(host, *port, &anchors, &from, &mut |piece| take(piece, &mut held)).map_err(|why| if why.starts_with(&name) { why } else { alloc::format!("{name}: {why}") })
        }
    };
    if let Err(why) = fetched {
        return Err(match (refused, failed) {
            (Some(why), _) => Failure::Refused(why),
            (_, Some(why)) => Failure::Failed(why),
            _ => Failure::Unreachable(why),
        });
    }
    if !held.is_empty() {
        files.append(to, &held).map_err(|error| Failure::Failed(alloc::format!("{to}: {}", error.describe())))?;
    }
    download.finish().map_err(|bad| Failure::Refused(alloc::format!("{name}: {bad}")))
}

pub fn now() -> u64 {
    taaj::realtime_ns() / 1_000_000_000
}

/// What was seen of `repository`, if anything.
pub fn seen(files: &Files, repository: &str) -> Result<Option<Seen>, String> {
    let path = alloc::format!("/{}/{repository}", repo::SEEN);
    let mut text = Vec::new();
    match files.read(&path, |bytes| text.extend_from_slice(bytes)) {
        Ok(_) => {}
        Err(FileError::Refused(Status::NotFound)) => return Ok(None),
        Err(error) => return Err(alloc::format!("{path}: {}", error.describe())),
    }
    // Not understood: refused, not taken as nothing seen - that would
    // let any old index in.
    let seen = core::str::from_utf8(&text).ok().and_then(Seen::parse).ok_or_else(|| alloc::format!("{path}: not \"SEQUENCE SHA256\""))?;
    Ok(Some(seen))
}

/// An index checked, with what the Software window's service needs of
/// it: its file's SHA-256, and the key that signed it.
pub struct Checked {
    pub index: Index,
    pub digest: [u8; 32],
    /// Read by `softwared` alone (the details are the index's key's).
    #[allow(dead_code)]
    pub signer: PublicKey,
}

/// The index in `bytes` checked: its signature by a key trusted, then
/// fresh - not older than what was seen of its repository, not expired.
pub fn checked(files: &Files, bytes: &[u8]) -> Result<Checked, Failure> {
    let trust = packagefile::trusted(files, "/");
    if trust.keys.is_empty() {
        return Err(Failure::Refused(alloc::format!("no keys trusted in /{}: no index can be taken", active::TRUSTED)));
    }
    let (index, signer) = repo::open_signed::<crypto::Chosen>(bytes, &trust.keys, trust.policy).map_err(|why| Failure::Refused(alloc::format!("the index: {why}")))?;
    let digest = crypto::sha2::sha256(bytes);
    index.fresh(seen(files, &index.repository)?, &digest, now()).map_err(|why| Failure::Refused(alloc::format!("{}'s index: {why}", index.repository)))?;
    Ok(Checked { index, digest, signer })
}

/// The index at `source` taken: checked, what was seen of its
/// repository moved on, and it and its source kept.
pub fn take(files: &Files, source: &Source, report: &mut dyn Report) -> Result<Checked, Failure> {
    let bytes = get_whole(files, source, repo::INDEX, repo::INDEX_MAX)?;
    let taken = checked(files, &bytes).map_err(|failure| match failure {
        Failure::Refused(why) => Failure::Refused(alloc::format!("{source}: {why}")),
        other => other,
    })?;
    let index = &taken.index;
    for directory in [active::DIRECTORY, repo::SEEN] {
        match files.make_directory(&at_root(directory)) {
            Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
            Err(error) => return Err(Failure::Failed(alloc::format!("/{directory}: {}", error.describe()))),
        }
    }
    // What was seen first: if the machine stops between, the index kept
    // is older than it, and refused until the next update - never an
    // older index taken.
    let seen = Seen { sequence: index.sequence, digest: taken.digest };
    put_whole(files, &alloc::format!("/{}/{}", repo::SEEN, index.repository), seen.text().as_bytes())?;
    put_whole(files, &at_root(repo::KEPT), &bytes)?;
    put_whole(files, &at_root(repo::SOURCE), alloc::format!("{source}\n").as_bytes())?;
    let days = index.expires.saturating_sub(now()) / 86400;
    report.say(&alloc::format!("{}'s index {} taken from {source}: {} packages, good for {days} more days", index.repository, index.sequence, index.packages.len()));
    Ok(taken)
}

/// Where packages come from: the source kept, or `given` (then kept).
pub fn source(files: &Files, given: Option<&String>) -> Result<Source, Failure> {
    let text = match given {
        Some(text) => text.clone(),
        None => {
            let bytes = read_at_most(files, &at_root(repo::SOURCE), 4096).map_err(|_| Failure::Failed(String::from("no repository yet: pkg update SOURCE")))?;
            String::from(core::str::from_utf8(&bytes).unwrap_or("").trim_end())
        }
    };
    Source::parse(&text).map_err(|why| Failure::Failed(alloc::format!("{text}: {why}")))
}

/// The index kept, checked again as when it was taken: it may have
/// expired since, or been changed on the disk.
pub fn kept(files: &Files) -> Result<Checked, Failure> {
    let bytes = read_at_most(files, &at_root(repo::KEPT), repo::INDEX_MAX).map_err(|_| Failure::Failed(String::from("no index yet: pkg update SOURCE")))?;
    checked(files, &bytes)
}

/// `wanted` fetched from `source` straight into /packages, each checked
/// as it comes, then added as one change (checked again there, and by
/// `vet`). The caller holds the lock.
pub fn fetch_and_add(files: &Files, source: &Source, wanted: &[Listed], keep: bool, vet: Option<Vet>, report: &mut dyn Report) -> Result<(), Failure> {
    match files.make_directory(&at_root(active::DIRECTORY)) {
        Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
        Err(error) => return Err(Failure::Failed(alloc::format!("/{}: {}", active::DIRECTORY, error.describe()))),
    }
    let mut adding: Vec<Adding> = Vec::new();
    let mut done = Ok(());
    for listed in wanted {
        let to = alloc::format!("{}.part", at_root(&active::file(&listed.name, listed.version)));
        adding.push(Adding::Fetched(to.clone()));
        done = get_package(files, source, listed, &to, report);
        if done.is_err() {
            break;
        }
        report.say(&alloc::format!("{} {} fetched, {} bytes, its SHA-256 the index's", listed.name, listed.version, listed.size));
    }
    match done {
        Ok(()) => add(files, &adding, Some(wanted), keep, vet, report),
        Err(failure) => {
            for one in &adding {
                if let Adding::Fetched(part) = one {
                    let _ = files.remove(part);
                }
            }
            Err(failure)
        }
    }
}

/// An update's record left with no set kept let go (the design
/// review's): an update cut off before its switch leaves one, and so
/// does a rollback cut off after its RENAME. Its snapshot is named, not
/// deleted - the rollback's is kept on purpose (only it undoes what the
/// update's programs wrote), and the two cannot be told apart. Without
/// this the next update removed the record and the snapshot's name was
/// lost for good. The caller holds the lock.
pub fn tidy(files: &Files, report: &mut dyn Report) {
    if !matches!(switch::read(&mut OnDisk(files), switch::PREVIOUS), Ok(None)) {
        return;
    }
    if let Some(done) = the_record(files, report) {
        match &done.snapshot {
            Some(name) => report.say(&alloc::format!("the record of an update no longer kept let go; the disk from before it is still kept as snapshot {name}: snap delete {name} once it is not needed")),
            None => report.say("the record of an update no longer kept let go"),
        }
        if let Err(why) = record::remove(&mut OnDisk(files)) {
            report.warn(&why);
        }
    }
}

/// `names`' newer versions in `taken`, with what they need, fetched from
/// `source` and put in use as an update: the set before kept (J102),
/// and a snapshot and a record of it, until `confirm`. The caller holds
/// the lock; `pkg update` takes the index first, `softwared` uses the
/// one kept.
pub fn apply_update(files: &Files, source: &Source, taken: &Checked, names: &[String], vet: Option<Vet>, report: &mut dyn Report) -> Result<(), Failure> {
    let index = &taken.index;
    let list = read_list(files)?;
    // What the update fetches is chosen from the system's packages only
    // (publishers-1's second review: `pkg update` fetched for the list
    // without the publishers' packages).
    let list = system_only(&list, &published_in_use(files, &list));
    let wanted = repo::with_needs(index, &list, names)?;
    tidy(files, report);
    // The first update since a confirm keeps a set: the disk kept as a
    // snapshot first, and the record of it put in place, before anything
    // is fetched or switched. An update while a set is kept leaves both.
    let first = switch::read(&mut OnDisk(files), switch::PREVIOUS)?.is_none();
    let mut taken_snapshot = None;
    if first {
        let when = now();
        let name = record::snapshot_name(index.sequence, when);
        match files.snapshot_take("/", &name) {
            Ok(()) => {
                report.say(&alloc::format!("the disk as it is now kept as snapshot {name} (snap rollback {name} would undo all of this update)"));
                taken_snapshot = Some(name);
            }
            Err(error) => report.say(&alloc::format!("no snapshot taken before the update: {}", error.describe())),
        }
        let done = Record { when, repository: index.repository.clone(), sequence: index.sequence, source: alloc::format!("{source}"), snapshot: taken_snapshot.clone() };
        if let Err(why) = record::write(&mut OnDisk(files), &done) {
            forget_snapshot(files, taken_snapshot.as_deref(), report);
            return Err(Failure::Failed(alloc::format!("the update's record: {why}")));
        }
    }
    let done = fetch_and_add(files, source, &wanted, true, vet, report);
    // Nothing switched: no set is kept, so neither the record nor the
    // snapshot is anything's.
    if done.is_err() && first && matches!(switch::read(&mut OnDisk(files), switch::PREVIOUS), Ok(None)) {
        forget_snapshot(files, taken_snapshot.as_deref(), report);
        let _ = record::remove(&mut OnDisk(files));
    }
    done?;
    if let Ok(Some(kept)) = switch::read(&mut OnDisk(files), switch::PREVIOUS) {
        report.say(&alloc::format!("the set before is kept ({}): pkg confirm once this one has run, pkg rollback to go back", names_of(&kept)));
    }
    Ok(())
}

/// A set as one line: "base 1.0.0, hello 2.0.0", or "nothing".
pub fn names_of(list: &Active) -> String {
    if list.packages.is_empty() {
        return String::from("nothing");
    }
    let each: Vec<String> = list.packages.iter().map(|(name, version)| alloc::format!("{name} {version}")).collect();
    each.join(", ")
}

/// The snapshot `name` deleted, if there is one; said if it cannot be.
pub fn forget_snapshot(files: &Files, name: Option<&str>, report: &mut dyn Report) {
    if let Some(name) = name {
        match files.snapshot_delete("/", name) {
            Ok(()) => report.say(&alloc::format!("snapshot {name} deleted")),
            Err(error) => report.warn(&alloc::format!("snapshot {name} could not be deleted ({}): snap delete {name}", error.describe())),
        }
    }
}

/// The record, if one can be read; said if not, and then left as it is:
/// it may name a snapshot, which nothing deletes on a guess.
fn the_record(files: &Files, report: &mut dyn Report) -> Option<Record> {
    match record::read(&mut OnDisk(files)) {
        Ok(found) => found,
        Err(why) => {
            report.warn(&alloc::format!("{why}: left as it is"));
            None
        }
    }
}

pub fn rollback(files: &Files, report: &mut dyn Report) -> Result<(), Failure> {
    let done = the_record(files, report);
    let back = switch::rollback(&mut OnDisk(files))?;
    report.say(&alloc::format!("back to the set before the update: {}", names_of(&back)));
    // The snapshot is left: what the update's packages wrote outside
    // /packages is still on the disk, and only it undoes that.
    if let Some(done) = done {
        if let Some(name) = &done.snapshot {
            report.say(&alloc::format!("the disk from before the update is still kept as snapshot {name}: snap rollback {name} for all of it, snap delete {name} once it is not needed"));
        }
        let _ = record::remove(&mut OnDisk(files));
    }
    if let Err(why) = switch::collect(&mut OnDisk(files)) {
        report.warn(&alloc::format!("the update's packages are not removed: {why}"));
    }
    Ok(())
}

pub fn confirm(files: &Files, report: &mut dyn Report) -> Result<(), Failure> {
    let done = the_record(files, report);
    match switch::confirm(&mut OnDisk(files))? {
        None => report.say("no set is kept: nothing to confirm"),
        Some(kept) => {
            let removed = switch::collect(&mut OnDisk(files))?;
            report.say(&alloc::format!("confirmed; the set before ({}) let go, {} package files removed", names_of(&kept), removed.len()));
        }
    }
    // The update has run: its snapshot let go too. (A record left with no
    // set kept - a cut before the switch - is let go the same way.)
    if let Some(done) = done {
        forget_snapshot(files, done.snapshot.as_deref(), report);
        record::remove(&mut OnDisk(files))?;
    }
    Ok(())
}
