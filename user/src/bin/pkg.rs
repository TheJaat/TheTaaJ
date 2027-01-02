//! pkg - the packages in use (J99): what /system shows.
//!
//!   pkg list              the packages in use: name, version, summary
//!   pkg add FILE...       each checked - signed by a key trusted, its
//!                         needs in use or among those added - put in
//!                         /packages, and in use: all of them, or none
//!   pkg remove NAME...    no longer in use, and their files gone; not
//!                         if a package left in use needs one of them
//!   pkg update [SOURCE]   a repository's index taken (J101), then each
//!                         package in use that it has a newer version of
//!                         fetched and added; SOURCE is kept, and without
//!                         it the one kept is used
//!   pkg fetch NAME...     from the index taken: each fetched, with what
//!                         it needs and is not in use, then added
//!   pkg rollback          the set an update replaced, back in use (J102)
//!   pkg confirm           that set let go, and its packages removed:
//!                         the new set has run
//!   pkg publisher list    the publishers' keys (publishers-1): each
//!                         key's name, fingerprint, expiry, who added
//!                         it, and whether it is trusted now
//!   pkg publisher add NAME FILE [--expires DAY] [--fingerprint ID]
//!                         a publisher's key trusted to sign third-party
//!                         apps and nothing else: without --fingerprint
//!                         it shows the key's and changes nothing
//!   pkg publisher remove NAME
//!                         its packages are no longer shown, nor given
//!                         names
//!   pkg system list       the packages installed (var/packages): the
//!                         system's programs in /bin (J100)
//!   pkg system update SOURCE
//!                         each installed package a repository has a
//!                         newer version of, each program the release's
//!                         list of programs (system-list) names that the
//!                         disk has not, and that list, fetched, checked
//!                         against the release key alone, and put in
//!                         place of the old ones: all, or none
//!   pkg system rollback   the versions the update replaced, back
//!   pkg system confirm    they are let go: the update has run
//!
//! System updates (J100's updater, pkg::system) are for what J100's run
//! disks install in /bin - the system's own programs, signed by the
//! release key, given their names by the release's list `/bin/signed`.
//! /system and its rules (J99: nothing there gets a name that
//! administers) are `pkg update`'s and unchanged. A system update takes
//! an index and packages signed by the release key alone - a key
//! certified by a root in /packages/roots, not revoked
//! (taaj::signed::release_trusted) - never a development key's `.pub`
//! nor a developer's; each package newer than the version installed,
//! never older; and the release's list, which must name each new
//! program with its size and SHA-256. Every new file is written first
//! under /var/sysupdate/new, then the plan is committed (one RENAME):
//! before it nothing in /bin has changed, after it the update is
//! finished - here, or by pkgboot at the next start after a crash - and
//! never left half done. The files it replaced are kept in
//! /var/sysupdate/previous until `pkg system confirm`; pkgboot tries
//! the update at the next start and puts them back by itself if that
//! start never comes up (J102), as it does for /system's packages.
//!
//! A program new to the disk (j100-updater-2) is added only if the
//! release's new list names it: a package the index offers that is not
//! installed, called as a program the list names, nothing at /bin/NAME,
//! its files programs in /bin alone (pkg::system::plan) - so it gets
//! names only through that list; it is one more step of the same plan,
//! and a rollback removes it. Before the plan, the disk is kept as a
//! TaajFS snapshot `sysupdate-SEQUENCE-SECONDS` if the volume takes one
//! (named in /var/sysupdate/snapshot): `pkg system confirm` deletes it,
//! a rollback leaves it and says so (what was written since is the
//! snapshot's to undo, `snap rollback`, never a guess's).
//!
//! A system update needs a release-built disk: one made with
//! TAAJ_RELEASE_KEY and TAAJ_RELEASE_ROOT, whose /packages/trusted holds
//! the release line's certificate. A development disk (`make run64`'s)
//! trusts the tree's own key alone, and `pkg system update` says so and
//! changes nothing - the trust is not loosened for it.
//!
//! At each start init runs `pkgboot` (J102): an update's set is tried at
//! the first start after it, and put back by itself if that start never
//! came up. A set that came up stays kept until `pkg confirm`.
//!
//! An update keeps the set it replaced - /packages/active.previous, and
//! every package it names - until `pkg confirm`; `pkg rollback` puts it
//! back. Before it, the disk is kept as a TaajFS snapshot,
//! `pkg-update-SEQUENCE-SECONDS` (update-2), if the volume takes one:
//! `snap rollback` undoes the whole update, what the new packages wrote
//! too. /packages/update.record says when, from which index, and which
//! snapshot (pkg::record); `pkg confirm` deletes the snapshot,
//! `pkg rollback` leaves it, and says so. Each is one RENAME on the disk, so a crash leaves one set or
//! the other in use (pkg::switch). An update made while a set is kept
//! keeps that one: the last set confirmed.
//!
//! A SOURCE is `https://HOST[:PORT]/PATH` - the server's certificate
//! under one in /packages/anchors - or a directory, a USB stick's say
//! (`/mnt/...`). The index must be signed by a key trusted, as packages
//! are, its sequence not lower than the last seen from that repository
//! (/packages/seen/NAME), and not expired. A package fetched must have
//! the index's size and SHA-256, and its header the index's name,
//! version and needs; then it is added as `pkg add` adds a file, its
//! own signature checked too.
//!
//! A package is never unpacked: its file goes to /packages as it was
//! signed, and the packages service shows its files at /system. What
//! is in use is the list /packages/active (pkg::active): every change
//! here - one package or several, added, replaced or removed - is one
//! new list put in the old one's place, a RENAME over it, which the
//! disk makes in one step. A crash leaves the old set or the new one.
//! The packages a new list names are on the disk before it; files no
//! list names - in use, or kept - are removed after.
//!
//! The keys trusted are the files in /packages/trusted - Ed25519 keys or
//! hybrid ones (Ed25519 and ML-DSA-65, pkgsig-pq-1) - and the policy,
//! whether Ed25519 alone is taken, is /packages/policy's. The service
//! checks each package again before it shows it: `pkg` only refuses
//! early, and says why.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use fileserver::protocol::{self, Status};
use pkg::active;
use pkg::fetch::Source;
use pkg::repo::{self, Index, Listed, Seen};
use pkg::record;
use pkg::switch;
use pkg::system;
use taaj::files::{open, FileError, Files};
use taaj::{eprintln, println};

