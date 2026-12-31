//! A pool in the file service (fs-pool-1, phase 3; taajfs-pools.md part
//! 4): the POOL request's kinds answered on a volume on a pool
//! (`Volume<Cache<Pool<M>>>`), and the walk - a scrub asked for, or the
//! resilver of a member being rebuilt - stepped between requests.
//!
//! Where new devices come from is the service's (`Disks`: mnt's other
//! disks and their partitions); this module checks, changes and tells,
//! host-tested. Only a root channel that may change files is answered
//! (`admin_allowed`, as TRIM and QUOTA_SET): a user who is not an
//! administrator is given mnt only to read (users.md), and is refused
//! ReadOnly, the status included.
//!
//! The answer to a kind that changes the pool: OK with a payload whose
//! first byte is DONE or REFUSED, then the words - what was done, or why
//! not. A refused change has changed nothing (`Volume::pool_change`).

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use taajfs::pool::{id_text, Pool, ID_SIZE};
use taajfs::{BlockDevice, Cache, Scrub, Volume};

use crate::protocol::Status;

/// The kinds, in the low byte of POOL's `number`.
pub const STATUS: u64 = 0;
/// A scrub: every block the tree reaches read on every side, a bad side
/// mended from a good one - in the background, between requests. Answered
/// at once; POOL STATUS says how far it is.
pub const SCRUB: u64 = 1;
/// `data`: text8s OLD, NEW.
pub const REPLACE: u64 = 2;
/// `data`: text8s EXISTING, NEW.
pub const ATTACH: u64 = 3;
/// `data`: text8 MEMBER.
pub const DETACH: u64 = 4;
pub const OFFLINE: u64 = 5;
/// `data`: text8 MEMBER; DISCARD to take it back as a new disk.
pub const ONLINE: u64 = 6;
/// `data`: columns (u16), sides (u16), the stripe unit (u32), then a
/// text8 per device, column by column. Columns and sides 0: the EMPTY
/// group finished, given its devices.
pub const ADD: u64 = 7;
/// A pool refused at start for a split brain, assembled from the members
/// `data` names (text8s), the others overwritten (`pool import --only`).
/// Answered by the service that keeps the refused pool (mnt), not here.
pub const IMPORT: u64 = 8;
pub const KIND: u64 = 0xFF;
/// A new device that holds something else written over (`--force`).
pub const FORCE: u64 = 1 << 8;
/// ONLINE's: the member taken back as a new disk.
pub const DISCARD: u64 = 1 << 9;

/// The payload's first byte: the change was made.
pub const DONE: u8 = 0;
/// The payload's first byte: refused, nothing changed.
pub const REFUSED: u8 = 1;

/// Blocks a step of the walk scrubs at most: a step is a few milliseconds
/// on a disk, so a request waits little behind one.
const WALK_BUDGET: usize = 32;
/// After a walk that left members being rebuilt (a block no side could
/// be read of), the next one waits this long: a disk failing is not read
/// without pause.
const RETRY_MS: u64 = 60_000;

/// Where a pool's devices come from and go (mnt: the disks besides the
/// system's and their TaajFS partitions, by the names `install --list`
/// gives: `disk`, `disk.2`, `disk.2:1`).
pub trait Disks<M> {
    /// The device `name` names, to be member `id` of pool `pool`. Refused,
    /// said why: none such, or in use (mounted elsewhere, another pool's,
    /// a member of this one already).
    fn open(&mut self, name: &str, pool: &[u8; ID_SIZE], id: &[u8; ID_SIZE]) -> Result<M, String>;
    /// The member of `pool` the device `name` names holds, if any.
    fn member_of(&mut self, name: &str, pool: &[u8; ID_SIZE]) -> Option<[u8; ID_SIZE]>;
    /// The name of the device of member `id` of `pool`.
    fn name_of(&self, pool: &[u8; ID_SIZE], id: &[u8; ID_SIZE]) -> Option<String>;
    /// The members `pool` lists now: every device given to it for another
    /// is let go (a change refused, a member detached or replaced).
    fn listed(&mut self, pool: &[u8; ID_SIZE], ids: &[[u8; ID_SIZE]]);
    /// A new member id, random.
    fn new_id(&mut self) -> [u8; ID_SIZE];
    /// Milliseconds since some start, for the walk's pauses and times.
    fn now_ms(&self) -> u64;
}

