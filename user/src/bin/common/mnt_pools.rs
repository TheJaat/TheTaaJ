//! mnt's pools (fs-pool-1, phase 3; taajfs-pools.md part 4): at mnt's
//! start every disk besides the system's, and every TaajFS partition on
//! one, is read for a pool's slots; each pool found is assembled from its
//! members (by their labels: in any order, on any disk), mounted on the
//! block cache, and served in /mnt at the name /etc/mnt/pools gives its
//! id - `pool`, `pool.2` ... where none - degraded (a member missing)
//! only where that file says `degraded`. One refused - a member missing
//! without it, a split brain - is said in the log, naming why, and kept:
//! `pool import NAME --only MEMBER...` assembles it from the side named.
//!
//! /etc/mnt/pools: a line a pool, `ID NAME [degraded]`; `#` begins a
//! comment.
//!
//! The disks are named as /mnt names them - `disk`, `disk.2`, `disk.3` -
//! and a TaajFS partition by its place among the disk's TaajFS
//! partitions after a colon: `disk.2:1`. Which device each pool holds,
//! and which disks are mounted plainly, is kept here (`Claims`): a disk
//! one pool holds is not mounted as a plain volume, nor given to another
//! pool, and a disk mounted plainly is given to no pool.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use fileserver::mounts::{mount_name, DISKS, STICKS};
use fileserver::pool::{disk_seen, DiskAnswer, DiskSeen, Disks, PoolAdmin};
use fileserver::{DiskStore, Store};
use taaj::disk::{Disk, DiskError, Region, Window};
use taaj::files::Files;
use taaj::{println, Handle};
use taajfs::pool::{id_text, parse_slot, Options, Pool, ID_SIZE};
use taajfs::{BlockDevice, Cache};

/// A claimed device whose member is not known (its slot did not read at
/// the mount): kept claimed while mnt runs. No member id is all zeros.
const UNKNOWN: [u8; ID_SIZE] = [0; ID_SIZE];

/// The pools' names and words, read from the system disk.
pub const POOLS_FILE: &str = "etc/mnt/pools";

/// A pool's block cache: as a disk's.
const CACHE_BLOCKS: usize = (2 << 20) / taajfs::format::BLOCK_SIZE;

/// Where a device is: disk `disk` (0 for `disk`), whole (None) or its
/// TaajFS partition `part` (1 for the first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub disk: usize,
    pub part: Option<usize>,
}

impl Place {
    pub fn name(&self) -> String {
        let disk = mount_name(STICKS + self.disk);
        match self.part {
            None => disk,
            Some(part) => format!("{disk}:{part}"),
        }
    }

    /// `disk.2:1` read back.
    pub fn parse(name: &str) -> Option<Place> {
        let (disk, part) = match name.split_once(':') {
            Some((disk, part)) => (disk, Some(part.parse::<usize>().ok().filter(|&p| p >= 1)?)),
            None => (name, None),
        };
        let disk = (0..DISKS).find(|&n| mount_name(STICKS + n) == disk)?;
        Some(Place { disk, part })
    }

    /// Whether the two may share sectors: the same disk, one of them the
    /// whole of it, or the same partition.
    fn overlaps(&self, other: &Place) -> bool {
        self.disk == other.disk && (self.part.is_none() || other.part.is_none() || self.part == other.part)
    }
}

/// Who holds what of the disks.
#[derive(Default)]
pub struct Claims {
    /// Devices given to pools: where, the pool, the member.
    pub pools: Vec<(Place, [u8; ID_SIZE], [u8; ID_SIZE])>,
    /// Disks mounted as plain volumes (at /mnt/disk.N, or /mnt itself).
    pub plain: [bool; DISKS],
    /// The devices of pools refused at start: waiting for `pool import`,
    /// not mounted alone.
    pub waiting: Vec<Place>,
}

impl Claims {
    /// Whether any pool holds a device on disk `n`, or one refused at
    /// start waits on it.
    pub fn pooled(&self, n: usize) -> bool {
        self.pools.iter().any(|(place, _, _)| place.disk == n) || self.waiting.iter().any(|place| place.disk == n)
    }
}

/// The disks, by number, and who holds what.
pub struct Shelf {
    pub handles: [Option<Handle>; DISKS],
    pub claims: Rc<RefCell<Claims>>,
    /// Each disk that has said its size in this run: a driver was there
    /// (`fileserver::pool::disk_seen`).
    answered: Cell<[bool; DISKS]>,
}