// A package checked where it lies, as the packages service checks it.
#[path = "common/packagefile.rs"]
mod packagefile;

// tlsget's exchange, the body handed on.
#[path = "common/https.rs"]
mod https;

#[path = "common/pkgdisk.rs"]
mod pkgdisk;
use pkgdisk::{at_root, OnDisk};

// The changes themselves (appstore-1): shared with softwared.
#[path = "common/pkgops.rs"]
mod pkgops;
use pkgops::{Adding, Report};

taaj::program!(main);

const USAGE: &str = "usage: pkg list | pkg publisher list | pkg publisher add NAME FILE [--expires YYYY-MM-DD] [--fingerprint ID] | pkg publisher remove NAME | pkg add FILE... | pkg remove NAME... | pkg update [SOURCE] | pkg fetch NAME... | pkg rollback | pkg confirm | pkg system list | pkg system update SOURCE | pkg system rollback | pkg system confirm";

fn list(files: &Files) -> Result<(), String> {
    let list = pkgops::read_list(files)?;
    match switch::read(&mut OnDisk(files), switch::PREVIOUS) {
        Ok(Some(kept)) => {
            println!("pkg: kept until pkg confirm (pkg rollback goes back to it): {}", pkgops::names_of(&kept));
            match record::read(&mut OnDisk(files)) {
                Ok(Some(done)) => println!("pkg: the update: {}", record::shown(&done)),
                Ok(None) => {}
                Err(why) => println!("pkg: {why}"),
            }
        }
        Ok(None) => {}
        Err(why) => println!("pkg: {why}"),
    }
    if list.packages.is_empty() {
        println!("no packages in use");
    }
    // A publisher's package says so (publishers-1): its summary is the
    // publisher's own words.
    let publishers = read_publishers(files).unwrap_or_default();
    for (name, version) in &list.packages {
        let by = pkgops::claimed_publisher(files, &publishers, name, *version).map(|publisher| alloc::format!("  [published by {publisher}]")).unwrap_or_default();
        match pkgops::peek(files, name, *version) {
            Ok(header) if !header.summary.is_empty() => println!("{name} {version}{by}  {}", header.summary),
            Ok(_) => println!("{name} {version}{by}"),
            Err(why) => println!("{name} {version}  ({why})"),
        }
    }
    Ok(())
}


/// What a change says, on the screen: "pkg: " and the line, as before
/// the code moved to common/pkgops.rs (appstore-1).
struct Printed;

impl Report for Printed {
    fn say(&mut self, line: &str) {
        println!("pkg: {line}");
    }
    fn warn(&mut self, line: &str) {
        eprintln!("pkg: {line}");
    }
}

fn add(files: &Files, paths: &[String]) -> Result<(), String> {
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    let adding: Vec<Adding> = paths.iter().cloned().map(Adding::Copy).collect();
    Ok(pkgops::add(files, &adding, None, false, None, &mut Printed)?)
}

fn remove(files: &Files, names: &[String]) -> Result<(), String> {
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    Ok(pkgops::remove(files, names, &mut Printed)?)
}

/// The index taken from SOURCE (or the one kept), then each package in
/// use that it has a newer version of fetched and put in use, the set
/// before kept.
fn update(files: &Files, given: Option<&String>) -> Result<(), String> {
    // Under the lock: the source another change sets is not undone.
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    let source = pkgops::source(files, given)?;
    let taken = pkgops::take(files, &source, &mut Printed)?;
    // With the names publishers' packages hold that the index has
    // (publishers-1): the system's to take.
    let newer = pkgops::newer(files, &taken.index, &pkgops::read_list(files)?);
    if newer.is_empty() {
        println!("pkg: nothing in use has a newer version there");
        return Ok(());
    }
    Ok(pkgops::apply_update(files, &source, &taken, &newer, None, &mut Printed)?)
}

fn fetch(files: &Files, names: &[String]) -> Result<(), String> {
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    let source = pkgops::source(files, None)?;
    let kept = pkgops::kept(files)?;
    let list = pkgops::read_list(files)?;
    // What is fetched is chosen from the system's packages only
    // (publishers-1): a publisher's never meets a system package's need.
    let list = pkgops::system_only(&list, &pkgops::published_in_use(files, &list));
    Ok(pkgops::fetch_and_add(files, &source, &repo::with_needs(&kept.index, &list, names)?, false, None, &mut Printed)?)
}

