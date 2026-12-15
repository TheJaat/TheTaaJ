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
use pkg::switch::{self, Disk};
use pkg::{Header, Version};
use taaj::files::{open, FileError, Files};
use taaj::{eprintln, println};

// A package checked where it lies, as the packages service checks it.
#[path = "common/packagefile.rs"]
mod packagefile;

// tlsget's exchange, the body handed on.
#[path = "common/https.rs"]
mod https;

taaj::program!(main);

const USAGE: &str = "usage: pkg list | pkg add FILE... | pkg remove NAME... | pkg update [SOURCE] | pkg fetch NAME... | pkg rollback | pkg confirm";

/// A path from the disk's root, whatever this program's directory.
fn at_root(path: &str) -> String {
    alloc::format!("/{path}")
}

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

/// The disk, as pkg::switch sees it.
struct OnDisk<'a>(&'a Files);

impl Disk for OnDisk<'_> {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let mut bytes = Vec::new();
        match self.0.read(&at_root(path), |piece| bytes.extend_from_slice(piece)) {
            Ok(_) => Ok(Some(bytes)),
            Err(FileError::Refused(Status::NotFound)) => Ok(None),
            Err(error) => Err(alloc::format!("/{path}: {}", error.describe())),
        }
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.write(&at_root(path), bytes).map(|_| ()).map_err(|error| alloc::format!("/{path}: {}", error.describe()))
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.0.rename(&at_root(from), &at_root(to)).map_err(|error| alloc::format!("/{to}: {}", error.describe()))
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.0.remove(&at_root(path)).map_err(|error| alloc::format!("/{path}: {}", error.describe()))
    }
    fn files(&mut self, directory: &str) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        self.0
            .list(&at_root(directory), |name, kind, _| {
                if kind == fileserver::protocol::Kind::File {
                    names.push(String::from(name));
                }
            })
            .map_err(|error| alloc::format!("/{directory}: {}", error.describe()))?;
        Ok(names)
    }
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

/// Whether every package of `list` would have what it needs: `added`
/// as given, the others as their files say.
fn needs_met(files: &Files, list: &Active, added: &[Header]) -> Result<(), String> {
    let mut headers: Vec<Header> = added.to_vec();
    for (name, version) in &list.packages {
        if !added.iter().any(|header| header.name == *name) {
            headers.push(peek(files, name, *version)?);
        }
    }
    let all: Vec<&Header> = headers.iter().collect();
    match active::unmet(&all) {
        None => Ok(()),
        Some(why) => {
            let wanted = why.least.map(|least| alloc::format!(" {least} or later")).unwrap_or_default();
            let have = why.have.map(|have| alloc::format!(" ({have} is)")).unwrap_or_else(|| String::from(", which is not in use"));
            Err(alloc::format!("{} needs {}{wanted}{have}", why.package, why.needs))
        }
    }
}

/// `from` copied to `to`, a megabyte a commit (as `cp` copies).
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
    for (name, version) in &list.packages {
        match peek(files, name, *version) {
            Ok(header) if !header.summary.is_empty() => println!("{name} {version}  {}", header.summary),
            Ok(_) => println!("{name} {version}"),
            Err(why) => println!("{name} {version}  ({why})"),
        }
    }
    Ok(())
}

/// Each of `paths` checked and put in use; with `listed`, each must
/// also be the package its entry (the same place in `listed`) says.
fn add(files: &Files, paths: &[String], listed: Option<&[Listed]>, keep: bool) -> Result<(), String> {
    let keys = packagefile::trusted(files, "/");
    if keys.keys.is_empty() {
        return Err(alloc::format!("no keys trusted in /{}: nothing can be added", active::TRUSTED));
    }
    // Each checked, before anything is written.
    let mut added: Vec<(String, Header)> = Vec::new();
    for path in paths {
        let file = files.open(path, open::READ).map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
        let size = file.size().map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
        let index = packagefile::check(&file, size, &keys).map_err(|why| alloc::format!("{path}: {why}"))?;
        if let Some(entry) = listed.and_then(|listed| listed.get(added.len())) {
            entry.matches(&index.header).map_err(|why| alloc::format!("{path}: {why}"))?;
        }
        if added.iter().any(|(_, header)| header.name == index.header.name) {
            return Err(alloc::format!("{path}: {} is added twice", index.header.name));
        }
        added.push((path.clone(), index.header));
    }
    let mut list = read_list(files)?;
    let mut replaced = Vec::new();
    for (_, header) in &added {
        if let Some(old) = list.with(&header.name, header.version) {
            replaced.push((header.name.clone(), old, header.version));
        }
    }
    let headers: Vec<Header> = added.iter().map(|(_, header)| header.clone()).collect();
    needs_met(files, &list, &headers)?;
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
    needs_met(files, &list, &[])?;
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
    let index = repo::open::<crypto::Audited>(bytes, &trust.keys, trust.policy).map_err(|why| alloc::format!("the index: {why}"))?;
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
    let newer: Vec<String> = list
        .packages
        .iter()
        .filter(|(name, version)| index.find(name).is_some_and(|listed| listed.version > *version))
        .map(|(name, _)| name.clone())
        .collect();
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

fn main() -> i64 {
    let arguments = taaj::arguments();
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