/// What a store on a pool does for POOL (`crate::disk::DiskStore`).
pub trait PoolOps<D: BlockDevice> {
    /// A POOL request's kind (`number`) with `data`: the answer's payload.
    fn request(&mut self, volume: &mut Volume<D>, number: u64, data: &[u8]) -> Result<Vec<u8>, Status>;
    /// Whether a step is owed: a walk to take, or lines for the log.
    /// (With `&mut`: the pool is reached without the block cache's lock,
    /// which a reader may hold.)
    fn owed(&mut self, volume: &mut Volume<D>) -> bool;
    /// Milliseconds until a walk now paused (`RETRY_MS`) is owed - for
    /// the service's wait, which has no other reason to wake for it on
    /// an idle pool. None if none waits for a pause.
    fn due_in_ms(&mut self, volume: &mut Volume<D>) -> Option<u64>;
    /// One step of the walk, if one is owed; the lines for the log.
    fn step(&mut self, volume: &mut Volume<D>) -> Vec<String>;
    /// Whether a walk runs (the store's own SCRUB waits for it).
    fn walking(&self) -> bool;
    /// Whether the pool's mount is over (a commit failed).
    fn ended(&mut self, volume: &mut Volume<D>) -> bool;
}

/// The walk under way.
struct Walk {
    scrub: Scrub,
    /// Asked for by POOL SCRUB (not a resilver alone).
    asked: bool,
    began: u64,
    /// The last tenth of the way told.
    told: u64,
    steps: u64,
}

/// POOL on a volume on `Pool<M>` behind the block cache.
pub struct PoolAdmin<M: BlockDevice> {
    disks: Box<dyn Disks<M>>,
    pool: [u8; ID_SIZE],
    walk: Option<Walk>,
    /// A scrub asked for while none could start yet.
    scrub_asked: bool,
    /// No automatic walk before this (`RETRY_MS`).
    pause_until: u64,
    /// The last walk's end, said in the status.
    last: Option<String>,
    /// Every member the pool has listed while this runs: a device given
    /// and not taken is let go, one the pool held never (a removed
    /// member's slots are cleared commits later, by the pool, which
    /// keeps its device: no other owner may have it meanwhile).
    held: Vec<[u8; ID_SIZE]>,
}

impl<M: BlockDevice> PoolAdmin<M> {
    pub fn new(disks: Box<dyn Disks<M>>, pool: [u8; ID_SIZE]) -> PoolAdmin<M> {
        PoolAdmin { disks, pool, walk: None, scrub_asked: false, pause_until: 0, last: None, held: Vec::new() }
    }

    /// A member named by its id (32 hex digits) or by its device's name.
    fn member(&mut self, text: &str) -> Result<[u8; ID_SIZE], String> {
        if let Some(id) = parse_id(text) {
            return Ok(id);
        }
        self.disks.member_of(text, &self.pool).ok_or_else(|| format!("{text}: no member of this pool by that id or device"))
    }

    fn settle(&mut self, pool: &Pool<M>) {
        for member in &pool.config().members {
            if !self.held.contains(&member.id) {
                self.held.push(member.id);
            }
        }
        self.disks.listed(&self.pool, &self.held);
    }

    fn status(&self, volume: &mut Volume<Cache<Pool<M>>>) -> String {
        let pool: &Pool<M> = volume.device_mut().device_mut();
        let disks = &self.disks;
        let id = self.pool;
        let mut out = pool.status_named(&|member| disks.name_of(&id, member));
        let volume: &Volume<Cache<Pool<M>>> = volume;
        match &self.walk {
            Some(walk) => {
                let what = if walk.asked { "scrub" } else { "resilver" };
                out.push_str(&format!("  {what} under way: {}% ({} blocks read of about {})\n", percent(volume, &walk.scrub), walk.scrub.counts().pairs, used(volume)));
            }
            None if self.scrub_asked => out.push_str("  scrub asked for: waiting to start\n"),
            None => {}
        }
        if let Some(last) = &self.last {
            out.push_str(&format!("  last walk: {last}\n"));
        }
        out
    }