fn rollback(files: &Files) -> Result<(), String> {
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    Ok(pkgops::rollback(files, &mut Printed)?)
}

fn confirm(files: &Files) -> Result<(), String> {
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    Ok(pkgops::confirm(files, &mut Printed)?)
}
// ---- system updates (J100's updater): the programs in /bin

/// The release key's keys alone (taaj::signed::release_trusted): what a
/// system update's index and packages must be signed by.
fn release_trust(files: &Files) -> Result<packagefile::Trust, String> {
    let (keys, policy) = taaj::signed::release_trusted(files, "/");
    if keys.is_empty() {
        let mut certificates = 0;
        let _ = files.list(&at_root(active::TRUSTED), |name, _, _| {
            if name.ends_with(pkg::release::CERTIFICATE_SUFFIX) {
                certificates += 1;
            }
        });
        if certificates == 0 {
            return Err(String::from(
                "system updates need a release-built disk: this one trusts no release key (no certificate in /packages/trusted - a development build, made without TAAJ_RELEASE_KEY and TAAJ_RELEASE_ROOT, whose programs are signed by the tree's own key). Nothing changed; a development disk is made again by make, not updated",
            ));
        }
        return Err(String::from(
            "no release key is trusted: each certificate in /packages/trusted was refused or its key revoked (the [signed] lines say why) - a system update takes the release key's packages alone, never a development key's or a developer's. Nothing changed",
        ));
    }
    Ok(packagefile::Trust { keys, policy })
}

/// The packages installed in /bin and elsewhere (var/packages), each
/// record read: refused whole if one is not a record, or is under
/// another package's name.
fn installed(files: &Files) -> Result<Vec<system::Record>, String> {
    let directory = at_root(pkg::RECORDS);
    let mut names = Vec::new();
    match files.list(&directory, |name, kind, _| names.push((String::from(name), kind))) {
        Ok(_) => {}
        Err(FileError::Refused(Status::NotFound)) => return Ok(Vec::new()),
        Err(error) => return Err(alloc::format!("{directory}: {}", error.describe())),
    }
    names.sort_by(|a, b| a.0.cmp(&b.0));
    let mut records = Vec::new();
    for (name, kind) in names {
        let path = alloc::format!("{directory}/{name}");
        if kind != fileserver::protocol::Kind::File {
            return Err(alloc::format!("{path}: not a file - the records cannot be trusted"));
        }
        let bytes = pkgops::read_at_most(files, &path, 1024 * 1024)?;
        let text = core::str::from_utf8(&bytes).map_err(|_| alloc::format!("{path}: not text"))?;
        let record = system::Record::parse(text).map_err(|why| alloc::format!("{path}: {why}"))?;
        if record.header.name != name {
            return Err(alloc::format!("{path}: the record of {}, under another name", record.header.name));
        }
        records.push(record);
    }
    Ok(records)
}

/// What is at `path` (from the root, no '/'): a directory, something
/// else, or nothing.
fn what_is(files: &Files, path: &str) -> Result<Option<bool>, String> {
    match files.stat(&at_root(path)) {
        Ok((kind, _)) => Ok(Some(kind == fileserver::protocol::Kind::Directory)),
        Err(FileError::Refused(Status::NotFound)) => Ok(None),
        Err(FileError::Refused(Status::NotDirectory)) => Ok(Some(false)),
        Err(error) => Err(alloc::format!("/{path}: {}", error.describe())),
    }
}

/// `directory` and each above it made, if not there.
fn make_directories(files: &Files, directory: &str) -> Result<(), String> {
    let mut made = String::new();
    for name in directory.split('/') {
        if !made.is_empty() {
            made.push('/');
        }
        made.push_str(name);
        match files.make_directory(&at_root(&made)) {
            Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
            Err(error) => return Err(alloc::format!("/{made}: {}", error.describe())),
        }
    }
    Ok(())
}

/// The bytes of `file` (a package's) in `package`, copied to `to`, a
/// piece at a time: their SHA-256 must be the one its signed table
/// says - the package is read again here, and could have changed since
/// it was checked.
fn copy_out(files: &Files, package: &str, file: &pkg::stream::File, to: &str) -> Result<(), String> {
    let from = files.open(package, open::READ).map_err(|error| alloc::format!("{package}: {}", error.describe()))?;
    files.write(to, &[]).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
    let mut hash = crypto::sha2::Sha256::new();
    let mut piece = alloc::vec![0u8; protocol::WRITE_FROM_MAX.min(protocol::READ_MAX)];
    let mut done = 0u64;
    while done < file.size {
        let want = usize::try_from(file.size - done).map_or(piece.len(), |left| left.min(piece.len()));
        packagefile::read_exactly(&from, file.offset + done, &mut piece[..want]).map_err(|why| alloc::format!("{package}: {why}"))?;
        hash.update(&piece[..want]);
        files.append(to, &piece[..want]).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
        done += want as u64;
    }
    if hash.finish() != file.hash {
        return Err(alloc::format!("{package}: {} changed since it was checked", file.path));
    }
    let _ = files.set_mode(to, u32::from(file.mode));
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
}

/// A package of the update, fetched to `path` and checked.
struct Fetched {
    path: String,
    package: pkg::stream::Index,
}

