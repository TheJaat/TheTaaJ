//! pkg - the packages in use (J99): what /system shows.
//!
//!   pkg list              the packages in use: name, version, summary
//!   pkg add FILE...       each checked - signed by a key trusted, its
//!                         needs in use or among those added - put in
//!                         /packages, and in use: all of them, or none
//!   pkg remove NAME...    no longer in use, and their files gone; not
//!                         if a package left in use needs one of them
//!
//! A package is never unpacked: its file goes to /packages as it was
//! signed, and the packages service shows its files at /system. What
//! is in use is the list /packages/active (pkg::active): every change
//! here - one package or several, added, replaced or removed - is one
//! new list put in the old one's place, a RENAME over it, which the
//! disk makes in one step. A crash leaves the old set or the new one.
//! The packages a new list names are on the disk before it; files only
//! the old list named are removed after.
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
use pkg::{Header, Version};
use taaj::files::{open, FileError, Files};
use taaj::{eprintln, println};

// A package checked where it lies, as the packages service checks it.
#[path = "common/packagefile.rs"]
mod packagefile;

taaj::program!(main);

const USAGE: &str = "usage: pkg list | pkg add FILE... | pkg remove NAME...";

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

/// `list` put in use: written beside the list, then in its place.
fn put_in_use(files: &Files, list: &Active) -> Result<(), String> {
    let new = at_root(active::LIST_NEW);
    files.write(&new, list.text().as_bytes()).map_err(|error| alloc::format!("{new}: {}", error.describe()))?;
    files.rename(&new, &at_root(active::LIST)).map_err(|error| alloc::format!("/{}: {}", active::LIST, error.describe()))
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

fn add(files: &Files, paths: &[String]) -> Result<(), String> {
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
    put_in_use(files, &list)?;
    // Only then are the versions replaced let go.
    for (name, old, new) in &replaced {
        if old != new {
            let _ = files.remove(&at_root(&active::file(name, *old)));
        }
    }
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
    put_in_use(files, &list)?;
    for (name, version) in &gone {
        let _ = files.remove(&at_root(&active::file(name, *version)));
        println!("pkg: {name} {version} no longer in use");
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
        Some((command, rest)) if command == "add" && !rest.is_empty() => add(&files, rest),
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
