//! Switching the set in use (J102): an update is a new `active` list in
//! the old one's place, and the old list kept, with every package it
//! names, until the new set has run.
//!
//! ```text
//!   packages/
//!     active            the set in use
//!     active.previous   the set an update replaced, while it is kept:
//!                       `pkg rollback` puts it back, `pkg confirm`
//!                       lets it go
//!     NAME-X.Y.Z.pkg    each package either list names
//! ```
//!
//! Every step is a file written under a name of its own and then
//! RENAMEd into place - one step on the disk - so a crash anywhere
//! leaves the old set in use or the new one, never a mix:
//!
//!   - `switch`: the packages the new set needs are on the disk already
//!     (the caller's). If the change keeps the old set and none is kept
//!     yet, the old list is copied to `active.previous` (written as
//!     `active.previous.new`, renamed); then the new list goes in place
//!     of `active` (as `active.new`, renamed). While both are there,
//!     neither's packages are touched.
//!   - `rollback`: `active.previous` RENAMEd over `active`: one step.
//!   - `confirm`: `active.previous` removed: one step.
//!   - `collect`, after each: a package file neither list names is
//!     removed, and so is what a copy cut off left (`.pkg.part`). It
//!     reads both lists first, and removes nothing if either cannot be
//!     read: a list it does not understand is no list to clean up after.
//!
//! An update made while an older set is still kept keeps that one: the
//! set kept is the last one confirmed, and a set never confirmed is
//! never the one to go back to. A change that is not an update (`pkg
//! add`, `pkg remove`) keeps nothing of its own, but takes nothing a
//! kept set needs.

use alloc::string::String;
use alloc::vec::Vec;

use crate::active::{self, Active, DIRECTORY, LIST, LIST_NEW};

/// The set an update replaced, while it is kept.
pub const PREVIOUS: &str = "packages/active.previous";
/// The name it is written under before it is in place.
pub const PREVIOUS_NEW: &str = "packages/active.previous.new";

/// What `switch` and the rest need of a disk, paths from its root. A
/// RENAME replaces what is at `to`, in one step.
pub trait Disk {
    /// The whole file; None if there is none.
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String>;
    /// The whole file, made or replaced - not in one step.
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
    fn remove(&mut self, path: &str) -> Result<(), String>;
    /// The names of the files (not directories) in `directory`.
    fn files(&mut self, directory: &str) -> Result<Vec<String>, String>;
}

/// The list at `path`: None if there is no file.
pub fn read<D: Disk + ?Sized>(disk: &mut D, path: &str) -> Result<Option<Active>, String> {
    let Some(bytes) = disk.read(path)? else { return Ok(None) };
    let text = core::str::from_utf8(&bytes).map_err(|_| alloc::format!("/{path} is not text"))?;
    Active::parse(text).map(Some).map_err(|bad| alloc::format!("/{path}, line {}: not \"NAME X.Y.Z\"", bad.0))
}

/// `new` in use. With `keep`, the set it replaces is kept (unless an
/// older one is kept already). The packages `new` names must be on the
/// disk before this.
pub fn switch<D: Disk + ?Sized>(disk: &mut D, new: &Active, keep: bool) -> Result<(), String> {
    if keep && disk.read(PREVIOUS)?.is_none() {
        let old = read(disk, LIST)?.unwrap_or_default();
        disk.write(PREVIOUS_NEW, old.text().as_bytes())?;
        disk.rename(PREVIOUS_NEW, PREVIOUS)?;
    }
    disk.write(LIST_NEW, new.text().as_bytes())?;
    disk.rename(LIST_NEW, LIST)
}

/// The set kept put back in use. Returns it.
pub fn rollback<D: Disk + ?Sized>(disk: &mut D) -> Result<Active, String> {
    let previous = read(disk, PREVIOUS)?.ok_or_else(|| String::from("no set is kept to go back to: nothing was updated since the last pkg confirm"))?;
    disk.rename(PREVIOUS, LIST)?;
    Ok(previous)
}

/// The set kept let go. Returns it, if one was kept.
pub fn confirm<D: Disk + ?Sized>(disk: &mut D) -> Result<Option<Active>, String> {
    let previous = match read(disk, PREVIOUS) {
        Ok(previous) => previous,
        // Not understood: let go all the same - it could never be put
        // back - and say what it was not.
        Err(_) => Some(Active::default()),
    };
    if previous.is_some() {
        disk.remove(PREVIOUS)?;
    }
    Ok(previous)
}

/// The package files no list names removed, and copies cut off. Returns
/// their names. Nothing is removed if a list cannot be read.
pub fn collect<D: Disk + ?Sized>(disk: &mut D) -> Result<Vec<String>, String> {
    let mut named: Vec<String> = Vec::new();
    for path in [LIST, PREVIOUS] {
        if let Some(list) = read(disk, path)? {
            named.extend(list.packages.iter().map(|(name, version)| active::file(name, *version)));
        }
    }
    let mut removed = Vec::new();
    for name in disk.files(DIRECTORY)? {
        let path = alloc::format!("{DIRECTORY}/{name}");
        let package = name.ends_with(".pkg") || name.ends_with(".pkg.part");
        if package && !named.contains(&path) {
            disk.remove(&path)?;
            removed.push(name);
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests;
