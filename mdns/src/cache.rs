//! The cache (RFC 6762 §10): records heard in responses, each until its
//! TTL runs out, within fixed bounds.
//!
//! - At most RECORDS_MAX records, and PER_NAME_MAX of one name: a flood
//!   of answers costs a bounded amount of memory. When full, the record
//!   closest to its end makes room.
//! - A TTL is kept at most TTL_MAX: a poisoned record cannot sit for a
//!   day.
//! - A goodbye (TTL 0) leaves the record one more second (§10.1).
//! - A unique record (cache flush, §10.2) ends, a second later, the
//!   records of its name, type and interface that came more than a
//!   second before it.
//! - Records are kept per interface: what one link said is not another's.

use alloc::vec::Vec;

use crate::name::Name;
use crate::wire::{Data, Record};

pub const RECORDS_MAX: usize = 512;
/// Of one name: so also the instances of one browsed type, whose PTRs
/// all have the type's name.
pub const PER_NAME_MAX: usize = 64;
/// The bytes of names and data kept, in all.
pub const BYTES_MAX: usize = 256 * 1024;
/// 75 minutes, in seconds: a shared record's usual TTL (4500 s) is kept
/// whole; a longer one is cut.
pub const TTL_MAX: u32 = 4500;
/// What a goodbye, or a flushed record, is given (§10.1, §10.2).
pub const GRACE: u64 = 1000;
/// When a record someone waits on is asked again: at these per cent of
/// its TTL, each plus up to 2% (§5.2).
pub const REFRESH_AT: [u64; 4] = [80, 85, 90, 95];

#[derive(Clone, Debug)]
pub struct Entry {
    pub on: u8,
    pub record: Record,
    /// When it came, and when it ends (ms).
    pub received: u64,
    pub expires: u64,
    /// How many of REFRESH_AT's questions were asked for it.
    pub refreshed: u8,
    /// Its random 0-2% for the refreshes, in thousandths of the TTL.
    pub jitter: u16,
}

impl Entry {
    /// The TTL left, in seconds (rounded down).
    pub fn ttl_left(&self, now: u64) -> u32 {
        (self.expires.saturating_sub(now) / 1000) as u32
    }

    /// When its next refresh question is due, if one is.
    pub fn refresh_due(&self) -> Option<u64> {
        let percent = *REFRESH_AT.get(usize::from(self.refreshed))?;
        let life = u64::from(self.record.ttl) * 1000;
        // A goodbye's or a flushed record's grace is not its life.
        if self.record.ttl == 0 || self.expires < self.received + life {
            return None;
        }
        Some(self.received + life * (percent * 10 + u64::from(self.jitter)) / 1000)
    }
}

/// What a record counts toward BYTES_MAX.
fn size(record: &Record) -> usize {
    record.name.wire_len() + record.data.canonical().len()
}

#[derive(Default)]
pub struct Cache {
    entries: Vec<Entry>,
    /// The entries' sizes added up, kept as they come and go (review 1,
    /// finding 15: summed afresh at every insert, a packet of 128 records
    /// cost 128 x 512 allocations).
    bytes: usize,
    /// Records refused or dropped for room: counted, for Status.
    pub evicted: u64,
}

impl Cache {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn entries_mut(&mut self) -> &mut [Entry] {
        &mut self.entries
    }

    /// `record`, heard on interface `on` at `now`; `jitter` its refreshes'
    /// random part (0-20, thousandths).
    pub fn insert(&mut self, on: u8, record: &Record, now: u64, jitter: u16) {
        let found = self.entries.iter().position(|entry| entry.on == on && entry.record.same(record));
        if record.ttl == 0 {
            // A goodbye: one more second for what it names, nothing new.
            if let Some(at) = found {
                let entry = &mut self.entries[at];
                entry.expires = entry.expires.min(now + GRACE);
                entry.record.ttl = 0;
            }
            return;
        }
        let ttl = record.ttl.min(TTL_MAX);
        if record.flush {
            for entry in &mut self.entries {
                if entry.on == on && entry.record.kind == record.kind && entry.record.name == record.name && !entry.record.data.same(&record.data) && entry.received + GRACE <= now {
                    entry.expires = entry.expires.min(now + GRACE);
                }
            }
        }
        let expires = now + u64::from(ttl) * 1000;
        if let Some(at) = found {
            let entry = &mut self.entries[at];
            self.bytes = self.bytes - size(&entry.record) + size(record);
            entry.record = Record { ttl, ..record.clone() };
            entry.received = now;
            entry.expires = expires;
            entry.refreshed = 0;
            entry.jitter = jitter.min(20);
            return;
        }
        let same_name: Vec<usize> = (0..self.entries.len()).filter(|&n| self.entries[n].record.name == record.name).collect();
        if same_name.len() >= PER_NAME_MAX {
            let soonest = same_name.into_iter().min_by_key(|&n| self.entries[n].expires);
            self.make_room(soonest, expires);
        } else if self.entries.len() >= RECORDS_MAX {
            let soonest = (0..self.entries.len()).min_by_key(|&n| self.entries[n].expires);
            self.make_room(soonest, expires);
        }
        let wanted = size(record);
        while self.bytes + wanted > BYTES_MAX {
            let Some(soonest) = (0..self.entries.len()).min_by_key(|&n| self.entries[n].expires) else { break };
            if self.entries[soonest].expires > expires {
                break;
            }
            self.evicted += 1;
            self.remove(soonest);
        }
        if self.bytes + wanted > BYTES_MAX {
            self.evicted += 1;
            return;
        }
        if self.entries.len() < RECORDS_MAX && self.entries.iter().filter(|entry| entry.record.name == record.name).count() < PER_NAME_MAX {
            self.bytes += wanted;
            self.entries.push(Entry { on, record: Record { ttl, ..record.clone() }, received: now, expires, refreshed: 0, jitter: jitter.min(20) });
        }
    }

    /// The entry at `victim` dropped, if it ends before a new record that
    /// would end at `expires`; else the new one is the one not kept.
    fn make_room(&mut self, victim: Option<usize>, expires: u64) {
        self.evicted += 1;
        if let Some(victim) = victim.filter(|&n| self.entries[n].expires <= expires) {
            self.remove(victim);
        }
    }

    fn remove(&mut self, at: usize) {
        let entry = self.entries.swap_remove(at);
        self.bytes -= size(&entry.record);
    }

    /// The bytes kept (BYTES_MAX at most).
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// What has ended by `now` is dropped.
    pub fn expire(&mut self, now: u64) {
        let mut bytes = self.bytes;
        self.entries.retain(|entry| {
            let keep = entry.expires > now;
            if !keep {
                bytes -= size(&entry.record);
            }
            keep
        });
        self.bytes = bytes;
    }

    /// The records of `name` of type `kind`, on any interface, still
    /// alive at `now`.
    pub fn find<'a>(&'a self, name: &'a Name, kind: u16, now: u64) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries.iter().filter(move |entry| entry.expires > now && entry.record.kind == kind && entry.record.name == *name)
    }

    /// When the next record ends.
    pub fn next_end(&self) -> Option<u64> {
        self.entries.iter().map(|entry| entry.expires).min()
    }

    /// Whether a live record with this name, type and data is kept.
    pub fn has(&self, name: &Name, kind: u16, data: &Data, now: u64) -> bool {
        self.find(name, kind, now).any(|entry| entry.record.data.same(data))
    }
}