    /// A change of the members, made through the volume: the words.
    fn change(&mut self, volume: &mut Volume<Cache<Pool<M>>>, number: u64, data: &[u8]) -> Result<String, String> {
        let names = || crate::protocol::text8_list(data).ok_or_else(|| String::from("the names are not text8s"));
        let pool_id = self.pool;
        match number & KIND {
            REPLACE | ATTACH => {
                let [old, new] = names()?[..] else { return Err(String::from("two names: the member, and the new device")) };
                let (old, new) = (String::from(old), String::from(new));
                let member = self.member(&old)?;
                let id = self.disks.new_id();
                let device = self.disks.open(&new, &pool_id, &id)?;
                let replace = number & KIND == REPLACE;
                let result = volume.pool_change(|c| if replace { c.device_mut().replace(&member, device, id) } else { c.device_mut().attach(&member, device, id) });
                result.map(|()| format!("{new} is member {} {}, being rebuilt", id_text(&id), if replace { format!("in {}'s place", id_text(&member)) } else { format!("beside {}", id_text(&member)) }))
            }
            DETACH | OFFLINE | ONLINE => {
                let [text] = names()?[..] else { return Err(String::from("one name: the member")) };
                let text = String::from(text);
                let member = self.member(&text)?;
                let discard = number & DISCARD != 0;
                match number & KIND {
                    DETACH => volume.pool_change(|c| c.device_mut().detach(&member)).map(|()| format!("member {} removed", id_text(&member))),
                    OFFLINE => volume.pool_change(|c| c.device_mut().offline(&member)).map(|()| format!("member {} taken out", id_text(&member))),
                    _ => volume.pool_change(|c| c.device_mut().online(&member, discard)).map(|()| format!("member {} back, being rebuilt", id_text(&member))),
                }
            }
            ADD => {
                let field = |at: usize, n: usize| data.get(at..at + n).ok_or_else(|| String::from("the shape is not whole"));
                let columns = u16::from_le_bytes(field(0, 2)?.try_into().expect("2"));
                let sides = u16::from_le_bytes(field(2, 2)?.try_into().expect("2"));
                let unit = u32::from_le_bytes(field(4, 4)?.try_into().expect("4"));
                let list = crate::protocol::text8_list(&data[8..]).ok_or_else(|| String::from("the names are not text8s"))?;
                let list: Vec<String> = list.into_iter().map(String::from).collect();
                if list.is_empty() || list.iter().enumerate().any(|(n, name)| list[..n].contains(name)) {
                    return Err(String::from("each device named once, at least one"));
                }
                let finish = columns == 0 && sides == 0;
                let mut devices = Vec::with_capacity(list.len());
                let mut ids = Vec::with_capacity(list.len());
                for name in &list {
                    // Finishing: a device that is a member of the group
                    // already keeps its id.
                    let id = match finish.then(|| self.disks.member_of(name, &pool_id)).flatten() {
                        Some(id) => id,
                        None => self.disks.new_id(),
                    };
                    devices.push(self.disks.open(name, &pool_id, &id)?);
                    ids.push(id);
                }
                let total = volume.pool_add(|c| {
                    let pool = c.device_mut();
                    if finish {
                        pool.finish_add(devices)
                    } else {
                        Ok((pool.add(devices, &ids, columns, sides, unit)?, true))
                    }
                })?;
                Ok(format!("the volume is {total} blocks"))
            }
            _ => Err(String::from("not a change of the members")),
        }
    }
}

impl<M: BlockDevice> PoolOps<Cache<Pool<M>>> for PoolAdmin<M> {
    fn request(&mut self, volume: &mut Volume<Cache<Pool<M>>>, number: u64, data: &[u8]) -> Result<Vec<u8>, Status> {
        if number & !(KIND | FORCE | DISCARD) != 0 {
            return Err(Status::BadRequest);
        }
        match number & KIND {
            STATUS => Ok(self.status(volume).into_bytes()),
            SCRUB => {
                if self.walk.as_ref().is_some_and(|w| w.asked) || self.scrub_asked {
                    return Ok(answer(DONE, "a scrub is under way already"));
                }
                // A resilver running is a whole walk too: the scrub is the
                // next one.
                self.scrub_asked = true;
                self.pause_until = 0;
                Ok(answer(DONE, "scrub started: every block the tree reaches read on every side, in the background (pool status says how far)"))
            }
            REPLACE | ATTACH | DETACH | OFFLINE | ONLINE | ADD => {
                volume.device_mut().device_mut().set_overwrite(number & FORCE != 0);
                let before = volume.device_mut().device_mut().applied();
                let done = self.change(volume, number, data);
                let pool = volume.device_mut().device_mut();
                // Made, and the commit after it failed: not "refused" -
                // the change is the pool's, and lands with the next commit.
                let done = match done {
                    Err(why) if pool.applied() != before && pool.ended() => Ok(format!("made, but the commit after it failed ({why}) and the pool's mount is over: whether it landed, mnt's next start says")),
                    Err(why) if pool.applied() != before => Ok(format!("made, but the commit after it failed ({why}): it lands with the next commit")),
                    done => done,
                };
                pool.set_overwrite(false);
                pool.drop_staged();
                // Devices given and not taken (refused), or left (a
                // detach): let go.
                let pool: &Pool<M> = pool;
                self.settle(pool);
                // A member made RESILVERING: rebuilt from the next step.
                self.pause_until = 0;
                Ok(match done {
                    Ok(words) => answer(DONE, &words),
                    Err(why) => answer(REFUSED, &why),
                })
            }
            IMPORT => Ok(answer(REFUSED, "the pool is mounted: `pool import --only` is for a pool refused at start for a split brain")),
            _ => Err(Status::BadRequest),
        }
    }