impl Shelf {
    pub fn new(handles: [Option<Handle>; DISKS], claims: Rc<RefCell<Claims>>) -> Shelf {
        Shelf { handles, claims, answered: Cell::new([false; DISKS]) }
    }

    /// Disk `n`'s size asked: (sectors, how it answered).
    fn info(&self, n: usize, disk: &Disk) -> (Option<u64>, DiskAnswer) {
        match disk.info() {
            Ok((sectors, _)) => {
                let mut answered = self.answered.get();
                answered[n] = true;
                self.answered.set(answered);
                (Some(sectors), DiskAnswer::Size)
            }
            Err(DiskError::Refused(abi::block::NO_MEDIUM)) => (None, DiskAnswer::NoMedium),
            Err(DiskError::Unreachable(taaj::Error::PeerClosed)) => (None, DiskAnswer::Closed),
            Err(_) => (None, DiskAnswer::Failed),
        }
    }

    /// Where on its disk `place` is: (first sector, sectors). None if the
    /// disk or the partition is not there.
    fn extent(&self, place: Place) -> Option<(Handle, u64, u64)> {
        let handle = self.handles[place.disk]?;
        let disk = Disk::new(handle);
        let sectors = self.info(place.disk, &disk).0?;
        match place.part {
            None => Some((handle, 0, sectors)),
            Some(part) => {
                let parts = taajfs::partition::taajfs_partitions(sectors, &mut |lba, out| disk.read(lba, out).is_ok());
                let (start, count) = *parts.get(part - 1)?;
                Some((handle, start, count))
            }
        }
    }

    /// A device on `place`, its own window.
    fn region(&self, place: Place) -> Result<Region, String> {
        let (handle, start, count) = self.extent(place).ok_or_else(|| format!("{}: no such disk or partition", place.name()))?;
        let window = Window::new(abi::block::SECTORS_MAX).map_err(|e| format!("{}: no memory to share with its driver ({e:?})", place.name()))?;
        Ok(Region::new(Disk::new(handle), window, start, count))
    }

    /// Every place on the disks that may hold a pool's member - each disk
    /// whole, and each of its TaajFS partitions - and the disks that did
    /// not say their size and may hold one (`disk_seen`). A disk with
    /// nobody behind it is said, and is neither.
    fn places(&self) -> (Vec<Place>, Vec<usize>) {
        let mut out = Vec::new();
        let mut silent = Vec::new();
        for (n, handle) in self.handles.iter().enumerate() {
            let Some(handle) = *handle else { continue };
            let disk = Disk::new(handle);
            let before = self.answered.get()[n];
            let (sectors, answer) = self.info(n, &disk);
            let name = Place { disk: n, part: None }.name();
            match (sectors, disk_seen(answer, before)) {
                (Some(sectors), _) => {
                    out.push(Place { disk: n, part: None });
                    let parts = taajfs::partition::taajfs_partitions(sectors, &mut |lba, out| disk.read(lba, out).is_ok());
                    out.extend((1..=parts.len()).map(|part| Place { disk: n, part: Some(part) }));
                }
                (None, Some(DiskSeen::Absent)) if answer == DiskAnswer::NoMedium => println!("[mnt] {name}: no medium in it - no pool's member there"),
                (None, Some(DiskSeen::Absent)) => println!("[mnt] {name}: nobody behind it (its channel is closed: no disk there) - no pool's member there"),
                (None, _) if answer == DiskAnswer::Closed => {
                    println!("[mnt] {name}: its driver answered before and is gone - a pool's member there is not known");
                    silent.push(n);
                }
                (None, _) => {
                    println!("[mnt] {name}: its driver did not say its size - a pool's member there is not known");
                    silent.push(n);
                }
            }
        }
        (out, silent)
    }
}

/// The pool and member whose slot `device` holds, newest first.
fn slot_of(device: &mut Region) -> Option<([u8; ID_SIZE], [u8; ID_SIZE], u64)> {
    slot_read(device).ok().flatten()
}