/// The update's list of programs (the list's package's `bin/signed`),
/// opened with the release key.
fn open_list(files: &Files, list: &Fetched, trust: &packagefile::Trust) -> Result<pkg::programs::Programs, String> {
    let files_of_list: Vec<&pkg::stream::File> = list.package.files.iter().filter(|file| file.kind != pkg::Kind::Directory).collect();
    let [entry] = files_of_list[..] else {
        return Err(alloc::format!("{} has files other than {}", system::LIST_PACKAGE, system::LIST_PATH));
    };
    if entry.path != system::LIST_PATH || entry.kind != pkg::Kind::File || entry.size > pkg::programs::LIST_MAX as u64 {
        return Err(alloc::format!("{} has files other than {}", system::LIST_PACKAGE, system::LIST_PATH));
    }
    let from = files.open(&list.path, open::READ).map_err(|error| alloc::format!("{}: {}", list.path, error.describe()))?;
    let mut bytes = alloc::vec![0u8; entry.size as usize];
    packagefile::read_exactly(&from, entry.offset, &mut bytes).map_err(|why| alloc::format!("{}: {why}", list.path))?;
    if crypto::sha2::sha256(&bytes) != entry.hash {
        return Err(alloc::format!("{}: {} changed since it was checked", list.path, entry.path));
    }
    pkg::programs::open::<crypto::Chosen>(&bytes, &trust.keys, trust.policy).map_err(|why| alloc::format!("the update's {}: {why}", system::LIST_PATH))
}

/// The list must name every program the update puts in /bin, with that
/// program's size and SHA-256 - or the program would run with no names.
fn check_list(fetched: &[Fetched], programs: &pkg::programs::Programs) -> Result<(), String> {
    for one in fetched {
        for file in &one.package.files {
            let Some(name) = file.path.strip_prefix("bin/").filter(|name| !name.contains('/')) else { continue };
            if file.kind != pkg::Kind::File || file.path == system::LIST_PATH {
                continue;
            }
            match programs.check(name, file.size, &file.hash) {
                pkg::programs::Verdict::Signed => {}
                verdict => return Err(alloc::format!("the update's list does not sign {} of {} {} ({verdict})", file.path, one.package.header.name, one.package.header.version)),
            }
        }
    }
    Ok(())
}

/// An update or a rollback cut off (by a crash, or a power cut) finished
/// first, as the next start would.
fn finish_cut(files: &Files) -> Result<(), String> {
    if let Some(plan) = system::apply(&mut OnDisk(files))? {
        println!("pkg: a system update cut off was finished: {}", plan.shown());
    }
    if let Some(plan) = system::undo(&mut OnDisk(files))? {
        println!("pkg: a system rollback cut off was finished: {}", plan.shown());
        leave_snapshot(files);
    }
    Ok(())
}

fn system_list(files: &Files) -> Result<(), String> {
    match system::kept(&mut OnDisk(files)) {
        Ok(Some(plan)) => println!("pkg: a system update is kept until pkg system confirm (pkg system rollback goes back): {}", plan.shown()),
        Ok(None) => {}
        Err(why) => println!("pkg: {why}"),
    }
    match system::snapshot(&mut OnDisk(files)) {
        Ok(Some(name)) => println!("pkg: the disk from before the last system update is kept as snapshot {name} (pkg system confirm deletes it; snap delete {name} if no update is kept)"),
        Ok(None) => {}
        Err(why) => println!("pkg: {why}"),
    }
    let records = installed(files)?;
    if records.is_empty() {
        println!("no packages installed in /{}", pkg::RECORDS);
    }
    for record in &records {
        println!("{} {}", record.header.name, record.header.version);
    }
    Ok(())
}

fn system_update(files: &Files, source: &str) -> Result<(), String> {
    // The changes' lock (appstore-1): this moves /packages/seen on too,
    // which two index takes at once could move back.
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    finish_cut(files)?;
    if let Some(plan) = system::kept(&mut OnDisk(files))? {
        return Err(alloc::format!("a system update is kept ({}): pkg system confirm once it has run, or pkg system rollback, first", plan.shown()));
    }
    let trust = release_trust(files)?;
    let source = Source::parse(source).map_err(|why| alloc::format!("{source}: {why}"))?;
    // The index: signed by the release key, and fresh (pkg update's
    // rules: its sequence not below the last seen from that repository).
    let bytes = pkgops::get_whole(files, &source, repo::INDEX, repo::INDEX_MAX)?;
    let index = repo::open::<crypto::Chosen>(&bytes, &trust.keys, trust.policy).map_err(|why| alloc::format!("{source}: the index: {why} (a system update takes the release key's alone)"))?;
    let digest = crypto::sha2::sha256(&bytes);
    index.fresh(pkgops::seen(files, &index.repository)?, &digest, pkgops::now()).map_err(|why| alloc::format!("{}'s index: {why}", index.repository))?;
    let records = installed(files)?;
    let mut wanted: Vec<Listed> = Vec::new();
    let mut offered_list = None;
    for listed in &index.packages {
        match records.iter().find(|record| record.header.name == listed.name) {
            Some(record) if listed.version < record.header.version => {
                return Err(alloc::format!(
                    "{}'s index offers {} {}, older than {} installed: an update never goes back (nothing changed)",
                    index.repository,
                    listed.name,
                    listed.version,
                    record.header.version
                ));
            }
            Some(record) if listed.name == system::LIST_PACKAGE && listed.version > record.header.version => offered_list = Some(listed.clone()),
            Some(record) if listed.version > record.header.version => wanted.push(listed.clone()),
            None if listed.name == system::LIST_PACKAGE => offered_list = Some(listed.clone()),
            _ => {}
        }
    }
    let mut fetched: Vec<Fetched> = Vec::new();
    let done = fetch_check_and_put(files, &source, &index, digest, wanted, offered_list, &trust, &records, &mut fetched);
    for one in &fetched {
        let _ = files.remove(&one.path);
    }
    // Copies cut off in /tmp.
    for listed in &index.packages {
        let _ = files.remove(&alloc::format!("/tmp/system-{}", listed.file()));
    }
    done
}