    fn owed(&mut self, volume: &mut Volume<Cache<Pool<M>>>) -> bool {
        let pool: &Pool<M> = volume.device_mut().device_mut();
        if pool.has_events() {
            return true;
        }
        if pool.ended() {
            return false;
        }
        let rebuilding = pool.resilver_stamp().is_some();
        self.walk.is_some() || ((self.scrub_asked || rebuilding) && self.disks.now_ms() >= self.pause_until)
    }

    fn due_in_ms(&mut self, volume: &mut Volume<Cache<Pool<M>>>) -> Option<u64> {
        let pool: &Pool<M> = volume.device_mut().device_mut();
        if self.walk.is_some() || pool.ended() || !(self.scrub_asked || pool.resilver_stamp().is_some()) {
            return None;
        }
        let now = self.disks.now_ms();
        (now < self.pause_until).then(|| self.pause_until - now)
    }

    fn walking(&self) -> bool {
        self.walk.is_some()
    }

    fn ended(&mut self, volume: &mut Volume<Cache<Pool<M>>>) -> bool {
        volume.device_mut().device_mut().ended()
    }

    fn step(&mut self, volume: &mut Volume<Cache<Pool<M>>>) -> Vec<String> {
        let mut lines = Vec::new();
        let now = self.disks.now_ms();
        let (ended, stamp) = {
            let pool: &Pool<M> = volume.device_mut().device_mut();
            (pool.ended(), pool.resilver_stamp())
        };
        let rebuilding = stamp.is_some();
        // A change made during the walk whose commit failed (the stamp
        // u64::MAX): this walk could not end with its targets ONLINE.
        // Stopped, and started again below - whose start commits first.
        if stamp == Some(u64::MAX) {
            if let Some(walk) = self.walk.take() {
                volume.scrub_stop();
                self.scrub_asked |= walk.asked;
            }
        }
        // A member being rebuilt whose change has not committed yet (one
        // found back, or stale, at the mount; a device an import took back;
        // a change whose commit failed without ending the mount):
        // `scrub_start` commits it first. If that commit fails, the walk
        // waits RETRY_MS - never started again at once.
        if self.walk.is_none() && !ended && now >= self.pause_until {
            if self.scrub_asked || rebuilding {
                match volume.scrub_start() {
                    Ok(scrub) => {
                        let asked = self.scrub_asked;
                        self.scrub_asked = false;
                        lines.push(String::from(if asked { "scrub started: every block read on every side" } else { "resilver started: the members being rebuilt given every block" }));
                        self.walk = Some(Walk { scrub, asked, began: now, told: 0, steps: 0 });
                    }
                    Err(error) => {
                        let pool: &Pool<M> = volume.device_mut().device_mut();
                        if pool.ended() {
                            lines.push(format!("the walk could not start: {error}; the pool's mount is over"));
                        } else {
                            lines.push(format!("the walk could not start: {error}; again in a minute"));
                        }
                        self.pause_until = now + RETRY_MS;
                    }
                }
            }
        }
        if let Some(mut walk) = self.walk.take() {
            match volume.scrub_step(&mut walk.scrub, WALK_BUDGET) {
                Ok(false) => {
                    walk.steps += 1;
                    let tenth = percent(volume, &walk.scrub) / 10;
                    if tenth > walk.told {
                        walk.told = tenth;
                        lines.push(format!("{} {}%", if walk.asked { "scrub" } else { "resilver" }, tenth * 10));
                    }
                    self.walk = Some(walk);
                }
                Ok(true) => {
                    let c = walk.scrub.counts();
                    let what = if walk.asked { "scrub" } else { "resilver" };
                    let mut said = format!("{what} done: {} blocks read, {} mended, {} lost, {} unknown, {} not read (a device's error); {} steps in {} ms", c.pairs, c.mended, c.lost, c.unknown, c.errors, walk.steps + 1, now.saturating_sub(walk.began));
                    if walk.scrub.resilvered() {
                        said.push_str("; the members rebuilt are ONLINE");
                    } else if volume.device_mut().device_mut().resilver_stamp().is_some() {
                        // (Waiting for another walk - a block not read, a
                        // side not written - or, by no path known, not
                        // ended for another reason: paused either way.)
                        said.push_str("; members are still being rebuilt: the next walk in a minute");
                        self.pause_until = now + RETRY_MS;
                    }
                    lines.push(said.clone());
                    self.last = Some(said);
                    let pool: &Pool<M> = volume.device_mut().device_mut();
                    self.settle(pool);
                }
                Err(error) => {
                    volume.scrub_stop();
                    // A scrub asked for goes again too, not only a resilver.
                    self.scrub_asked |= walk.asked;
                    let said = format!("the walk stopped: {error}; again in a minute");
                    lines.push(said.clone());
                    self.last = Some(said);
                    self.pause_until = now + RETRY_MS;
                }
            }
        }
        lines.extend(volume.device_mut().device_mut().take_events());
        lines
    }
}

