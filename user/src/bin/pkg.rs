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
use pkg::active::{self, Active};
use pkg::fetch::{Download, Source};
use pkg::repo::{self, Index, Listed, Seen};
use pkg::record::{self, Record};
use pkg::switch;
use pkg::system;
use pkg::{Header, Version};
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

taaj::program!(main);

const USAGE: &str = "usage: pkg list | pkg publisher list | pkg publisher add NAME FILE [--expires YYYY-MM-DD] [--fingerprint ID] | pkg publisher remove NAME | pkg add FILE... | pkg remove NAME... | pkg update [SOURCE] | pkg fetch NAME... | pkg rollback | pkg confirm | pkg system list | pkg system update SOURCE | pkg system rollback | pkg system confirm";

/// The list in use: empty if there is none yet.
fn read_list(files: &Files) -> Result<Active, String> {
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
fn peek(files: &Files, name: &str, version: Version) -> Result<Header, String> {
    let path = at_root(&active::file(name, version));
    let mut front = Vec::new();
    let _ = files.read_from(&path, 0, |bytes| front.extend_from_slice(bytes)).map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
    pkg::peek_header(&front).map_err(|error| alloc::format!("{path}: {error}"))
}

/// `list` put in use (pkg::switch): with `keep`, an update, the set it
/// replaces kept. Then the package files no list names are removed.
fn put_in_use(files: &Files, list: &Active, keep: bool) -> Result<(), String> {
    switch::switch(&mut OnDisk(files), list, keep)?;
    // In use now: a clean-up that fails is said, and left for the next.
    if let Err(why) = switch::collect(&mut OnDisk(files)) {
        eprintln!("pkg: in use, but the old packages are not removed: {why}");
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
fn claimed_publisher(files: &Files, publishers: &pkg::publishers::List, name: &str, version: Version) -> Option<String> {
    if publishers.publishers.is_empty() {
        return None;
    }
    let id = claimed_id(files, name, version)?;
    publishers.publishers.iter().find(|publisher| publisher.id == id).map(|publisher| publisher.name.clone())
}

/// The key id the package in use as `name` at `version` claims, unchecked.
fn claimed_id(files: &Files, name: &str, version: Version) -> Option<[u8; 32]> {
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
fn published_in_use(files: &Files, list: &Active) -> Vec<String> {
    let system: Vec<[u8; 32]> = packagefile::trusted(files, "/").keys.iter().map(|key| key.id::<crypto::Chosen>()).collect();
    list.packages.iter().filter(|(name, version)| claimed_id(files, name, *version).is_none_or(|id| !system.contains(&id))).map(|(name, _)| name.clone()).collect()
}

/// `list` as the system sees it: without the publishers' packages.
fn system_only(list: &Active, published: &[String]) -> Active {
    Active { packages: list.packages.iter().filter(|(name, _)| !published.contains(name)).cloned().collect() }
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

fn list(files: &Files) -> Result<(), String> {
    let list = read_list(files)?;
    match switch::read(&mut OnDisk(files), switch::PREVIOUS) {
        Ok(Some(kept)) => {
            println!("pkg: kept until pkg confirm (pkg rollback goes back to it): {}", names(&kept));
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
        let by = claimed_publisher(files, &publishers, name, *version).map(|publisher| alloc::format!("  [published by {publisher}]")).unwrap_or_default();
        match peek(files, name, *version) {
            Ok(header) if !header.summary.is_empty() => println!("{name} {version}{by}  {}", header.summary),
            Ok(_) => println!("{name} {version}{by}"),
            Err(why) => println!("{name} {version}  ({why})"),
        }
    }
    Ok(())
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

/// Each of `paths` checked and put in use; with `listed`, each must
/// also be the package its entry (the same place in `listed`) says.
fn add(files: &Files, paths: &[String], listed: Option<&[Listed]>, keep: bool) -> Result<(), String> {
    let keys = packagefile::trusted(files, "/");
    let publishers = taaj::signed::publishers(files, "/", now());
    if keys.keys.is_empty() && publishers.taken.is_empty() {
        return Err(alloc::format!("no keys trusted in /{} and no publishers: nothing can be added", active::TRUSTED));
    }
    // Each checked, before anything is written.
    let mut added: Vec<(String, Header)> = Vec::new();
    let mut said: Vec<String> = Vec::new();
    let mut publishers_added: Vec<String> = Vec::new();
    for path in paths {
        let file = files.open(path, open::READ).map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
        let size = file.size().map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
        let (index, signer) = packagefile::check_either(&file, size, &keys, &publishers).map_err(|why| alloc::format!("{path}: {why}"))?;
        if let Some(entry) = listed.and_then(|listed| listed.get(added.len())) {
            entry.matches(&index.header).map_err(|why| alloc::format!("{path}: {why}"))?;
        }
        if added.iter().any(|(_, header)| header.name == index.header.name) {
            return Err(alloc::format!("{path}: {} is added twice", index.header.name));
        }
        if let packagefile::Signer::Publisher(publisher, _) = &signer {
            publisher_add(files, &keys, &publishers, &file, &index, publisher).map_err(|why| alloc::format!("{path}: published by {publisher}: {why}"))?;
            // What it will be given, as Android's install screen says it:
            // in a user's session all of it; elsewhere only what reaches
            // no disk (pkg::publishers::OUTSIDE_USER).
            let names: Vec<&str> = match taaj::signed::package_names(&index.manifest) {
                taaj::signed::Packaged::Signed(uses) => uses.iter().map(|&(name, _)| name).collect(),
                _ => Vec::new(),
            };
            let id = publishers.by_key(&index.signer).map(|p| pkg::publishers::hex(&p.id)).unwrap_or_default();
            said.push(alloc::format!("pkg: {} {} is published by {publisher} ({id}); it asks for {}", index.header.name, index.header.version, if names.is_empty() { String::from("no names") } else { names.join(", ") }));
            publishers_added.push(index.header.name.clone());
        } else {
            // A system package may replace a publisher's of its name: the
            // system's always wins (the design's "never squatted").
            let list = read_list(files)?;
            if let Some(version) = list.version(&index.header.name) {
                if let Some((_, Some(publisher))) = signer_in_use(files, &keys, &publishers, &index.header.name, version) {
                    said.push(alloc::format!("pkg: the system's {} {} replaces {publisher}'s package of that name", index.header.name, index.header.version));
                }
            }
        }
        added.push((path.clone(), index.header));
    }
    for line in &said {
        println!("{line}");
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
    // On the disk, each under a name of its own first: a copy cut off
    // never has a package's name.
    match files.make_directory(&at_root(active::DIRECTORY)) {
        Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
        Err(error) => return Err(alloc::format!("/{}: {}", active::DIRECTORY, error.describe())),
    }
    for (path, header) in &added {
        let to = at_root(&active::file(&header.name, header.version));
        let part = alloc::format!("{to}.part");
        copy(files, path, &part)?;
        files.rename(&part, &to).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
    }
    put_in_use(files, &list, keep)?;
    for (_, header) in &added {
        match replaced.iter().find(|(name, ..)| *name == header.name) {
            Some((_, old, _)) if *old != header.version => println!("pkg: {} {} in use, in place of {old}", header.name, header.version),
            Some(_) => println!("pkg: {} {} in use again", header.name, header.version),
            None => println!("pkg: {} {} in use", header.name, header.version),
        }
    }
    Ok(())
}

fn remove(files: &Files, names: &[String]) -> Result<(), String> {
    let mut list = read_list(files)?;
    let mut gone = Vec::new();
    for name in names {
        let version = list.without(name).ok_or_else(|| alloc::format!("{name} is not in use"))?;
        gone.push((name.clone(), version));
    }
    let published = published_in_use(files, &list);
    needs_met(files, &list, &[], &published)?;
    put_in_use(files, &list, false)?;
    for (name, version) in &gone {
        println!("pkg: {name} {version} no longer in use");
    }
    Ok(())
}

/// `bytes` as the whole of `path`: written beside it, then in its place.
fn put_whole(files: &Files, path: &str, bytes: &[u8]) -> Result<(), String> {
    let part = alloc::format!("{path}.part");
    files.write(&part, &[]).map_err(|error| alloc::format!("{part}: {}", error.describe()))?;
    for piece in bytes.chunks(protocol::WRITE_FROM_MAX) {
        files.append(&part, piece).map_err(|error| alloc::format!("{part}: {}", error.describe()))?;
    }
    files.rename(&part, path).map_err(|error| alloc::format!("{path}: {}", error.describe()))
}

/// A file of the machine's, read whole if it is at most `max` bytes.
fn read_at_most(files: &Files, path: &str, max: usize) -> Result<Vec<u8>, String> {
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
fn shown(source: &Source, file: &str) -> String {
    match source {
        Source::Https { .. } => alloc::format!("{source}{file}"),
        Source::Directory(_) => source.locate(file),
    }
}

/// `file` of the repository at `source`, whole, at most `max` bytes.
fn get_whole(files: &Files, source: &Source, file: &str, max: usize) -> Result<Vec<u8>, String> {
    match source {
        Source::Directory(_) => read_at_most(files, &source.locate(file), max),
        Source::Https { host, port, .. } => {
            let anchors = anchors(files);
            if anchors.is_empty() {
                return Err(alloc::format!("no certificates in /{}: no HTTPS server can be trusted", repo::ANCHORS));
            }
            let mut bytes = Vec::new();
            https::get(host, *port, &anchors, &source.locate(file), &mut |piece| {
                if bytes.len() + piece.len() > max {
                    return Err(alloc::format!("{file}: more than {max} bytes"));
                }
                bytes.extend_from_slice(piece);
                Ok(())
            })
            .map_err(|why| alloc::format!("{}: {why}", shown(source, file)))?;
            Ok(bytes)
        }
    }
}

/// The package `listed` from `source`, into `to`: checked as it comes
/// against the index's size and SHA-256 (fetch::Download).
fn get_package(files: &Files, source: &Source, listed: &Listed, to: &str) -> Result<(), String> {
    let from = source.locate(&listed.file());
    let name = shown(source, &listed.file());
    let mut download = Download::new(listed);
    files.write(to, &[]).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
    let mut held: Vec<u8> = Vec::new();
    let mut take = |piece: &[u8], held: &mut Vec<u8>| -> Result<(), String> {
        download.update(piece).map_err(|bad| alloc::format!("{name}: {bad}"))?;
        held.extend_from_slice(piece);
        if held.len() >= protocol::WRITE_FROM_MAX {
            files.append(to, held).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
            held.clear();
        }
        Ok(())
    };
    match source {
        Source::Directory(_) => {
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
        }
        Source::Https { host, port, .. } => {
            let anchors = anchors(files);
            https::get(host, *port, &anchors, &from, &mut |piece| take(piece, &mut held)).map_err(|why| if why.starts_with(&name) { why } else { alloc::format!("{name}: {why}") })?;
        }
    }
    if !held.is_empty() {
        files.append(to, &held).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
    }
    download.finish().map_err(|bad| alloc::format!("{name}: {bad}"))
}

fn now() -> u64 {
    taaj::realtime_ns() / 1_000_000_000
}

/// What was seen of `repository`, if anything.
fn seen(files: &Files, repository: &str) -> Result<Option<Seen>, String> {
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

/// The index in `bytes` checked: its signature by a key trusted, then
/// fresh - not older than what was seen of its repository, not expired.
fn checked(files: &Files, bytes: &[u8]) -> Result<(Index, [u8; 32]), String> {
    let trust = packagefile::trusted(files, "/");
    if trust.keys.is_empty() {
        return Err(alloc::format!("no keys trusted in /{}: no index can be taken", active::TRUSTED));
    }
    let index = repo::open::<crypto::Chosen>(bytes, &trust.keys, trust.policy).map_err(|why| alloc::format!("the index: {why}"))?;
    let digest = crypto::sha2::sha256(bytes);
    index.fresh(seen(files, &index.repository)?, &digest, now()).map_err(|why| alloc::format!("{}'s index: {why}", index.repository))?;
    Ok((index, digest))
}

/// The index at `source` taken: checked, what was seen of its
/// repository moved on, and it and its source kept.
fn take(files: &Files, source: &Source) -> Result<Index, String> {
    let bytes = get_whole(files, source, repo::INDEX, repo::INDEX_MAX)?;
    let (index, digest) = checked(files, &bytes).map_err(|why| alloc::format!("{source}: {why}"))?;
    for directory in [active::DIRECTORY, repo::SEEN] {
        match files.make_directory(&at_root(directory)) {
            Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
            Err(error) => return Err(alloc::format!("/{directory}: {}", error.describe())),
        }
    }
    // What was seen first: if the machine stops between, the index kept
    // is older than it, and refused until the next update - never an
    // older index taken.
    let seen = Seen { sequence: index.sequence, digest };
    put_whole(files, &alloc::format!("/{}/{}", repo::SEEN, index.repository), seen.text().as_bytes())?;
    put_whole(files, &at_root(repo::KEPT), &bytes)?;
    put_whole(files, &at_root(repo::SOURCE), alloc::format!("{source}\n").as_bytes())?;
    let days = index.expires.saturating_sub(now()) / 86400;
    println!("pkg: {}'s index {} taken from {source}: {} packages, good for {days} more days", index.repository, index.sequence, index.packages.len());
    Ok(index)
}

/// Where packages come from: the source kept, or `given` (then kept).
fn source(files: &Files, given: Option<&String>) -> Result<Source, String> {
    let text = match given {
        Some(text) => text.clone(),
        None => {
            let bytes = read_at_most(files, &at_root(repo::SOURCE), 4096).map_err(|_| String::from("no repository yet: pkg update SOURCE"))?;
            String::from(core::str::from_utf8(&bytes).unwrap_or("").trim_end())
        }
    };
    Source::parse(&text).map_err(|why| alloc::format!("{text}: {why}"))
}

/// The index kept, checked again as when it was taken: it may have
/// expired since, or been changed on the disk.
fn kept(files: &Files) -> Result<Index, String> {
    let bytes = read_at_most(files, &at_root(repo::KEPT), repo::INDEX_MAX).map_err(|_| String::from("no index yet: pkg update SOURCE"))?;
    checked(files, &bytes).map(|(index, _)| index)
}

/// `names` and what they need that is not in use, as `index` lists them.
fn with_needs(index: &Index, list: &Active, names: &[String]) -> Result<Vec<Listed>, String> {
    let mut wanted: Vec<Listed> = Vec::new();
    let mut queue: Vec<String> = names.to_vec();
    while let Some(name) = queue.pop() {
        if wanted.iter().any(|listed| listed.name == name) {
            continue;
        }
        let listed = index.find(&name).ok_or_else(|| alloc::format!("{name} is not in {}'s index", index.repository))?;
        for need in &listed.needs {
            let enough = |version: Version| need.least.is_none_or(|least| version >= least);
            if list.version(&need.name).is_some_and(enough) {
                continue;
            }
            // Not in the index, or too old there: left for add's own
            // check to refuse, with its reason.
            if index.find(&need.name).is_some_and(|there| enough(there.version)) {
                queue.push(need.name.clone());
            }
        }
        wanted.push(listed.clone());
    }
    Ok(wanted)
}

/// `wanted` fetched from `source` into /tmp, each checked, then added
/// as one change; the copies in /tmp removed however it ends.
fn fetch_and_add(files: &Files, source: &Source, wanted: &[Listed], keep: bool) -> Result<(), String> {
    let mut paths: Vec<String> = Vec::new();
    let mut done = Ok(());
    for listed in wanted {
        let to = alloc::format!("/tmp/{}", listed.file());
        paths.push(to.clone());
        done = get_package(files, source, listed, &to);
        if done.is_err() {
            break;
        }
        println!("pkg: {} {} fetched, {} bytes, its SHA-256 the index's", listed.name, listed.version, listed.size);
    }
    if done.is_ok() {
        done = add(files, &paths, Some(wanted), keep);
    }
    for path in &paths {
        let _ = files.remove(path);
    }
    done
}

fn update(files: &Files, given: Option<&String>) -> Result<(), String> {
    let source = source(files, given)?;
    let index = take(files, &source)?;
    let list = read_list(files)?;
    // A name a publisher's package holds that the system's index has is
    // the system's to take, whatever the versions (publishers-1's second
    // review): a publisher never keeps a system package or its update
    // out by taking its name first.
    let published = published_in_use(files, &list);
    let newer: Vec<String> = list
        .packages
        .iter()
        .filter(|(name, version)| index.find(name).is_some_and(|listed| listed.version > *version || published.contains(name)))
        .map(|(name, _)| name.clone())
        .collect();
    let list = system_only(&list, &published);
    if newer.is_empty() {
        println!("pkg: nothing in use has a newer version there");
        return Ok(());
    }
    let wanted = with_needs(&index, &list, &newer)?;
    // The first update since a confirm keeps a set: the disk kept as a
    // snapshot first, and the record of it put in place, before anything
    // is fetched or switched. An update while a set is kept leaves both.
    let first = switch::read(&mut OnDisk(files), switch::PREVIOUS)?.is_none();
    let mut taken = None;
    if first {
        record::remove(&mut OnDisk(files))?;
        let when = now();
        let name = record::snapshot_name(index.sequence, when);
        match files.snapshot_take("/", &name) {
            Ok(()) => {
                println!("pkg: the disk as it is now kept as snapshot {name} (snap rollback {name} would undo all of this update)");
                taken = Some(name);
            }
            Err(error) => println!("pkg: no snapshot taken before the update: {}", error.describe()),
        }
        let done = Record { when, repository: index.repository.clone(), sequence: index.sequence, source: alloc::format!("{source}"), snapshot: taken.clone() };
        if let Err(why) = record::write(&mut OnDisk(files), &done) {
            forget_snapshot(files, taken.as_deref());
            return Err(alloc::format!("the update's record: {why}"));
        }
    }
    let done = fetch_and_add(files, &source, &wanted, true);
    // Nothing switched: no set is kept, so neither the record nor the
    // snapshot is anything's.
    if done.is_err() && first && matches!(switch::read(&mut OnDisk(files), switch::PREVIOUS), Ok(None)) {
        forget_snapshot(files, taken.as_deref());
        let _ = record::remove(&mut OnDisk(files));
    }
    done?;
    if let Ok(Some(kept)) = switch::read(&mut OnDisk(files), switch::PREVIOUS) {
        println!("pkg: the set before is kept ({}): pkg confirm once this one has run, pkg rollback to go back", names(&kept));
    }
    Ok(())
}

fn fetch(files: &Files, names: &[String]) -> Result<(), String> {
    let source = source(files, None)?;
    let index = kept(files)?;
    let list = read_list(files)?;
    let list = system_only(&list, &published_in_use(files, &list));
    fetch_and_add(files, &source, &with_needs(&index, &list, names)?, false)
}

/// A set as one line: "base 1.0.0, hello 2.0.0", or "nothing".
fn names(list: &Active) -> String {
    if list.packages.is_empty() {
        return String::from("nothing");
    }
    let each: Vec<String> = list.packages.iter().map(|(name, version)| alloc::format!("{name} {version}")).collect();
    each.join(", ")
}

/// The snapshot `name` deleted, if there is one; said if it cannot be.
fn forget_snapshot(files: &Files, name: Option<&str>) {
    if let Some(name) = name {
        match files.snapshot_delete("/", name) {
            Ok(()) => println!("pkg: snapshot {name} deleted"),
            Err(error) => eprintln!("pkg: snapshot {name} could not be deleted ({}): snap delete {name}", error.describe()),
        }
    }
}

/// The record, if one can be read; said if not, and then left as it is:
/// it may name a snapshot, which nothing deletes on a guess.
fn the_record(files: &Files) -> Option<Record> {
    match record::read(&mut OnDisk(files)) {
        Ok(found) => found,
        Err(why) => {
            eprintln!("pkg: {why}: left as it is");
            None
        }
    }
}

fn rollback(files: &Files) -> Result<(), String> {
    let done = the_record(files);
    let back = switch::rollback(&mut OnDisk(files))?;
    println!("pkg: back to the set before the update: {}", names(&back));
    // The snapshot is left: what the update's packages wrote outside
    // /packages is still on the disk, and only it undoes that.
    if let Some(done) = done {
        if let Some(name) = &done.snapshot {
            println!("pkg: the disk from before the update is still kept as snapshot {name}: snap rollback {name} for all of it, snap delete {name} once it is not needed");
        }
        let _ = record::remove(&mut OnDisk(files));
    }
    if let Err(why) = switch::collect(&mut OnDisk(files)) {
        eprintln!("pkg: the update's packages are not removed: {why}");
    }
    Ok(())
}

fn confirm(files: &Files) -> Result<(), String> {
    let done = the_record(files);
    match switch::confirm(&mut OnDisk(files))? {
        None => println!("pkg: no set is kept: nothing to confirm"),
        Some(kept) => {
            let removed = switch::collect(&mut OnDisk(files))?;
            println!("pkg: confirmed; the set before ({}) let go, {} package files removed", names(&kept), removed.len());
        }
    }
    // The update has run: its snapshot let go too. (A record left with no
    // set kept - a cut before the switch - is let go the same way.)
    if let Some(done) = done {
        forget_snapshot(files, done.snapshot.as_deref());
        record::remove(&mut OnDisk(files))?;
    }
    Ok(())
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
        let bytes = read_at_most(files, &path, 1024 * 1024)?;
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
    finish_cut(files)?;
    if let Some(plan) = system::kept(&mut OnDisk(files))? {
        return Err(alloc::format!("a system update is kept ({}): pkg system confirm once it has run, or pkg system rollback, first", plan.shown()));
    }
    let trust = release_trust(files)?;
    let source = Source::parse(source).map_err(|why| alloc::format!("{source}: {why}"))?;
    // The index: signed by the release key, and fresh (pkg update's
    // rules: its sequence not below the last seen from that repository).
    let bytes = get_whole(files, &source, repo::INDEX, repo::INDEX_MAX)?;
    let index = repo::open::<crypto::Chosen>(&bytes, &trust.keys, trust.policy).map_err(|why| alloc::format!("{source}: the index: {why} (a system update takes the release key's alone)"))?;
    let digest = crypto::sha2::sha256(&bytes);
    index.fresh(seen(files, &index.repository)?, &digest, now()).map_err(|why| alloc::format!("{}'s index: {why}", index.repository))?;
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
    get_package(files, source, listed, &to)?;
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
    put_whole(files, &alloc::format!("/{}/{}", repo::SEEN, index.repository), Seen { sequence: index.sequence, digest }.text().as_bytes())?;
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
                forget_snapshot(files, Some(&name));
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
            put_whole(files, &to, record.text().as_bytes())?;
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
    let name = system::snapshot_name(sequence, now());
    match files.snapshot_take("/", &name) {
        Ok(()) => {
            if let Err(why) = system::snapshot_taken(&mut disk, &name) {
                forget_snapshot(files, Some(&name));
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
    finish_cut(files)?;
    let plan = system::rollback_by_hand(&mut OnDisk(files))?;
    println!("pkg: system update undone, the versions before back: {}", plan.shown());
    leave_snapshot(files);
    Ok(())
}

fn system_confirm(files: &Files) -> Result<(), String> {
    finish_cut(files)?;
    match system::confirm(&mut OnDisk(files))? {
        Some(plan) => {
            println!("pkg: system update confirmed ({}): the versions before let go", plan.shown());
            // The update has run: its snapshot let go too.
            match system::snapshot(&mut OnDisk(files)) {
                Ok(Some(name)) => {
                    forget_snapshot(files, Some(&name));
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
        [command, name] if command == "remove" => publisher_remove(files, name),
        _ => Err(String::from(USAGE)),
    }
}

/// The list as it is on the disk: empty if there is none. One that does
/// not read is never written over.
fn read_publishers(files: &Files) -> Result<pkg::publishers::List, String> {
    let path = at_root(pkg::publishers::LIST);
    match read_at_most(files, &path, pkg::publishers::LIST_MAX) {
        Ok(bytes) => pkg::publishers::List::parse::<crypto::Chosen>(&bytes).map_err(|bad| alloc::format!("{path}: {bad} - left as it is: mend or remove it by hand")),
        Err(_) if matches!(files.stat(&path), Err(FileError::Refused(Status::NotFound))) => Ok(pkg::publishers::List::default()),
        Err(why) => Err(why),
    }
}

fn publisher_list(files: &Files) -> Result<(), String> {
    let list = read_publishers(files)?;
    let judged = taaj::signed::publishers(files, "/", now());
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
    put_whole(files, &at_root(pkg::publishers::LIST), list.text().as_bytes())
}

fn publisher_add_key(files: &Files, name: &str, file: &str, expires: Option<u32>, fingerprint: Option<&str>, user: Option<&str>) -> Result<(), String> {
    use pkg::publishers::{self, hex, Publisher};
    let bytes = read_at_most(files, file, pkg::signature::PUBLIC_HYBRID)?;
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
    let in_use = read_list(files)?;
    let published = published_in_use(files, &in_use);
    let installed: Vec<String> = installed(files)?.into_iter().map(|record| record.header.name).collect();
    let system_in_use = in_use.packages.iter().filter(|(package, _)| !published.contains(package)).map(|(package, _)| package);
    if let Some(system) = system_in_use.chain(installed.iter()).find(|package| publishers::in_namespace(package, name)) {
        return Err(alloc::format!("the system's package {system} is in {name}'s namespace ({name} or {name}-...)"));
    }
    if taaj::signed::system_keys(files, "/").iter().any(|system| publishers::shares_half(system, &key)) {
        return Err(String::from("that key is, or shares a half with, a key the system trusts for more: never a publisher's"));
    }
    if expires.is_some_and(|day| u64::from(day) * 86_400 <= now()) {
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
    for (package, version) in &read_list(files)?.packages {
        if claimed_id(files, package, *version) == Some(gone.id) {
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
        Some((command, rest)) if command == "add" && !rest.is_empty() => add(&files, rest, None, false),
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