/// A package of the index fetched into /tmp and checked against the
/// release key.
fn fetch_one(files: &Files, source: &Source, listed: &Listed, trust: &packagefile::Trust) -> Result<Fetched, String> {
    let to = alloc::format!("/tmp/system-{}", listed.file());
    pkgops::get_package(files, source, listed, &to, &mut Printed)?;
    let file = files.open(&to, open::READ).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
    let size = file.size().map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
    let package = packagefile::check(&file, size, trust).map_err(|why| alloc::format!("{} {}: {why} (a system update takes the release key's packages alone)", listed.name, listed.version));
    let package = match package {
        Ok(package) => package,
        Err(why) => {
            let _ = files.remove(&to);
            return Err(why);
        }
    };
    listed.matches(&package.header).map_err(|why| alloc::format!("{} {}: {why}", listed.name, listed.version))?;
    println!("pkg: {} {} fetched and checked: signed by the release key", listed.name, listed.version);
    Ok(Fetched { path: to, package })
}

/// The rest of `system_update`: the release's new list fetched first
/// and opened (it says which programs new to the disk are added), then
/// each package fetched into /tmp and checked against the release key,
/// the list checked against them, the plan made, a snapshot taken,
/// every new file written, the plan committed and put in place.
#[allow(clippy::too_many_arguments)]
fn fetch_check_and_put(
    files: &Files,
    source: &Source,
    index: &Index,
    digest: [u8; 32],
    mut wanted: Vec<Listed>,
    offered_list: Option<Listed>,
    trust: &packagefile::Trust,
    records: &[system::Record],
    fetched: &mut Vec<Fetched>,
) -> Result<(), String> {
    let nothing = || {
        println!("pkg: nothing installed has a newer version in {}'s index {}, and its list adds no program", index.repository, index.sequence);
        Ok(())
    };
    let Some(offered_list) = offered_list else {
        if wanted.is_empty() {
            return nothing();
        }
        return Err(alloc::format!("the update brings no new list of programs ({}): its programs would run with no names", system::LIST_PACKAGE));
    };
    // What was seen moved on before anything else is written.
    make_directories(files, repo::SEEN)?;
    pkgops::put_whole(files, &alloc::format!("/{}/{}", repo::SEEN, index.repository), Seen { sequence: index.sequence, digest }.text().as_bytes())?;
    fetched.push(fetch_one(files, source, &offered_list, trust)?);
    let programs = open_list(files, &fetched[0], trust)?;
    // The programs the release adds: those its list names that the disk
    // has not, offered by the index.
    for listed in &index.packages {
        if !wanted.iter().any(|one| one.name == listed.name) && system::release_adds(&listed.name, records, &programs, &mut |path| what_is(files, path))? {
            println!("pkg: {} {} is new: the release's list names it", listed.name, listed.version);
            wanted.push(listed.clone());
        }
    }
    if wanted.is_empty() {
        return nothing();
    }
    for listed in &wanted {
        fetched.push(fetch_one(files, source, listed, trust)?);
    }
    // In the index's order, the list's package last (as the plan says them).
    fetched.rotate_left(1);
    check_list(fetched, &programs)?;
    let entries: Vec<Vec<(pkg::Kind, String)>> = fetched.iter().map(|one| one.package.files.iter().map(|file| (file.kind, file.path.clone())).collect()).collect();
    let offered: Vec<system::Offered> = fetched.iter().zip(&entries).map(|(one, entries)| system::Offered { header: &one.package.header, entries }).collect();
    let mut plan = system::plan(records, &offered, &programs, &mut |path| what_is(files, path))?;
    // The release's kernel, if the update carries it (J102, j102-pkg-1):
    // the slots asked of the staging step before anything is written,
    // and recorded in the plan - the slot it is tried in, the slot good
    // before - with its bytes' SHA-256.
    let mut stage = Staging;
    if let Some(kernel) = fetched.iter().find(|one| one.package.header.name == system::KERNEL_PACKAGE) {
        let file = kernel.package.files.iter().find(|file| file.path == system::KERNEL_PATH).ok_or_else(|| alloc::format!("{} has no /{}", system::KERNEL_PACKAGE, system::KERNEL_PATH))?;
        let slots = system::KernelStage::slots(&mut stage)?;
        plan.kernel = system::kernel_change(&plan, slots, file.hash);
    }
    // Every new file written under new/, whole, before the plan.
    let mut disk = OnDisk(files);
    system::clean(&mut disk)?;
    take_snapshot(files, index.sequence)?;
    if let Err(why) = stage_and_commit(files, &plan, fetched) {
        // Not committed: nothing changed, and the snapshot is nothing's.
        if what_is(files, system::PLAN)?.is_none() {
            if let Ok(Some(name)) = system::snapshot(&mut disk) {
                pkgops::forget_snapshot(files, Some(&name), &mut Printed);
                let _ = system::snapshot_forgotten(&mut disk);
            }
        }
        return Err(why);
    }
    println!("pkg: system update committed: {}", plan.shown());
    system::apply(&mut disk)?;
    println!("pkg: system update in place: {}", plan.shown());
    // Its kernel put up to be tried at the next start; if it cannot be,
    // the update is undone (the packages without their kernel are no
    // pair), and a cut before is undone by the next start.
    if let Some(kernel) = system::put_up_kernel(&mut disk, &mut stage)? {
        println!("pkg: the update's kernel {} is put up in slot {}: the next start tries it, and goes back to slot {} with the versions before if it does not come up healthy", kernel.version, kernel.tried as char, kernel.before as char);
    }
    println!("pkg: the versions before are kept: pkg system confirm once this has run, pkg system rollback to go back (the next start goes back by itself if it does not come up)");
    Ok(())
}

