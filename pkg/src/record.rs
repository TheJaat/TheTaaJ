//! The update record (J102, update-2): what an update that keeps a set
//! did, beside `active.previous` - when, from which repository and index,
//! and the TaajFS snapshot taken before it, if one could be.
//!
//! ```text
//!   packages/update.record
//!     when 1797340155
//!     repository main
//!     sequence 42
//!     source https://packages.example/main
//!     snapshot pkg-update-42-1797340155
//! ```
//!
//! It is written (as `update.record.new`, then RENAMEd) before the switch
//! that keeps a set, and only then: an update made while a set is kept
//! leaves the first record, as it leaves the first set. `pkg confirm` and
//! `pkg rollback` remove it once they have done their part; `pkg list`
//! shows it. A record left with no set kept - a cut between the switch
//! failing and its clean-up - says nothing about what is in use, and is
//! removed by the next confirm, rollback or update.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::switch::Disk;

/// The record, while a set is kept.
pub const RECORD: &str = "packages/update.record";
/// The name it is written under before it is in place.
pub const RECORD_NEW: &str = "packages/update.record.new";
/// The longest record read: a few short lines.
pub const RECORD_MAX: usize = 1024;

/// What an update did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// Seconds since 1970, from the machine's clock.
    pub when: u64,
    /// The index's repository and sequence.
    pub repository: String,
    pub sequence: u64,
    /// Where the index came from, as `pkg update` was given it.
    pub source: String,
    /// The snapshot taken before the switch, if the volume could.
    pub snapshot: Option<String>,
}

/// A snapshot's name for an update: `pkg-update-SEQUENCE-WHEN` - the
/// file service's names are a-z, 0-9, '-', '.', '_' (snap-3), and these
/// are, whatever the repository is called.
pub fn snapshot_name(sequence: u64, when: u64) -> String {
    alloc::format!("pkg-update-{sequence}-{when}")
}

/// Whether `text` may be a value in a record: one line, printable, and
/// not empty.
fn one_line(text: &str) -> bool {
    !text.is_empty() && text.len() <= 512 && text.chars().all(|c| !c.is_control())
}

impl Record {
    /// Its lines, as written.
    pub fn text(&self) -> String {
        let mut out = alloc::format!("when {}\nrepository {}\nsequence {}\nsource {}\n", self.when, self.repository, self.sequence, self.source);
        if let Some(snapshot) = &self.snapshot {
            out.push_str("snapshot ");
            out.push_str(snapshot);
            out.push('\n');
        }
        out
    }

    /// Read strictly: each key once, in any order; `snapshot` may be
    /// missing (none was taken); anything else refused.
    pub fn parse(text: &str) -> Option<Record> {
        let (mut when, mut repository, mut sequence, mut source, mut snapshot) = (None, None, None, None, None);
        for line in text.lines() {
            let (key, value) = line.split_once(' ')?;
            if !one_line(value) {
                return None;
            }
            let slot_was_empty = match key {
                "when" => when.replace(value.parse::<u64>().ok()?).is_none(),
                "sequence" => sequence.replace(value.parse::<u64>().ok()?).is_none(),
                "repository" => repository.replace(value.to_string()).is_none(),
                "source" => source.replace(value.to_string()).is_none(),
                "snapshot" => snapshot.replace(value.to_string()).is_none(),
                _ => return None,
            };
            if !slot_was_empty {
                return None;
            }
        }
        Some(Record { when: when?, repository: repository?, sequence: sequence?, source: source?, snapshot })
    }

    /// Whether every value can be written and read back.
    pub fn writable(&self) -> bool {
        one_line(&self.repository) && one_line(&self.source) && self.snapshot.as_deref().map_or(true, one_line)
    }
}

/// The record, if there is one. A record not understood is an error: it
/// may name a snapshot, which nothing should delete on a guess.
pub fn read<D: Disk + ?Sized>(disk: &mut D) -> Result<Option<Record>, String> {
    let Some(bytes) = disk.read(RECORD)? else { return Ok(None) };
    if bytes.len() > RECORD_MAX {
        return Err(alloc::format!("/{RECORD} is longer than a record"));
    }
    let text = core::str::from_utf8(&bytes).map_err(|_| alloc::format!("/{RECORD} is not text"))?;
    Record::parse(text).map(Some).ok_or_else(|| alloc::format!("/{RECORD} is not a record"))
}

/// `record` put in place: written under its own name, then RENAMEd.
pub fn write<D: Disk + ?Sized>(disk: &mut D, record: &Record) -> Result<(), String> {
    if !record.writable() {
        return Err(String::from("an update record with a value of more than one line"));
    }
    disk.write(RECORD_NEW, record.text().as_bytes())?;
    disk.rename(RECORD_NEW, RECORD)
}

/// The record removed, and a copy cut off before its RENAME.
pub fn remove<D: Disk + ?Sized>(disk: &mut D) -> Result<(), String> {
    for path in [RECORD_NEW, RECORD] {
        if disk.read(path)?.is_some() {
            disk.remove(path)?;
        }
    }
    Ok(())
}

/// What `pkg list` says of it: one line.
pub fn shown(record: &Record) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(alloc::format!("{}'s index {} from {}", record.repository, record.sequence, record.source));
    parts.push(alloc::format!("at {} (seconds since 1970)", record.when));
    match &record.snapshot {
        Some(name) => parts.push(alloc::format!("the disk as it was kept as snapshot {name}")),
        None => parts.push(String::from("no snapshot (the volume takes none)")),
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests;