/// As `slot_of`; Err if neither slot block could be read.
fn slot_read(device: &mut Region) -> Result<Option<([u8; ID_SIZE], [u8; ID_SIZE], u64)>, ()> {
    let mut best: Option<([u8; ID_SIZE], [u8; ID_SIZE], u64)> = None;
    let mut read = false;
    for number in [taajfs::format::SUPER_A, taajfs::format::SUPER_B] {
        let mut block = taajfs::format::empty_block();
        if device.read_block(number, &mut block).is_err() {
            continue;
        }
        read = true;
        if let Some((sb, label)) = parse_slot(&block) {
            if best.is_none_or(|(_, _, g)| sb.generation > g) {
                best = Some((label.pool, label.member, sb.generation));
            }
        }
    }
    if read { Ok(best) } else { Err(()) }
}

fn random(out: &mut [u8]) {
    taaj::random(out).expect("random bytes");
}

/// A pool's devices, as `fileserver::pool` asks for them.
struct PoolDisks {
    shelf: Rc<Shelf>,
}

impl Disks<Region> for PoolDisks {
    fn open(&mut self, name: &str, pool: &[u8; ID_SIZE], id: &[u8; ID_SIZE]) -> Result<Region, String> {
        let place = Place::parse(name).ok_or_else(|| format!("{name}: no such disk (disk, disk.2, disk.3; a partition: disk.2:1)"))?;
        {
            let claims = self.shelf.claims.borrow();
            if claims.plain[place.disk] {
                return Err(format!("{name}: its disk is mounted as a volume of its own"));
            }
            if claims.waiting.iter().any(|p| p.overlaps(&place)) {
                return Err(format!("{name}: a device of a pool not mounted at mnt's start (`pool import` takes it)"));
            }
            if let Some((held, other, member)) = claims.pools.iter().find(|(p, _, _)| p.overlaps(&place)) {
                return Err(if other == pool {
                    format!("{name}: {} is member {} of this pool", held.name(), id_text(member))
                } else {
                    format!("{name}: {} is a member of pool {}", held.name(), id_text(other))
                });
            }
        }
        let region = self.shelf.region(place)?;
        self.shelf.claims.borrow_mut().pools.push((place, *pool, *id));
        Ok(region)
    }

    fn member_of(&mut self, name: &str, pool: &[u8; ID_SIZE]) -> Option<[u8; ID_SIZE]> {
        let place = Place::parse(name)?;
        // (A device claimed UNKNOWN - its slot did not read at the mount -
        // is no member by its claim: its slot is read again.)
        if let Some((_, _, member)) = self.shelf.claims.borrow().pools.iter().find(|(p, owner, member)| *p == place && owner == pool && *member != UNKNOWN) {
            return Some(*member);
        }
        let mut region = self.shelf.region(place).ok()?;
        slot_of(&mut region).filter(|(owner, _, _)| owner == pool).map(|(_, member, _)| member)
    }

    fn name_of(&self, pool: &[u8; ID_SIZE], id: &[u8; ID_SIZE]) -> Option<String> {
        self.shelf.claims.borrow().pools.iter().find(|(_, owner, member)| owner == pool && member == id).map(|(place, _, _)| place.name())
    }

    fn listed(&mut self, pool: &[u8; ID_SIZE], ids: &[[u8; ID_SIZE]]) {
        self.shelf.claims.borrow_mut().pools.retain(|(_, owner, member)| owner != pool || *member == UNKNOWN || ids.contains(member));
    }

    fn new_id(&mut self) -> [u8; ID_SIZE] {
        let mut id = [0u8; ID_SIZE];
        while id == [0; ID_SIZE] {
            random(&mut id);
        }
        id
    }

    fn now_ms(&self) -> u64 {
        taaj::monotonic_ns() / 1_000_000
    }
}

/// What /etc/mnt/pools says of a pool.
#[derive(Clone)]
struct Line {
    id: [u8; ID_SIZE],
    name: String,
    degraded: bool,
}

/// /etc/mnt/pools read: each line that parses. A line that does not is
/// said and skipped.
fn read_lines(files: Option<&Files>) -> Vec<Line> {
    let Some(files) = files else { return Vec::new() };
    let mut text = Vec::new();
    if files.read(POOLS_FILE, |piece| text.extend_from_slice(piece)).is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (n, line) in String::from_utf8_lossy(&text).lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let parsed = match words.as_slice() {
            [id, name] => fileserver::pool::parse_id(id).map(|id| (id, *name, false)),
            [id, name, "degraded"] => fileserver::pool::parse_id(id).map(|id| (id, *name, true)),
            _ => None,
        };
        match parsed {
            Some((id, name, degraded)) if valid_name(name) && !out.iter().any(|l: &Line| l.name == name || l.id == id) => out.push(Line { id, name: String::from(name), degraded }),
            _ => println!("[mnt] /{POOLS_FILE} line {}: not `ID NAME [degraded]` with a name of its own: skipped", n + 1),
        }
    }
    out
}