/// How an update's kernel is put up to be tried (J102, j102-pkg-1): not
/// decided yet - pkg holds no `efi` and no `keyring.kernels`, and gets
/// neither; who starts `kernels try --sealed` for it is the open choice
/// (TheJat-WSL's mail 548: init on pkg's asking, init at a clean
/// shutdown, or the administrator). Until then an update carrying a
/// kernel is refused before anything is written.
struct Staging;

impl system::KernelStage for Staging {
    fn slots(&mut self) -> Result<(u8, u8), String> {
        Err(alloc::format!(
            "the update carries a kernel ({}), and putting a kernel up from a system update is not built yet: nothing changed",
            system::KERNEL_PACKAGE
        ))
    }
    fn stage(&mut self, _: &str) -> Result<(), String> {
        Err(String::from("putting a kernel up from a system update is not built yet"))
    }
}

/// Every new file of `plan` written under new/, whole, then the plan
/// committed.
fn stage_and_commit(files: &Files, plan: &system::Plan, fetched: &[Fetched]) -> Result<(), String> {
    make_directories(files, system::NEW)?;
    make_directories(files, system::PREVIOUS)?;
    for one in fetched.iter() {
        for file in one.package.files.iter().filter(|file| file.kind == pkg::Kind::Directory) {
            make_directories(files, &file.path)?;
        }
    }
    for (n, (step, path)) in plan.steps.iter().enumerate() {
        if *step == system::Step::Drop {
            continue;
        }
        let to = at_root(&system::staged(n));
        let part = alloc::format!("{to}.part");
        if let Some(name) = path.strip_prefix(pkg::RECORDS).and_then(|rest| rest.strip_prefix('/')) {
            let one = fetched.iter().find(|one| one.package.header.name == name).ok_or_else(|| alloc::format!("no package for /{path}"))?;
            let record = system::Record {
                header: one.package.header.clone(),
                signer: hex(&one.package.signer.id::<crypto::Chosen>()),
                entries: one.package.files.iter().map(|file| (file.kind, file.path.clone())).collect(),
                manifest: one.package.manifest.clone(),
            };
            pkgops::put_whole(files, &to, record.text().as_bytes())?;
            continue;
        }
        let (one, file) = fetched
            .iter()
            .find_map(|one| one.package.files.iter().find(|file| file.path == *path).map(|file| (one, file)))
            .ok_or_else(|| alloc::format!("no package has /{path}"))?;
        copy_out(files, &one.path, file, &part)?;
        files.rename(&part, &to).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
    }
    system::commit(&mut OnDisk(files), plan)
}

/// The disk kept as a TaajFS snapshot before a system update, if the
/// volume takes one, and its name noted (/var/sysupdate/snapshot). A
/// snapshot noted from an update rolled back before is let go of first:
/// said, never deleted on a guess.
fn take_snapshot(files: &Files, sequence: u64) -> Result<(), String> {
    make_directories(files, system::DIRECTORY)?;
    let mut disk = OnDisk(files);
    if let Ok(Some(old)) = system::snapshot(&mut disk) {
        println!("pkg: snapshot {old} from a system update rolled back is still kept: snap delete {old} once it is not needed");
    }
    system::snapshot_forgotten(&mut disk)?;
    let name = system::snapshot_name(sequence, pkgops::now());
    match files.snapshot_take("/", &name) {
        Ok(()) => {
            if let Err(why) = system::snapshot_taken(&mut disk, &name) {
                pkgops::forget_snapshot(files, Some(&name), &mut Printed);
                return Err(alloc::format!("the snapshot's note: {why}"));
            }
            println!("pkg: the disk as it is now kept as snapshot {name} (snap rollback {name} would undo this update and all written after it)");
        }
        Err(error) => println!("pkg: no snapshot taken before the system update: {}", error.describe()),
    }
    Ok(())
}

/// After a rollback (by hand, or by pkgboot): the snapshot is left -
/// the versions before are back, and what was written since is the
/// snapshot's to undo, if anyone wants it - said, and its note let go.
fn leave_snapshot(files: &Files) {
    let mut disk = OnDisk(files);
    if let Ok(Some(name)) = system::snapshot(&mut disk) {
        println!("pkg: the disk from before the update is still kept as snapshot {name}: snap delete {name} once it is not needed");
    }
    let _ = system::snapshot_forgotten(&mut disk);
}

fn system_rollback(files: &Files) -> Result<(), String> {
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    finish_cut(files)?;
    let plan = system::rollback_by_hand(&mut OnDisk(files))?;
    println!("pkg: system update undone, the versions before back: {}", plan.shown());
    leave_snapshot(files);
    Ok(())
}

