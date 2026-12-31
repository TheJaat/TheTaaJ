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
    /// Whether there is a file at `path` (pkg::system). A disk that can
    /// ask without reading the file says so.
    fn exists(&mut self, path: &str) -> Result<bool, String> {
        Ok(self.read(path)?.is_some())
    }
    /// `from` copied whole to `to`, made or replaced - not in one step
    /// (pkg::system writes it under a name of its own, then RENAMEs it).
    /// A disk that can copy a piece at a time does.
    fn copy(&mut self, from: &str, to: &str) -> Result<(), String> {
        let bytes = self.read(from)?.ok_or_else(|| alloc::format!("/{from} is not there to be copied"))?;
        self.write(to, &bytes)
    }
    /// `bytes` put in place at `path`: written whole under `new` (beside
    /// it), then RENAMEd over `path` - the old file or the new one, never
    /// a part. A disk that can make it durable across a restart of its
    /// file service does (pkgdisk's, through `Files::durably_renamed`,
    /// durable-saves-1): `new` synced, and renamed only if no service
    /// between lost its writes.
    fn put(&mut self, new: &str, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.write(new, bytes)?;
        self.rename(new, path)
    }
    /// `from` copied whole to `part`, then RENAMEd to `to`: `put`, for a
    /// copy.
    fn copy_put(&mut self, from: &str, part: &str, to: &str) -> Result<(), String> {
        self.copy(from, part)?;
        self.rename(part, to)
    }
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
    // Every set put in use is tried at the next start (J102), even one
    // that came up before - a rollback by hand and the same update again
    // left its mark matching, and it was never tried (update64-test's
    // boot 9, the first run). Let go first: cut off after this, the set
    // in use is only tried again.
    if disk.read(CAME_UP)?.is_some() {
        disk.remove(CAME_UP)?;
    }
    if keep && disk.read(PREVIOUS)?.is_none() {
        let old = read(disk, LIST)?.unwrap_or_default();
        disk.put(PREVIOUS_NEW, PREVIOUS, old.text().as_bytes())?;
    }
    disk.put(LIST_NEW, LIST, new.text().as_bytes())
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

// ---- at each start: an update tried, and rolled back if it did not come up

/// Written at a start that tries an updated set, holding that set's list:
/// there while it is tried. Found at the next start, it says that start
/// never came up.
pub const TRIED: &str = "packages/boot.tried";
/// The set that came up once (the text of `active` then): from then on
/// it is no longer tried at each start, though it stays kept until `pkg
/// confirm` - `pkg rollback` still goes back by hand.
pub const CAME_UP: &str = "packages/boot.good";
/// The name it is written under before it is in place.
pub const CAME_UP_NEW: &str = "packages/boot.good.new";

/// What `at_boot` found and did.
#[derive(Debug, PartialEq, Eq)]
pub enum Boot {
    /// No updated set to try: no set kept, or the one in use came up
    /// once already.
    Settled,
    /// The set in use is an update not yet seen to come up: tried now.
    Trying(Active),
    /// The start before tried this set and never came up: the set kept
    /// is back in use (the update's packages are the caller's to
    /// collect). Holds the set put back.
    RolledBack(Active),
    /// A set is kept, but its list cannot be read (damage, or a hand
    /// edit: pkg always writes a whole one). It can never be put back,
    /// so nothing is tried and nothing rolled back: the set in use stays,
    /// the markers are let go, and the caller says so at every start
    /// until `pkg confirm` lets the kept set go. Holds why.
    KeptUnreadable(String),
}

/// At each start, before anything relies on the set in use (init's
/// `pkg boot`, J102). An update's set is tried at the first start after
/// it: `TRIED` written first. If a start finds `TRIED` there, the start
/// before it never came up (`came_up` was not reached): the set kept is
/// put back, as `pkg rollback` does.
///
/// Every step is one write, RENAME or remove, and the order makes a
/// crash anywhere safe: the rollback is the RENAME, and the markers go
/// after it, so a crash between leaves no set kept and stale markers -
/// which the next start removes (Settled).
pub fn at_boot<D: Disk + ?Sized>(disk: &mut D) -> Result<Boot, String> {
    if disk.read(PREVIOUS)?.is_none() {
        // Nothing kept: nothing to try. Markers left by a rollback or a
        // confirm (by hand, or cut off) are let go.
        for marker in [TRIED, CAME_UP, CAME_UP_NEW] {
            if disk.read(marker)?.is_some() {
                disk.remove(marker)?;
            }
        }
        return Ok(Boot::Settled);
    }
    // A kept list not understood: nothing to go back to (TheJat-WSL's
    // mail 189, note 2). Before, `rollback` failed on it at every start
    // with `TRIED` left: pkgboot ended with an error each time, and the
    // updated set was never settled nor rolled back - only silently
    // tried again. Settled, loudly: the markers let go here, the reason
    // the caller's to say.
    if let Err(why) = read(disk, PREVIOUS) {
        for marker in [TRIED, CAME_UP, CAME_UP_NEW] {
            if disk.read(marker)?.is_some() {
                disk.remove(marker)?;
            }
        }
        return Ok(Boot::KeptUnreadable(why));
    }
    let in_use = disk.read(LIST)?.unwrap_or_default();
    if disk.read(CAME_UP)?.as_deref() == Some(in_use.as_slice()) {
        // A TRIED left by a `came_up` cut off after its RENAME: let go,
        // or a later update would be rolled back without being tried.
        if disk.read(TRIED)?.is_some() {
            disk.remove(TRIED)?;
        }
        return Ok(Boot::Settled);
    }
    // A TRIED that CAME_UP already holds: a `came_up` cut off after its
    // RENAME while an update made in the trial is in use - the trial came
    // up, so the newer set is tried, not rolled back untried.
    let tried = disk.read(TRIED)?;
    if tried.is_some() && tried == disk.read(CAME_UP)? {
        disk.remove(TRIED)?;
    } else if tried.is_some() {
        let back = rollback(disk)?;
        for marker in [TRIED, CAME_UP, CAME_UP_NEW] {
            if disk.read(marker)?.is_some() {
                disk.remove(marker)?;
            }
        }
        return Ok(Boot::RolledBack(back));
    }
    let trying = read(disk, LIST)?.unwrap_or_default();
    disk.write(TRIED, &in_use)?;
    Ok(Boot::Trying(trying))
}

/// The start came up (init, J102): the set being tried is marked as
/// having come up - `CAME_UP` holds its list (TRIED's, not whatever is in
/// use by now: an update made during the trial is tried at the next
/// start), written whole and put in place by a RENAME, and only then is
/// `TRIED` removed. Returns whether a set was being tried.
pub fn came_up<D: Disk + ?Sized>(disk: &mut D) -> Result<bool, String> {
    if disk.read(PREVIOUS)?.is_none() {
        return Ok(false);
    }
    let Some(tried) = disk.read(TRIED)? else { return Ok(false) };
    disk.put(CAME_UP_NEW, CAME_UP, &tried)?;
    disk.remove(TRIED)?;
    Ok(true)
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