/// A mount name a pool may have: one name, not a stick's or a disk's.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.contains('/') && name != "." && name != ".." && fileserver::mounts::slot_of(name).is_none()
}

/// A pool found at start and not mounted: kept for `pool import`.
pub struct Refused {
    pub id: [u8; ID_SIZE],
    pub name: String,
    places: Vec<Place>,
}

/// The pools on the disks: found, assembled, mounted. The volumes to
/// mount (name, store), and those refused.
pub fn start(shelf: &Rc<Shelf>, files: Option<&Files>) -> (Vec<(String, Box<dyn Store>)>, Vec<Refused>) {
    // Every place read once: which pool's member it is.
    let mut found: Vec<([u8; ID_SIZE], Vec<Place>)> = Vec::new();
    let mut unreadable = Vec::new();
    let (places, silent) = shelf.places();
    unreadable.extend(silent.into_iter().map(|n| Place { disk: n, part: None }));
    // A disk with TaajFS partitions: its own blocks 0 and 1 are the
    // partition table's sectors, and a pool's slot read there is an old
    // one (a disk partitioned after it was a member) - never a member,
    // for any pool, or two pools would own the same sectors.
    let partitioned: Vec<usize> = places.iter().filter(|p| p.part.is_some()).map(|p| p.disk).collect();
    for place in places {
        let Ok(mut region) = shelf.region(place) else {
            println!("[mnt] {}: not reached - a pool's member there is not known", place.name());
            unreadable.push(place);
            continue;
        };
        let Ok(slot) = slot_read(&mut region) else {
            println!("[mnt] {}: neither of its slot blocks can be read - a pool's member there is not known", place.name());
            unreadable.push(place);
            continue;
        };
        if let Some((pool, _, _)) = slot {
            match found.iter_mut().find(|(id, _)| *id == pool) {
                Some((_, places)) => places.push(place),
                None => found.push((pool, alloc::vec![place])),
            }
        }
    }
    for (_, places) in found.iter_mut() {
        places.retain(|p| p.part.is_some() || !partitioned.contains(&p.disk));
    }
    found.retain(|(_, places)| !places.is_empty());
    let mut lines = read_lines(files);
    // A device that could not be read may be any pool's member: no pool
    // is mounted degraded while one is, or a passing error would choose
    // the side (and the floor not count that member).
    if !unreadable.is_empty() && lines.iter().any(|l| l.degraded) {
        println!("[mnt] no pool mounted degraded: a disk's slot blocks could not be read (above)");
        for line in lines.iter_mut() {
            line.degraded = false;
        }
    }
    let mut mounted = Vec::new();
    let mut refused = Vec::new();
    let mut unnamed = 0;
    for (id, places) in found {
        let line = lines.iter().find(|l| l.id == id).cloned().unwrap_or_else(|| {
            unnamed += 1;
            // A name no line of /etc/mnt/pools gives.
            loop {
                let name = if unnamed == 1 { String::from("pool") } else { format!("pool.{unnamed}") };
                if !lines.iter().any(|l| l.name == name) {
                    break Line { id, name, degraded: false };
                }
                unnamed += 1;
            }
        });
        let said: Vec<String> = places.iter().map(Place::name).collect();
        println!("[mnt] pool {} ({}): members found on {}", id_text(&id), line.name, said.join(", "));
        match mount(shelf, &line, &places, None) {
            Ok(store) => mounted.push((line.name.clone(), store)),
            Err(why) => {
                println!("[mnt] pool {} ({}): not mounted: {why}", id_text(&id), line.name);
                shelf.claims.borrow_mut().waiting.extend(places.iter().copied());
                refused.push(Refused { id, name: line.name.clone(), places });
            }
        }
    }
    (mounted, refused)
}