fn system_confirm(files: &Files) -> Result<(), String> {
    let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
    finish_cut(files)?;
    match system::confirm(&mut OnDisk(files))? {
        Some(plan) => {
            println!("pkg: system update confirmed ({}): the versions before let go", plan.shown());
            // The update has run: its snapshot let go too.
            match system::snapshot(&mut OnDisk(files)) {
                Ok(Some(name)) => {
                    pkgops::forget_snapshot(files, Some(&name), &mut Printed);
                    system::snapshot_forgotten(&mut OnDisk(files))?;
                }
                Ok(None) => {}
                Err(why) => eprintln!("pkg: {why}: left as it is"),
            }
        }
        None => println!("pkg: no system update is kept: nothing to confirm"),
    }
    Ok(())
}

/// `pkg publisher ...` (publishers-1, docs/design/publishers.md): the
/// publishers' keys, which sign third-party apps and nothing else.
fn publisher(files: &Files, rest: &[String], user: Option<&str>) -> Result<(), String> {
    match rest {
        [command] if command == "list" => publisher_list(files),
        [command, name, file, options @ ..] if command == "add" => {
            // A change of /packages: one at a time, under the packages'
            // lock as every other (appstore-1; mak-hand-1 put publishers-1's
            // commands under it).
            let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
            let (mut expires, mut fingerprint) = (None, None);
            let mut options = options.iter();
            while let Some(option) = options.next() {
                let value = options.next().ok_or_else(|| alloc::format!("{option} needs a value"))?;
                match option.as_str() {
                    "--expires" if expires.is_none() => expires = Some(pkg::publishers::parse_date(value).ok_or_else(|| alloc::format!("--expires {value}: not a day YYYY-MM-DD"))?),
                    "--fingerprint" if fingerprint.is_none() => fingerprint = Some(value.as_str()),
                    _ => return Err(String::from(USAGE)),
                }
            }
            publisher_add_key(files, name, file, expires, fingerprint, user)
        }
        [command, name] if command == "remove" => {
            let _lock = pkgops::lock(files, pkgops::Patience::Interruptible, &mut Printed)?;
            publisher_remove(files, name)
        }
        _ => Err(String::from(USAGE)),
    }
}

/// The list as it is on the disk: empty if there is none. One that does
/// not read is never written over.
fn read_publishers(files: &Files) -> Result<pkg::publishers::List, String> {
    let path = at_root(pkg::publishers::LIST);
    match pkgops::read_at_most(files, &path, pkg::publishers::LIST_MAX) {
        Ok(bytes) => pkg::publishers::List::parse::<crypto::Chosen>(&bytes).map_err(|bad| alloc::format!("{path}: {bad} - left as it is: mend or remove it by hand")),
        Err(_) if matches!(files.stat(&path), Err(FileError::Refused(Status::NotFound))) => Ok(pkg::publishers::List::default()),
        Err(why) => Err(why),
    }
}

fn publisher_list(files: &Files) -> Result<(), String> {
    let list = read_publishers(files)?;
    let judged = taaj::signed::publishers(files, "/", pkgops::now());
    if list.publishers.is_empty() {
        println!("no publishers trusted");
    }
    for publisher in &list.publishers {
        let expires = publisher.expires.map_or(String::from("never"), pkg::publishers::date_text);
        let state = match judged.not_taken.iter().find(|(p, _)| p.name == publisher.name) {
            Some((_, why)) => alloc::format!("not trusted now: {why}"),
            None => String::from("trusted"),
        };
        println!("{}  {}  expires {expires}  added by {}  {state}", publisher.name, pkg::publishers::hex(&publisher.id), publisher.added_by);
    }
    Ok(())
}

/// `list` put in the old one's place: written beside it, then one RENAME.
fn write_publishers(files: &Files, list: &pkg::publishers::List) -> Result<(), String> {
    match files.make_directory(&at_root(active::DIRECTORY)) {
        Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
        Err(error) => return Err(alloc::format!("/{}: {}", active::DIRECTORY, error.describe())),
    }
    pkgops::put_whole(files, &at_root(pkg::publishers::LIST), list.text().as_bytes())
}