fn answer(first: u8, words: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(words.len() + 1);
    out.push(first);
    out.extend_from_slice(words.as_bytes());
    out
}

/// The blocks the volume uses now: what a whole walk reads, about.
fn used<D: BlockDevice>(volume: &Volume<D>) -> u64 {
    volume.superblock().total_blocks.saturating_sub(volume.free_blocks())
}

/// How far the walk is, in percent: blocks read of those in use (below
/// 100 until it is done: blocks written meanwhile add to the way).
fn percent<D: BlockDevice>(volume: &Volume<D>, scrub: &Scrub) -> u64 {
    (scrub.counts().pairs.saturating_mul(100) / used(volume).max(1)).min(99)
}

/// A member id written as 32 hex digits.
pub fn parse_id(text: &str) -> Option<[u8; ID_SIZE]> {
    if text.len() != 2 * ID_SIZE || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut id = [0u8; ID_SIZE];
    for (n, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * n..2 * n + 2], 16).ok()?;
    }
    Some(id)
}

/// How a disk answered when the pools' search asked its size (mnt).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskAnswer {
    /// Its size: its places are read for members.
    Size,
    /// Nothing in the drive.
    NoMedium,
    /// Its channel closed: nobody receives on it.
    Closed,
    /// Any other failure: a driver there that did not say.
    Failed,
}

/// What a disk that gave no size is to the pools' search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskSeen {
    /// Nobody there: no member, said in the log. No degraded mount is
    /// held back for it.
    Absent,
    /// A device that may hold a member and could not be read: no pool is
    /// mounted degraded meanwhile (a passing error must not choose the
    /// side, nor the floor miss that member).
    Unreadable,
}

/// A disk's answer judged at mnt's start (taajfs-pools.md part 4): a
/// closed channel, or no medium, is nobody there; any other failure is a
/// driver there that did not say, and may hide a member.
///
/// What is provable: the registry proves only that the name exists -
/// init registers every installer's name whether a disk is behind it or
/// not - and a channel closed looks the same whoever closed it: init for
/// a missing disk, a SATA driver for a port with no disk, or a driver
/// that ended (started once, unwatched, never again). mnt's look at the
/// start is its first ask of each disk, so nothing it has seen tells a
/// driver that failed at its own start from no disk. That one is taken
/// as absent, as a disk pulled out is: `degraded` is the administrator's
/// word that the pool goes on without what is not there. (Proving more
/// needs init and the SATA driver to answer "no disk" on an empty name
/// instead of closing it; a closed channel would then be a driver gone.)
pub fn disk_seen(answer: DiskAnswer) -> Option<DiskSeen> {
    match answer {
        DiskAnswer::Size => None,
        DiskAnswer::NoMedium | DiskAnswer::Closed => Some(DiskSeen::Absent),
        DiskAnswer::Failed => Some(DiskSeen::Unreadable),
    }
}

/// ADD's `data`: the shape, then the devices' names.
pub fn add_data(columns: u16, sides: u16, unit: u32, names: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&columns.to_le_bytes());
    out.extend_from_slice(&sides.to_le_bytes());
    out.extend_from_slice(&unit.to_le_bytes());
    out.extend_from_slice(&crate::protocol::text8s(names));
    out
}

#[cfg(test)]
mod tests;