/// The pool `line` names assembled from the devices on `places` (only
/// the members `only` names, for `pool import --only`), mounted: its
/// store, or why not. Each device it holds claimed.
fn mount(shelf: &Rc<Shelf>, line: &Line, places: &[Place], only: Option<&[[u8; ID_SIZE]]>) -> Result<Box<dyn Store>, String> {
    // (Claimed by another pool meanwhile: not taken twice.)
    if let Some(place) = places.iter().find(|p| shelf.claims.borrow().pools.iter().any(|(held, _, _)| held.overlaps(p))) {
        return Err(format!("{} is held by another pool", place.name()));
    }
    let mut devices = Vec::with_capacity(places.len());
    for place in places {
        devices.push(shelf.region(*place)?);
    }
    // Which device is which member, before the pool takes them. One
    // whose slot did not read now is claimed anyway (UNKNOWN): the pool
    // may have read it.
    let mut members = Vec::with_capacity(places.len());
    for (place, device) in places.iter().zip(devices.iter_mut()) {
        members.push((*place, slot_of(device).map_or(UNKNOWN, |(_, member, _)| member)));
    }
    let options = Options { degraded: line.degraded, pool: Some(line.id), random, overwrite: false };
    let pool = match only {
        None => Pool::assemble(devices, options)?,
        Some(only) => Pool::import_only(devices, options, only)?,
    };
    for note in pool.notes() {
        println!("[mnt] pool {}: {note}", line.name);
    }
    // Claimed: the devices its configuration lists (one an import left
    // out is not the pool's).
    let listed: Vec<[u8; ID_SIZE]> = pool.config().members.iter().map(|m| m.id).collect();
    members.retain(|(_, member)| *member == UNKNOWN || listed.contains(member));
    let mut store = DiskStore::mount(Cache::new(pool, CACHE_BLOCKS)).map_err(|e| format!("its volume did not mount: {e}"))?;
    store.set_clock(taaj::realtime_ns);
    {
        let mut claims = shelf.claims.borrow_mut();
        for (place, member) in members {
            claims.pools.push((place, line.id, member));
        }
    }
    store.set_pool(Box::new(PoolAdmin::new(Box::new(PoolDisks { shelf: shelf.clone() }), line.id)));
    if let Ok(text) = store.pool_request("", fileserver::pool::STATUS, &[]) {
        for said in String::from_utf8_lossy(&text).lines() {
            println!("[mnt] {said}");
        }
    }
    println!("[mnt] ready: pool {} at /mnt/{}{}", id_text(&line.id), line.name, if line.degraded { " (degraded allowed)" } else { "" });
    Ok(Box::new(store))
}

/// `pool import NAME --only MEMBER...` for a pool refused at start: the
/// answer, and the store to mount at its name if it mounted.
pub fn import(shelf: &Rc<Shelf>, refused: &mut Vec<Refused>, name: &str, data: &[u8]) -> Option<(Vec<u8>, Option<(String, Box<dyn Store>)>)> {
    let at = refused.iter().position(|r| r.name == name)?;
    let answer = |first: u8, words: &str| {
        let mut out = alloc::vec![first];
        out.extend_from_slice(words.as_bytes());
        out
    };
    let Some(names) = fileserver::protocol::text8_list(data) else {
        return Some((answer(fileserver::pool::REFUSED, "the members are not text8s"), None));
    };
    let mut only = Vec::new();
    for text in names {
        let id = fileserver::pool::parse_id(text).or_else(|| {
            let place = Place::parse(text)?;
            let mut region = shelf.region(place).ok()?;
            slot_of(&mut region).filter(|(pool, _, _)| *pool == refused[at].id).map(|(_, member, _)| member)
        });
        match id {
            Some(id) => only.push(id),
            None => return Some((answer(fileserver::pool::REFUSED, &format!("{text}: no member of this pool by that id or disk")), None)),
        }
    }
    let line = Line { id: refused[at].id, name: String::from(name), degraded: true };
    match mount(shelf, &line, &refused[at].places, Some(&only)) {
        Ok(store) => {
            let gone = refused.remove(at);
            shelf.claims.borrow_mut().waiting.retain(|place| !gone.places.contains(place));
            Some((answer(fileserver::pool::DONE, &format!("imported from the side named; the other members are taken back as new disks, rebuilt in the background")), Some((String::from(name), store))))
        }
        Err(why) => Some((answer(fileserver::pool::REFUSED, &why), None)),
    }
}