fn publisher_add_key(files: &Files, name: &str, file: &str, expires: Option<u32>, fingerprint: Option<&str>, user: Option<&str>) -> Result<(), String> {
    use pkg::publishers::{self, hex, Publisher};
    let bytes = pkgops::read_at_most(files, file, pkg::signature::PUBLIC_HYBRID)?;
    let key = pkg::PublicKey::from_bytes(&bytes).filter(pkg::PublicKey::is_hybrid).ok_or_else(|| alloc::format!("{file}: not a hybrid public key ({} bytes): a publisher's key is hybrid, Ed25519 and ML-DSA-65 - taaj-sdk publisher makes one", pkg::signature::PUBLIC_HYBRID))?;
    let id = hex(&key.id::<crypto::Chosen>());
    if !publishers::valid_name(name) {
        return Err(alloc::format!("{name}: a publisher's name is a-z, 0-9 and '-', a letter first, at most {}", publishers::NAME_MAX));
    }
    // First use: the fingerprint shown, nothing changed - until it is
    // typed back, compared with the publisher's own.
    let Some(fingerprint) = fingerprint else {
        println!("pkg: the fingerprint of {file} is");
        println!("  {id}");
        println!("pkg: compare it with the one {name} gives you (their site, in person: `taaj-sdk publisher` prints it), then:");
        println!("  pkg publisher add {name} {file} --fingerprint {id}");
        return Err(String::from("not added: no --fingerprint"));
    };
    if fingerprint != id {
        return Err(alloc::format!("{file}'s fingerprint is {id}, not {fingerprint}: not added"));
    }
    if let Some(why) = taaj::signed::system_name(files, "/", name) {
        return Err(alloc::format!("{why}: a publisher's packages are named after it, so no publisher may take it"));
    }
    // Nor a name whose namespace holds a system package's (`rust` and
    // `rust-late`): the system's names, then those installed or in use.
    if let Some(reserved) = publishers::reserved_within(name) {
        return Err(alloc::format!("the system's package {reserved} would be in {name}'s namespace ({name} or {name}-...)"));
    }
    // (Its own packages, left in use when it was removed, are not the
    // system's: a publisher added again shows them again.)
    let in_use = pkgops::read_list(files)?;
    let published = pkgops::published_in_use(files, &in_use);
    let installed: Vec<String> = installed(files)?.into_iter().map(|record| record.header.name).collect();
    let system_in_use = in_use.packages.iter().filter(|(package, _)| !published.contains(package)).map(|(package, _)| package);
    if let Some(system) = system_in_use.chain(installed.iter()).find(|package| publishers::in_namespace(package, name)) {
        return Err(alloc::format!("the system's package {system} is in {name}'s namespace ({name} or {name}-...)"));
    }
    if taaj::signed::system_keys(files, "/").iter().any(|system| publishers::shares_half(system, &key)) {
        return Err(String::from("that key is, or shares a half with, a key the system trusts for more: never a publisher's"));
    }
    if expires.is_some_and(|day| u64::from(day) * 86_400 <= pkgops::now()) {
        return Err(String::from("--expires: that day has come already"));
    }
    let added_by = user.filter(|user| pkg::developer::valid_user(user)).unwrap_or(publishers::MACHINE);
    let publisher = Publisher::new::<crypto::Chosen>(name, key, expires, added_by).ok_or_else(|| String::from("not a publisher's key"))?;
    let mut list = read_publishers(files)?;
    list.add(publisher).map_err(|why| alloc::format!("{name}: {why}"))?;
    write_publishers(files, &list)?;
    let until = expires.map_or(String::from("no expiry"), |day| alloc::format!("until {}", publishers::date_text(day)));
    println!("pkg: publisher {name} trusted ({id}), {until}: its packages may be added with pkg add, named {name} or {name}-..., each given at most {}", pkg::packaged::ALLOWED.join(", "));
    Ok(())
}

fn publisher_remove(files: &Files, name: &str) -> Result<(), String> {
    let mut list = read_publishers(files)?;
    let gone = list.remove(name).map_err(|why| alloc::format!("{name}: {why}"))?;
    // Its packages in use, said before it goes: they stop being shown.
    // By the key id their signatures claim, unchecked - a publisher
    // expired or revoked no longer checks, and its packages are named
    // too (the second code review).
    let mut signed = Vec::new();
    for (package, version) in &pkgops::read_list(files)?.packages {
        if pkgops::claimed_id(files, package, *version) == Some(gone.id) {
            signed.push(alloc::format!("{package} {version}"));
        }
    }
    write_publishers(files, &list)?;
    println!("pkg: publisher {name} no longer trusted ({})", pkg::publishers::hex(&gone.id));
    if !signed.is_empty() {
        println!("pkg: its packages in use, no longer shown at /system and given no names: {} (pkg remove them, or add the publisher again)", signed.join(", "));
    }
    Ok(())
}

fn system(files: &Files, rest: &[String]) -> Result<(), String> {
    match rest {
        [command] if command == "list" => system_list(files),
        [command, source] if command == "update" => system_update(files, source),
        [command] if command == "rollback" => system_rollback(files),
        [command] if command == "confirm" => system_confirm(files),
        _ => Err(String::from(USAGE)),
    }
}

fn main() -> i64 {
    let line = taaj::command_line();
    let arguments = line.arguments;
    // Who is adding a publisher, as the log-in set it (K108): said in the
    // list's added-by, no more than a note - the audit log is the record.
    let user = line.environment.iter().find_map(|word| word.strip_prefix("USER=")).map(String::from);
    let Some(files) = taaj::file_service() else {
        eprintln!("pkg: started without the file service");
        return 2;
    };
    let done = match arguments.split_first() {
        Some((command, rest)) if command == "list" && rest.is_empty() => list(&files),
        Some((command, rest)) if command == "add" && !rest.is_empty() => add(&files, rest),
        Some((command, rest)) if command == "rollback" && rest.is_empty() => rollback(&files),
        Some((command, rest)) if command == "confirm" && rest.is_empty() => confirm(&files),
        Some((command, rest)) if command == "update" && rest.len() <= 1 => update(&files, rest.first()),
        Some((command, rest)) if command == "fetch" && !rest.is_empty() => fetch(&files, rest),
        Some((command, rest)) if command == "remove" && !rest.is_empty() => remove(&files, rest),
        Some((command, rest)) if command == "system" => system(&files, rest),
        Some((command, rest)) if command == "publisher" => publisher(&files, rest, user.as_deref()),
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    match done {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("pkg: {why}");
            1
        }
    }
}
