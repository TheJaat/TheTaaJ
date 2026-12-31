//! /mnt's volumes, as they come and go (J67, K78's rest: mnt-usb-1): one
//! at the root - the other disk's, as mnt has served since J67 - and a
//! USB stick's at `usb`, `usb.2` ... `usb.7`, under the names usbstorage
//! serves the sticks by (`usb.disk`, `usb.disk.2` ...).
//!
//! A stick is looked for when it is asked for, never once at start: a
//! listing of the root, or a path into `usb*` whose stick is not there,
//! asks `Sticks::arrive` for it (mnt: the registry, then the disk's
//! volume). A stick pulled out is found by its next request: whatever
//! fails on it, if `Sticks::present` says it is gone, is answered
//! NoMedium ("nothing in the drive") and its mount goes - and every
//! request into its mount point after that is answered so too, as an
//! empty drive's, until a listing of the root has shown it gone or a
//! stick is there again. (A client may ask twice for one thing - the
//! file client's READ first looks for links - and the second answer must
//! not be "no such file".) A listing of the root checks every stick
//! first, so a gone one is not listed. Put back, it is mounted again at
//! the next request that looks for it.
//!
//! The disks inside the machine (mnt-disks-1) are mounts of the same kind,
//! after the sticks' slots: at `disk`, `disk.2`, `disk.3`, the files of
//! the TheTaaJ installed on each. One installed over while it is mounted
//! is, to this module, a stick pulled out and another put in.
//!
//! A stick only to be read (only its `.look` name, or its write-protect
//! switch) refuses every change with ReadOnly. A change from one volume
//! to another (a rename, a link) is CrossMount; the mount points
//! themselves are MountPoint, as a client's own mounts are.
//!
//! The volumes are `dyn Store`s: what each is (TaajFS, FAT, exFAT, ext4,
//! NTFS) is mnt's to find, and this module routes, host-tested.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::protocol::{FileMeta, Kind, Status};
use crate::{Attribute, Store};

/// How many sticks: usbstorage's names, `usb.disk` to `usb.disk.7`.
pub const STICKS: usize = 7;

/// How many disks besides the system's: init's names for them,
/// `install.disk` to `install.disk.3`.
pub const DISKS: usize = 3;

/// Every mount's slot: the sticks', then the disks'.
pub const SLOTS: usize = STICKS + DISKS;

/// A slot's mount point in /mnt: a stick's `usb`, then `usb.2` ...
/// `usb.7`; a disk's `disk`, `disk.2`, `disk.3`.
pub fn mount_name(slot: usize) -> String {
    let (name, n) = if slot < STICKS { ("usb", slot) } else { ("disk", slot - STICKS) };
    if n == 0 { String::from(name) } else { format!("{name}.{}", n + 1) }
}

/// The slot whose mount point is `name`, if it is one.
pub fn slot_of(name: &str) -> Option<usize> {
    (0..SLOTS).find(|&slot| mount_name(slot) == name)
}

/// A stick's volume, mounted.
pub struct Mounted {
    pub volume: Box<dyn Store>,
    /// Only to be read: every change refused.
    pub read_only: bool,
}

/// Where the sticks come from (mnt: the registry and the disks).
pub trait Sticks {
    /// The volume of the stick in `slot`, if one is there now and holds
    /// a volume this knows. `listing`: asked for by a listing of the root,
    /// which looks at every slot - an implementation may look less often
    /// then (mnt: once a second) than for a path into the slot itself.
    fn arrive(&mut self, slot: usize, listing: bool) -> Option<Mounted>;
    /// Whether the stick mounted in `slot` is there still.
    fn present(&mut self, slot: usize) -> bool;
    /// The stick in `slot` is gone: its mount was dropped.
    fn left(&mut self, _slot: usize) {}
    /// A POOL request (fs-pool-1, phase 3) for `name`, which is no mount:
    /// a pool refused at start (IMPORT settles a split brain). The answer,
    /// and the pool mounted by it, to be mounted at its name. None: no
    /// such pool.
    fn pool_request(&mut self, _name: &str, _number: u64, _data: &[u8]) -> Option<(Result<Vec<u8>, Status>, Option<(String, Box<dyn Store>)>)> {
        None
    }
    /// A pool's mount was dropped: a commit on it failed, and it is over
    /// until it is assembled again.
    fn pool_dropped(&mut self, _name: &str) {}
}

/// Where a path goes.
enum Target<'a> {
    Base,
    Stick(usize, &'a str),
    /// A pool's mount (fs-pool-1, phase 3), by its place in `pools`.
    Pool(usize, &'a str),
    /// A stick's mount point, its stick pulled out.
    Empty,
}

pub struct Mounts<K: Sticks> {
    base: Box<dyn Store>,
    sticks: K,
    slots: [Option<Mounted>; SLOTS],
    /// Slots whose stick was found gone by a request: "nothing in the
    /// drive" until a listing or a stick.
    emptied: [bool; SLOTS],
    /// Whose owed wipe (k184-rest-4) takes the next step: 0 the base,
    /// 1 + a slot a stick's - in turn, so each gets to its end.
    owed_turn: usize,
    /// The pools (fs-pool-1, phase 3), mounted at the names mnt gave them:
    /// assembled at start, there while mnt runs - or until a commit on one
    /// fails, which ends its mount.
    pools: Vec<(String, Box<dyn Store>)>,
    /// Whose walk (a pool's scrub or resilver) takes the next step.
    pool_turn: usize,
}

fn first(path: &str) -> (&str, &str) {
    let path = path.trim_start_matches('/');
    match path.find('/') {
        Some(i) => (&path[..i], path[i + 1..].trim_start_matches('/')),
        None => (path, ""),
    }
}

impl<K: Sticks> Mounts<K> {
    pub fn new(base: Box<dyn Store>, sticks: K) -> Mounts<K> {
        Mounts { base, sticks, slots: Default::default(), emptied: [false; SLOTS], owed_turn: 0, pools: Vec::new(), pool_turn: 0 }
    }

    /// A pool's volume mounted at `name` (not a stick's or a disk's name,
    /// nor another pool's: refused).
    pub fn add_pool(&mut self, name: String, volume: Box<dyn Store>) -> Result<(), Box<dyn Store>> {
        if name.is_empty() || name.contains('/') || slot_of(&name).is_some() || self.pools.iter().any(|(n, _)| *n == name) {
            return Err(volume);
        }
        self.pools.push((name, volume));
        Ok(())
    }

    /// The pools' mount names.
    pub fn pool_names(&self) -> Vec<String> {
        self.pools.iter().map(|(name, _)| name.clone()).collect()
    }

    /// The slots mounted now.
    pub fn mounted(&self) -> Vec<usize> {
        (0..SLOTS).filter(|&s| self.slots[s].is_some()).collect()
    }

    pub fn sticks(&mut self) -> &mut K {
        &mut self.sticks
    }

    /// The stick in `slot` looked for, if not mounted.
    fn look(&mut self, slot: usize, listing: bool) {
        if self.slots[slot].is_none() {
            self.slots[slot] = self.sticks.arrive(slot, listing);
            if self.slots[slot].is_some() {
                self.emptied[slot] = false;
            }
        }
    }

    fn drop_slot(&mut self, slot: usize) {
        if self.slots[slot].take().is_some() {
            self.sticks.left(slot);
        }
    }

    /// Every slot made what it is now: gone sticks dropped, new ones
    /// mounted.
    fn refresh(&mut self) {
        // Shown gone now: no longer "nothing in the drive".
        self.emptied = [false; SLOTS];
        for slot in 0..SLOTS {
            if self.slots[slot].is_some() && !self.sticks.present(slot) {
                self.drop_slot(slot);
            }
            self.look(slot, true);
        }
    }

    fn target<'a>(&mut self, path: &'a str) -> Target<'a> {
        let (name, rest) = first(path);
        if let Some(i) = self.pools.iter().position(|(n, _)| n == name) {
            return Target::Pool(i, rest);
        }
        match slot_of(name) {
            Some(slot) => {
                self.look(slot, false);
                if self.slots[slot].is_some() {
                    Target::Stick(slot, rest)
                } else if self.emptied[slot] {
                    Target::Empty
                } else {
                    Target::Base
                }
            }
            None => Target::Base,
        }
    }

    /// `f` on the volume `path` is on, with the path within it. `change`:
    /// refused on a stick only to be read. A stick's failure, if the
    /// stick is gone, is NoMedium, and its mount goes.
    fn on<T>(&mut self, path: &str, change: bool, f: impl FnOnce(&mut dyn Store, &str) -> Result<T, Status>) -> Result<T, Status> {
        match self.target(path) {
            Target::Base => f(self.base.as_mut(), path),
            Target::Empty => Err(Status::NoMedium),
            Target::Pool(i, rest) => {
                if change && rest.is_empty() {
                    return Err(Status::MountPoint);
                }
                f(self.pools[i].1.as_mut(), rest)
            }
            Target::Stick(slot, rest) => {
                let mounted = self.slots[slot].as_mut().expect("target() mounted it");
                if change && mounted.read_only {
                    return Err(Status::ReadOnly);
                }
                if change && rest.is_empty() {
                    return Err(Status::MountPoint);
                }
                let result = f(mounted.volume.as_mut(), rest);
                self.checked(slot, result)
            }
        }
    }

    /// A stick's answer: an error from a stick that is gone is NoMedium.
    fn checked<T>(&mut self, slot: usize, result: Result<T, Status>) -> Result<T, Status> {
        match result {
            Err(status) if status != Status::NotFound && !self.sticks.present(slot) => {
                let _ = status;
                self.drop_slot(slot);
                self.emptied[slot] = true;
                Err(Status::NoMedium)
            }
            other => other,
        }
    }

    /// Both paths' volume, if it is one: a rename or a link across two
    /// is CrossMount.
    fn both(&mut self, from: &str, to: &str) -> Result<Option<usize>, Status> {
        let a = match self.target(from) {
            Target::Base => None,
            Target::Empty => return Err(Status::NoMedium),
            Target::Pool(i, rest) => {
                if rest.is_empty() {
                    return Err(Status::MountPoint);
                }
                Some(SLOTS + i)
            }
            Target::Stick(slot, rest) => {
                if rest.is_empty() {
                    return Err(Status::MountPoint);
                }
                Some(slot)
            }
        };
        let b = match self.target(to) {
            Target::Base => None,
            Target::Empty => return Err(Status::NoMedium),
            Target::Pool(i, rest) => {
                if rest.is_empty() {
                    return Err(Status::MountPoint);
                }
                Some(SLOTS + i)
            }
            Target::Stick(slot, rest) => {
                if rest.is_empty() {
                    return Err(Status::MountPoint);
                }
                Some(slot)
            }
        };
        if a != b {
            return Err(Status::CrossMount);
        }
        Ok(a)
    }

    fn rest(path: &str) -> &str {
        first(path).1
    }
}

impl<K: Sticks> Mounts<K> {
    /// Whether `turn` (0 the base, 1 + a slot a stick) owes a wipe that
    /// may be stepped.
    fn owing(&self, turn: usize) -> bool {
        match turn {
            0 => self.base.owed_wipe(),
            slot => self.slots[slot - 1].as_ref().is_some_and(|m| !m.read_only && m.volume.owed_wipe()),
        }
    }
}

impl<K: Sticks> Store for Mounts<K> {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        if !first(directory).0.is_empty() {
            return self.on(directory, false, |s, rest| s.list(rest, from, each));
        }
        // The root: the base's names (but those a mount hides), then the
        // sticks there now.
        self.refresh();
        let mut names: Vec<(String, Kind, u64)> = Vec::new();
        self.base.list("", 0, &mut |name, kind, size| {
            names.push((String::from(name), kind, size));
            true
        })?;
        let mounted = self.mounted();
        names.retain(|(name, _, _)| slot_of(name).is_none_or(|slot| !mounted.contains(&slot)) && !self.pools.iter().any(|(n, _)| n == name));
        names.extend(mounted.iter().map(|&slot| (mount_name(slot), Kind::Directory, 0)));
        names.extend(self.pools.iter().map(|(name, _)| (name.clone(), Kind::Directory, 0)));
        for (name, kind, size) in names.iter().skip(from) {
            if !each(name, *kind, *size) {
                break;
            }
        }
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        self.on(path, false, |s, rest| s.stat(rest))
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        self.on(path, false, |s, rest| s.stamp(rest))
    }

    fn time(&mut self, path: &str) -> Result<u64, Status> {
        self.on(path, false, |s, rest| s.time(rest))
    }

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        self.on(name, true, |s, rest| s.touch(rest))
    }

    fn size(&mut self, path: &str) -> Result<u64, Status> {
        self.on(path, false, |s, rest| s.size(rest))
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        self.on(path, true, |s, rest| s.make_directory(rest))
    }

    fn metadata(&mut self, path: &str) -> Result<FileMeta, Status> {
        let read_only = match self.target(path) {
            Target::Stick(slot, _) => self.slots[slot].as_ref().is_some_and(|m| m.read_only),
            Target::Base | Target::Empty | Target::Pool(..) => false,
        };
        let mut meta = self.on(path, false, |s, rest| s.metadata(rest))?;
        if read_only {
            meta.mode &= !0o222;
        }
        Ok(meta)
    }

    fn set_mode(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        self.on(path, true, |s, rest| s.set_mode(rest, mode))
    }

    fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<(), Status> {
        self.on(path, true, |s, rest| s.set_owner(rest, owner, group))
    }

    fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status> {
        self.on(path, true, |s, rest| s.set_times(rest, accessed, modified))
    }

    fn link(&mut self, from: &str, to: &str) -> Result<(), Status> {
        match self.both(from, to)? {
            None => self.base.link(from, to),
            Some(slot) => {
                let mounted = self.slots[slot].as_mut().expect("both() mounted it");
                if mounted.read_only {
                    return Err(Status::ReadOnly);
                }
                let result = mounted.volume.link(Self::rest(from), Self::rest(to));
                self.checked(slot, result)
            }
        }
    }

    fn symlink(&mut self, path: &str, target: &[u8]) -> Result<(), Status> {
        self.on(path, true, |s, rest| s.symlink(rest, target))
    }

    fn make_socket(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        self.on(path, true, |s, rest| s.make_socket(rest, mode))
    }

    fn socket_identity(&mut self, path: &str) -> Result<u64, Status> {
        self.on(path, false, |s, rest| s.socket_identity(rest))
    }

    fn read_link(&mut self, path: &str) -> Result<Vec<u8>, Status> {
        self.on(path, false, |s, rest| s.read_link(rest))
    }

    fn find_link(&mut self, path: &str, last: bool) -> Option<(usize, Vec<u8>)> {
        match self.target(path) {
            Target::Base => self.base.find_link(path, last),
            Target::Empty => None,
            Target::Pool(i, rest) => {
                let at = path.len() - rest.len();
                let (length, target) = self.pools[i].1.find_link(rest, last)?;
                Some((at + length, target))
            }
            Target::Stick(slot, rest) => {
                // Where in `path` the stick's own path starts.
                let at = path.len() - rest.len();
                let (length, target) = self.slots[slot].as_mut()?.volume.find_link(rest, last)?;
                Some((at + length, target))
            }
        }
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.on(name, false, |s, rest| s.read(rest, offset, out))
    }

    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        self.on(name, true, |s, rest| s.write(rest, offset, data))
    }

    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        self.on(name, true, |s, rest| s.truncate(rest, length))
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        self.on(name, true, |s, rest| s.remove(rest))
    }

    /// On the base or a stick mounted to be written: its owed wipe is
    /// stepped with the others' (`owed_wipe_step`).
    fn remove_wiped(&mut self, name: &str) -> Result<u8, Status> {
        // Not on a pool: its owed wipe is not stepped here (a removal
        // promised wiped and never wiped).
        if self.pools.iter().any(|(pool, _)| pool == first(name).0) {
            return Err(Status::NotSupported);
        }
        self.on(name, true, |s, rest| s.remove_wiped(rest))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        match self.both(from, to)? {
            None => self.base.rename(from, to),
            Some(slot) => {
                let mounted = self.slots[slot].as_mut().expect("both() mounted it");
                if mounted.read_only {
                    return Err(Status::ReadOnly);
                }
                let result = mounted.volume.rename(Self::rest(from), Self::rest(to));
                self.checked(slot, result)
            }
        }
    }

    fn hold(&mut self) {
        self.base.hold();
        for mounted in self.slots.iter_mut().flatten() {
            mounted.volume.hold();
        }
        for (_, pool) in &mut self.pools {
            pool.hold();
        }
    }

    /// Every volume's held changes on its disk. A stick that cannot - it
    /// is gone - is dropped, not the group: its requests were answered
    /// already, and they are what a stick pulled out mid-write loses.
    fn commit_held(&mut self) -> Result<(), Status> {
        let base = self.base.commit_held();
        for slot in 0..SLOTS {
            let Some(mounted) = self.slots[slot].as_mut() else { continue };
            if mounted.volume.commit_held().is_err() && !self.sticks.present(slot) {
                self.drop_slot(slot);
            }
        }
        // A pool whose commit failed and whose mount is over (the pool
        // takes no commit again until assembled again): dropped, the
        // others served. One whose commit failed for another reason (no
        // room) stays, as a disk's volume does.
        let mut i = 0;
        while i < self.pools.len() {
            if self.pools[i].1.commit_held().is_err() && self.pools[i].1.pool_ended() {
                let (name, _) = self.pools.remove(i);
                self.sticks.pool_dropped(&name);
            } else {
                i += 1;
            }
        }
        base
    }

    fn attributes(&mut self, path: &str) -> Result<Vec<Attribute>, Status> {
        self.on(path, false, |s, rest| s.attributes(rest))
    }

    fn set_attribute(&mut self, path: &str, attribute: Attribute) -> Result<(), Status> {
        self.on(path, true, |s, rest| s.set_attribute(rest, attribute))
    }

    fn remove_attribute(&mut self, path: &str, name: &str) -> Result<(), Status> {
        self.on(path, true, |s, rest| s.remove_attribute(rest, name))
    }

    fn query(&mut self, path: &str, text: &str) -> Result<Vec<String>, Status> {
        self.on(path, false, |s, rest| s.query(rest, text))
    }

    /// Asked of the store `dir` is on, as `query` is: a file under a
    /// stick mounted below `dir` is in neither's answer.
    fn query_file(&mut self, dir: &str, path: &str, text: &str) -> Result<Option<Vec<(String, bool)>>, Status> {
        self.on(dir, false, |s, rest| s.query_file(rest, path, text))
    }

    /// Asked of the store `path` is on, its answer given back as paths
    /// from the service's root: a hard link never crosses stores.
    fn other_names(&mut self, path: &str) -> Result<Vec<String>, Status> {
        let mut at = String::new();
        let names = self.on(path, false, |s, rest| {
            // `rest` is the end of `path` (`first`): what is before it
            // is the stick's mount point, or nothing on the base.
            at = String::from(&path[..path.len() - rest.len()]);
            s.other_names(rest)
        })?;
        if !at.is_empty() && !at.ends_with('/') {
            at.push('/');
        }
        Ok(names.into_iter().map(|name| alloc::format!("{at}{name}")).collect())
    }

    fn indexes(&mut self) -> Result<Vec<(String, u32)>, Status> {
        self.base.indexes()
    }

    fn make_index(&mut self, name: &str, kind: u32) -> Result<(), Status> {
        self.base.make_index(name, kind)
    }

    fn remove_index(&mut self, name: &str) -> Result<(), Status> {
        self.base.remove_index(name)
    }

    // What is asked of the whole volume - its space (df), a scrub, a
    // TRIM, quotas, its size, snapshots - is /mnt's own volume's, as its
    // indexes are: a stick is not asked (night-b19-fix-7: df /mnt said
    // "cannot say"; taajfs-chain-b19: df and fstrim on an encrypted volume
    // at /mnt).

    fn space(&mut self) -> Result<crate::protocol::Space, Status> {
        self.base.space()
    }

    fn scrub_start(&mut self) -> Result<(), Status> {
        self.base.scrub_start()
    }

    fn scrub_step(&mut self, budget: usize) -> Result<Option<[u64; 4]>, Status> {
        self.base.scrub_step(budget)
    }

    fn mended_on_reads(&self) -> u64 {
        self.base.mended_on_reads()
    }

    fn trim_start(&mut self) -> Result<(), Status> {
        self.base.trim_start()
    }

    fn trim_step(&mut self, budget: u32) -> Result<Option<u64>, Status> {
        self.base.trim_step(budget)
    }

    fn wipe_start(&mut self) -> Result<(), Status> {
        self.base.wipe_start()
    }

    /// The base's owed wipe, and each stick's mounted to be written
    /// (k184-rest-4: a stick pulled out in a wiped removal is wiped at
    /// its next mount). One mounted only to be read is not written.
    fn owed_wipe(&self) -> bool {
        (0..=SLOTS).any(|turn| self.owing(turn))
    }

    /// A step of the next owed wipe in turn: the base's and the sticks'
    /// take steps by turns, so none waits for another's to end.
    fn owed_wipe_step(&mut self, budget: u32) -> Option<Result<u32, Status>> {
        let turn = (0..=SLOTS).map(|n| (self.owed_turn + n) % (SLOTS + 1)).find(|&turn| self.owing(turn))?;
        self.owed_turn = (turn + 1) % (SLOTS + 1);
        match turn {
            0 => self.base.owed_wipe_step(budget),
            slot => self.slots[slot - 1].as_mut().and_then(|m| m.volume.owed_wipe_step(budget)),
        }
    }

    fn quotas(&mut self, owner: Option<u32>) -> Result<Vec<(u32, [u64; 4])>, Status> {
        self.base.quotas(owner)
    }

    fn set_quota(&mut self, owner: u32, blocks: u64, files: u64) -> Result<(), Status> {
        self.base.set_quota(owner, blocks, files)
    }

    fn grow(&mut self, blocks: Option<u32>) -> Result<(u32, u32), Status> {
        self.base.grow(blocks)
    }

    /// Smaller too (shrink-1): without this `shrinkfs /mnt` would be told
    /// NotSupported, whatever is at /mnt (night-c2).
    fn shrink(&mut self, blocks: u32) -> Result<(u32, u32), Status> {
        self.base.shrink(blocks)
    }

    fn snapshot_take(&mut self, name: &str) -> Result<(), Status> {
        self.base.snapshot_take(name)
    }

    fn snapshot_list(&mut self) -> Result<Vec<(String, u64)>, Status> {
        self.base.snapshot_list()
    }

    fn snapshot_delete(&mut self, name: &str) -> Result<(), Status> {
        self.base.snapshot_delete(name)
    }

    fn clone_make(&mut self, snapshot: &str, name: &str) -> Result<(), Status> {
        self.base.clone_make(snapshot, name)
    }

    fn clone_list(&mut self) -> Result<Vec<(String, u64)>, Status> {
        self.base.clone_list()
    }

    fn clone_delete(&mut self, name: &str) -> Result<(), Status> {
        self.base.clone_delete(name)
    }

    fn roll_back(&mut self, name: &str, keep: Option<&str>) -> Result<Option<String>, Status> {
        self.base.roll_back(name, keep)
    }

    // Per-user keys (K184): the base volume's - the system disk's.
    fn user_key_add(&mut self, user: u16, key: &[u8; 32]) -> Result<(), Status> {
        self.base.user_key_add(user, key)
    }

    fn user_key_remove(&mut self, user: u16) -> Result<bool, Status> {
        self.base.user_key_remove(user)
    }

    fn user_key_set(&mut self, path: &str, user: u16) -> Result<bool, Status> {
        self.base.user_key_set(path, user)
    }

    fn reseal_owed(&self) -> bool {
        self.base.reseal_owed()
    }

    fn reseal_step(&mut self) -> Option<crate::ResealStep> {
        self.base.reseal_step()
    }

    fn user_key_volume(&mut self) -> Result<[u8; 16], Status> {
        self.base.user_key_volume()
    }

    /// Every volume's changes on its disk now: each is tried, and the
    /// first that could not answers for all - a stick pulled out before
    /// its changes were on it is not "all well" (night-b19-fix-11).
    fn sync(&mut self) -> Result<(), Status> {
        let mut first = self.base.sync().err();
        for mounted in self.slots.iter_mut().flatten() {
            if let Err(status) = mounted.volume.sync() {
                first.get_or_insert(status);
            }
        }
        for (_, pool) in &mut self.pools {
            if let Err(status) = pool.sync() {
                first.get_or_insert(status);
            }
        }
        first.map_or(Ok(()), Err)
    }

    /// POOL (fs-pool-1, phase 3): to the pool mounted at the path's first
    /// name - or, for a name that is no mount, to mnt, which may keep a
    /// pool refused at start there (IMPORT), and mounts it if the answer
    /// assembled it.
    fn pool_request(&mut self, path: &str, number: u64, data: &[u8]) -> Result<Vec<u8>, Status> {
        let (name, rest) = first(path);
        if let Some(i) = self.pools.iter().position(|(n, _)| n == name) {
            return self.pools[i].1.pool_request(rest, number, data);
        }
        match self.sticks.pool_request(name, number, data) {
            Some((answer, mounted)) => {
                if let Some((at, volume)) = mounted {
                    // (A name taken meanwhile: the pool is not mounted, and
                    // its volume dropped. Its tree is as it was, but the
                    // import's assembly has written its devices: the slot
                    // rule restored on the side chosen, the slots of the
                    // members set aside wiped - blank disks from then on,
                    // for a replace or an attach. mnt's next start finds
                    // the pool without them: mounted only where
                    // /etc/mnt/pools says degraded. Its devices stay
                    // claimed while this mnt runs.)
                    let _ = self.add_pool(at, volume);
                }
                answer
            }
            None => Err(Status::NotFound),
        }
    }

    fn pool_owed(&mut self) -> bool {
        self.pools.iter_mut().any(|(_, pool)| pool.pool_owed())
    }

    fn pool_due_ms(&mut self) -> Option<u64> {
        self.pools.iter_mut().filter_map(|(_, pool)| pool.pool_due_ms()).min()
    }

    /// The next pool's step whose is owed, by turns.
    fn pool_step(&mut self) -> Vec<String> {
        let count = self.pools.len();
        let Some(i) = (0..count).map(|n| (self.pool_turn + n) % count).find(|&i| self.pools[i].1.pool_owed()) else {
            return Vec::new();
        };
        self.pool_turn = (i + 1) % count;
        let name = self.pools[i].0.clone();
        self.pools[i].1.pool_step().into_iter().map(|line| format!("pool {name}: {line}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{self, Request, MESSAGE_MAX};
    use crate::{serve, Access, RamStore};
    use alloc::rc::Rc;
    use core::cell::RefCell;

    /// Sticks in a test: which slots hold one (by its files), which are
    /// only to be read, and what the mounts were told.
    #[derive(Default)]
    struct World {
        in_slot: [Option<Vec<(&'static str, &'static [u8])>>; SLOTS],
        read_only: [bool; SLOTS],
        arrived: Vec<usize>,
        left: Vec<usize>,
    }

    struct TestSticks(Rc<RefCell<World>>);

    /// A volume that fails as a pulled-out stick does, once its world
    /// says it is gone: every request a disk error.
    struct Stick {
        files: RamStore,
        world: Rc<RefCell<World>>,
        slot: usize,
    }

    impl Stick {
        fn gone(&self) -> bool {
            self.world.borrow().in_slot[self.slot].is_none()
        }
    }

    impl Store for Stick {
        fn list(&mut self, d: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.list(d, from, each) }
        }
        fn stat(&mut self, p: &str) -> Result<(Kind, u64), Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.stat(p) }
        }
        fn stamp(&mut self, p: &str) -> Result<u64, Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.stamp(p) }
        }
        fn touch(&mut self, p: &str) -> Result<(), Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.touch(p) }
        }
        fn make_directory(&mut self, p: &str) -> Result<(), Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.make_directory(p) }
        }
        fn read(&mut self, p: &str, o: u64, out: &mut [u8]) -> Result<usize, Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.read(p, o, out) }
        }
        fn write(&mut self, p: &str, o: u64, d: &[u8]) -> Result<u64, Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.write(p, o, d) }
        }
        fn truncate(&mut self, p: &str, l: u64) -> Result<(), Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.truncate(p, l) }
        }
        fn remove(&mut self, p: &str) -> Result<(), Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.remove(p) }
        }
        fn rename(&mut self, a: &str, b: &str) -> Result<(), Status> {
            if self.gone() { Err(Status::DiskError) } else { self.files.rename(a, b) }
        }
        fn commit_held(&mut self) -> Result<(), Status> {
            if self.gone() { Err(Status::DiskError) } else { Ok(()) }
        }
        fn sync(&mut self) -> Result<(), Status> {
            if self.gone() { Err(Status::DiskError) } else { Ok(()) }
        }
    }

    impl Sticks for TestSticks {
        fn arrive(&mut self, slot: usize, _listing: bool) -> Option<Mounted> {
            let files = self.0.borrow().in_slot[slot].clone()?;
            let mut store = RamStore::new();
            for (name, data) in files {
                store.write(name, 0, data).unwrap();
            }
            self.0.borrow_mut().arrived.push(slot);
            let read_only = self.0.borrow().read_only[slot];
            Some(Mounted { volume: Box::new(Stick { files: store, world: self.0.clone(), slot }), read_only })
        }
        fn present(&mut self, slot: usize) -> bool {
            self.0.borrow().in_slot[slot].is_some()
        }
        fn left(&mut self, slot: usize) {
            self.0.borrow_mut().left.push(slot);
        }
    }

    /// Sticks whose volume owes a wipe (k184-rest-4): a real TaajFS
    /// disk store, mounted read-write or only to be read.
    struct OwingSticks {
        read_only: bool,
    }

    impl Sticks for OwingSticks {
        fn arrive(&mut self, slot: usize, _listing: bool) -> Option<Mounted> {
            (slot == 1).then(|| Mounted {
                volume: Box::new(crate::disk::DiskStore::mount(crate::disk::tests::owing_a_wipe()).unwrap()),
                read_only: self.read_only,
            })
        }
        fn present(&mut self, slot: usize) -> bool {
            slot == 1
        }
    }

    #[test]
    fn a_sticks_owed_wipe_is_stepped_to_its_end_and_a_read_only_ones_not() {
        let mut m = Mounts::new(Box::new(RamStore::new()), OwingSticks { read_only: false });
        assert!(!m.owed_wipe());
        m.look(1, false);
        assert!(m.owed_wipe(), "the stick in slot 1 owes one");
        let mut done = None;
        let mut steps = 0;
        while m.owed_wipe() {
            steps += 1;
            if let Some(result) = m.owed_wipe_step(16) {
                done = Some(result.unwrap());
            }
        }
        assert!(done.is_some_and(|blocks| blocks > 0) && steps > 2, "{done:?} in {steps} steps");
        // Only to be read: not written, so not stepped.
        let mut m = Mounts::new(Box::new(RamStore::new()), OwingSticks { read_only: true });
        m.look(1, false);
        assert!(!m.owed_wipe());
        assert!(m.owed_wipe_step(16).is_none());
    }

    /// A TaajFS volume with indexes and a file of two names, `f` and
    /// `d/g` (live-links-1).
    fn linked() -> crate::disk::DiskStore<taajfs::MemDevice> {
        let mut device = taajfs::MemDevice::new(512);
        taajfs::format_volume(&mut device, 512).unwrap();
        let mut store = crate::disk::DiskStore::mount(device).unwrap();
        store.write("f", 0, b"x").unwrap();
        store.make_directory("d").unwrap();
        store.link("f", "d/g").unwrap();
        store.make_index("rating", taajfs::format::attribute_type::INT32).unwrap();
        store
    }

    /// A stick in slot 0 that is `linked()`.
    struct LinkedSticks;

    impl Sticks for LinkedSticks {
        fn arrive(&mut self, slot: usize, _listing: bool) -> Option<Mounted> {
            (slot == 0).then(|| Mounted { volume: Box::new(linked()), read_only: false })
        }
        fn present(&mut self, slot: usize) -> bool {
            slot == 0
        }
    }

    /// A file's other names (a live query told of a change through one,
    /// live-links-1) are asked of the volume it is on, and given back as
    /// paths from the service's root: the stick's under its mount point.
    #[test]
    fn a_files_other_names_are_paths_from_the_root() {
        let mut m = Mounts::new(Box::new(linked()), LinkedSticks);
        assert_eq!(m.other_names("f"), Ok(vec![String::from("d/g")]));
        assert_eq!(m.other_names("usb/d/g"), Ok(vec![String::from("usb/f")]));
        assert_eq!(m.other_names("usb/f"), Ok(vec![String::from("usb/d/g")]));
        assert_eq!(m.other_names("usb"), Ok(vec![]), "the mount point");
        assert_eq!(m.other_names("usb/nothing"), Ok(vec![]));
        // In a writable clone (j114-rest-1): its own names, under it.
        let mut store = linked();
        store.snapshot_take("s").unwrap();
        store.clone_make("s", "c").unwrap();
        assert_eq!(store.other_names(".clones/c/f"), Ok(vec![String::from(".clones/c/d/g")]));
        assert_eq!(store.other_names(".clones"), Ok(vec![]));
        assert_eq!(store.other_names(""), Ok(vec![]));
    }

    fn setup() -> (Mounts<TestSticks>, Rc<RefCell<World>>) {
        let world = Rc::new(RefCell::new(World::default()));
        let mut base = RamStore::new();
        base.write("hello.txt", 0, b"the other disk").unwrap();
        (Mounts::new(Box::new(base), TestSticks(world.clone())), world)
    }

    fn names(m: &mut Mounts<TestSticks>, dir: &str) -> Vec<String> {
        let mut out = Vec::new();
        m.list(dir, 0, &mut |name, _, _| {
            out.push(String::from(name));
            true
        })
        .unwrap();
        out
    }

    fn read(m: &mut Mounts<TestSticks>, path: &str) -> Result<Vec<u8>, Status> {
        let mut out = [0u8; 64];
        let n = m.read(path, 0, &mut out)?;
        Ok(out[..n].to_vec())
    }

    #[test]
    fn a_sync_tries_every_volume_and_says_a_stick_that_could_not() {
        let (mut m, world) = setup();
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"on the stick")]);
        assert_eq!(read(&mut m, "usb/a"), Ok(b"on the stick".to_vec()));
        assert_eq!(m.sync(), Ok(()), "the other disk and the stick, both there");
        // Pulled out with the stick still mounted: its sync fails, and so
        // does the whole - the other disk is still synced first.
        world.borrow_mut().in_slot[0] = None;
        assert_eq!(m.sync(), Err(Status::DiskError));
        assert_eq!(read(&mut m, "hello.txt"), Ok(b"the other disk".to_vec()));
    }

    /// `growfs /mnt` and `shrinkfs /mnt` reach /mnt's own volume, a stick
    /// beside it or not (night-c2: the shrink did not).
    #[test]
    fn a_resize_is_the_volume_at_mnt_s_own() {
        let mut device = taajfs::MemDevice::new(1024);
        taajfs::format_volume(&mut device, 512).unwrap();
        let world = Rc::new(RefCell::new(World::default()));
        let mut m = Mounts::new(Box::new(crate::DiskStore::mount(device).unwrap()), TestSticks(world.clone()));
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"on the stick")]);
        assert_eq!(read(&mut m, "usb/a"), Ok(b"on the stick".to_vec()));
        m.write("kept", 0, b"through both").unwrap();
        assert_eq!(m.grow(None), Ok((512, 1024)));
        assert_eq!(m.shrink(300), Ok((1024, 300)));
        assert_eq!(m.shrink(2000), Err(Status::BadRequest), "not smaller");
        assert_eq!(read(&mut m, "kept"), Ok(b"through both".to_vec()));
        // A volume of another kind keeps no size of its own.
        assert_eq!(setup().0.shrink(300), Err(Status::NotSupported));
    }

    #[test]
    fn mount_points_are_named_as_usbstorage_names_its_sticks() {
        assert_eq!(mount_name(0), "usb");
        assert_eq!(mount_name(1), "usb.2");
        assert_eq!(mount_name(6), "usb.7");
        assert_eq!(mount_name(7), "disk");
        assert_eq!(mount_name(9), "disk.3");
        for slot in 0..SLOTS {
            assert_eq!(slot_of(&mount_name(slot)), Some(slot));
        }
        for name in ["usb.1", "usb.8", "usb.02", "usb.", "usbx", "usb.disk", "disk.1", "disk.4", "disks", ""] {
            assert_eq!(slot_of(name), None, "{name}");
        }
    }

    #[test]
    fn a_stick_is_found_when_asked_for_and_gone_when_pulled_out() {
        let (mut m, world) = setup();
        // No stick: the other disk's files, and nothing at usb.
        assert_eq!(names(&mut m, ""), ["hello.txt"]);
        assert_eq!(read(&mut m, "usb/a"), Err(Status::NotFound));
        // A stick put in: found by the next request, not before.
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"on the stick")]);
        assert!(world.borrow().arrived.is_empty());
        assert_eq!(read(&mut m, "usb/a"), Ok(b"on the stick".to_vec()));
        assert_eq!(world.borrow().arrived, [0]);
        assert_eq!(names(&mut m, ""), ["hello.txt", "usb"]);
        assert_eq!(names(&mut m, "usb"), ["a"]);
        assert_eq!(m.stat("usb"), Ok((Kind::Directory, 0)));
        assert_eq!(read(&mut m, "hello.txt"), Ok(b"the other disk".to_vec()));
        // Written on, through the mount.
        m.write("usb/b", 0, b"made").unwrap();
        assert_eq!(read(&mut m, "usb/b"), Ok(b"made".to_vec()));
        // Pulled out: the next request on it is "nothing in the drive",
        // and the mount goes.
        world.borrow_mut().in_slot[0] = None;
        assert_eq!(read(&mut m, "usb/a"), Err(Status::NoMedium));
        assert_eq!(world.borrow().left, [0]);
        assert_eq!(m.mounted(), Vec::<usize>::new());
        // Asked again (the file client looks for links, then reads): an
        // empty drive still, not "no such file".
        assert_eq!(read(&mut m, "usb/a"), Err(Status::NoMedium));
        assert_eq!(m.stat("usb"), Err(Status::NoMedium));
        assert_eq!(m.rename("usb/a", "usb/b"), Err(Status::NoMedium));
        // A listing shows it gone; then the mount point is no more.
        assert_eq!(names(&mut m, ""), ["hello.txt"]);
        assert_eq!(read(&mut m, "usb/a"), Err(Status::NotFound));
        // Put back: mounted again.
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"back")]);
        assert_eq!(read(&mut m, "usb/a"), Ok(b"back".to_vec()));
        assert_eq!(world.borrow().arrived, [0, 0]);
    }

    #[test]
    fn a_listing_of_the_root_finds_every_stick_and_leaves_out_the_gone() {
        let (mut m, world) = setup();
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"1")]);
        world.borrow_mut().in_slot[2] = Some(vec![("c", b"3")]);
        assert_eq!(names(&mut m, ""), ["hello.txt", "usb", "usb.3"]);
        assert_eq!(read(&mut m, "usb.3/c"), Ok(b"3".to_vec()));
        world.borrow_mut().in_slot[0] = None;
        assert_eq!(names(&mut m, ""), ["hello.txt", "usb.3"], "gone before it is asked for: not listed");
        assert_eq!(world.borrow().left, [0]);
        // A listing from an offset counts the sticks too.
        let mut seen = Vec::new();
        m.list("", 1, &mut |name, kind, _| {
            seen.push((String::from(name), kind));
            true
        })
        .unwrap();
        assert_eq!(seen, [(String::from("usb.3"), Kind::Directory)]);
    }

    #[test]
    fn a_disk_s_files_are_beside_the_sticks_and_only_read() {
        let (mut m, world) = setup();
        let disk = STICKS + 1;
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"1")]);
        world.borrow_mut().in_slot[disk] = Some(vec![("marker", b"installed")]);
        world.borrow_mut().read_only[disk] = true;
        assert_eq!(names(&mut m, ""), ["hello.txt", "usb", "disk.2"]);
        assert_eq!(read(&mut m, "disk.2/marker"), Ok(b"installed".to_vec()));
        assert_eq!(m.write("disk.2/marker", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(m.remove("disk.2/marker"), Err(Status::ReadOnly));
        assert_eq!(m.rename("disk.2/marker", "usb/marker"), Err(Status::CrossMount));
        assert_eq!(m.metadata("disk.2/marker").unwrap().mode & 0o222, 0);
        // Installed over: what was mounted goes, and what is there now is
        // mounted by the next listing.
        world.borrow_mut().in_slot[disk] = None;
        assert_eq!(read(&mut m, "disk.2/marker"), Err(Status::NoMedium));
        world.borrow_mut().in_slot[disk] = Some(vec![("marker", b"again")]);
        assert_eq!(names(&mut m, ""), ["hello.txt", "usb", "disk.2"]);
        assert_eq!(read(&mut m, "disk.2/marker"), Ok(b"again".to_vec()));
    }

    #[test]
    fn read_only_sticks_mount_points_and_crossings_are_refused() {
        let (mut m, world) = setup();
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"1")]);
        world.borrow_mut().read_only[0] = true;
        world.borrow_mut().in_slot[1] = Some(vec![("b", b"2")]);
        assert_eq!(read(&mut m, "usb/a"), Ok(b"1".to_vec()));
        assert_eq!(m.write("usb/x", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(m.remove("usb/a"), Err(Status::ReadOnly));
        assert_eq!(m.rename("usb/a", "usb/z"), Err(Status::ReadOnly));
        assert_eq!(m.make_directory("usb/d"), Err(Status::ReadOnly));
        assert_eq!(m.touch("usb/a"), Err(Status::ReadOnly));
        // The mount points themselves.
        assert_eq!(m.remove("usb.2"), Err(Status::MountPoint));
        assert_eq!(m.rename("usb.2", "elsewhere"), Err(Status::MountPoint));
        // From one volume to another.
        assert_eq!(m.rename("usb.2/b", "hello2.txt"), Err(Status::CrossMount));
        assert_eq!(m.rename("hello.txt", "usb.2/h"), Err(Status::CrossMount));
        assert_eq!(m.link("usb.2/b", "usb/b"), Err(Status::CrossMount));
        // Within one: as the volume does it.
        m.rename("usb.2/b", "usb.2/c").unwrap();
        assert_eq!(names(&mut m, "usb.2"), ["c"]);
        m.rename("hello.txt", "hi.txt").unwrap();
        assert_eq!(read(&mut m, "hi.txt"), Ok(b"the other disk".to_vec()));
    }

    #[test]
    fn a_stick_gone_mid_group_is_dropped_not_the_group() {
        let (mut m, world) = setup();
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"1")]);
        assert_eq!(read(&mut m, "usb/a"), Ok(b"1".to_vec()));
        m.hold();
        m.write("hello.txt", 0, b"changed").unwrap();
        world.borrow_mut().in_slot[0] = None;
        assert_eq!(m.commit_held(), Ok(()), "the other disk's changes commit");
        assert_eq!(m.mounted(), Vec::<usize>::new());
    }

    #[test]
    fn through_the_protocol() {
        let (mut m, world) = setup();
        world.borrow_mut().in_slot[0] = Some(vec![("a", b"over the wire")]);
        let ask = |m: &mut Mounts<TestSticks>, op: u8, name: &str| {
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op, name, number: 0, data: &[] }.encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            let length = serve(m, Access::ReadWrite, &message[..n], &mut reply);
            (Status::from_u8(reply[0]), reply[1..length].to_vec())
        };
        assert_eq!(ask(&mut m, protocol::READ, "usb/a"), (Status::Ok, b"over the wire".to_vec()));
        world.borrow_mut().in_slot[0] = None;
        assert_eq!(ask(&mut m, protocol::READ, "usb/a").0, Status::NoMedium);
        assert_eq!(Status::NoMedium.describe(), "nothing in the drive");
        assert_eq!(Status::from_u8(28), Status::NoMedium);
        assert_eq!(Status::NoMedium as u8, 28, "26 and 27 are locks-1's WouldBlock and Deadlock");
    }

    /// A pool's volume in a test: files in memory, POOL echoed, and a
    /// commit that fails once `fail` is set.
    struct TestPool {
        files: RamStore,
        fail: Rc<core::cell::Cell<bool>>,
        ended: Rc<core::cell::Cell<bool>>,
    }

    impl Store for TestPool {
        fn list(&mut self, d: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
            self.files.list(d, from, each)
        }
        fn stat(&mut self, p: &str) -> Result<(Kind, u64), Status> {
            self.files.stat(p)
        }
        fn stamp(&mut self, p: &str) -> Result<u64, Status> {
            self.files.stamp(p)
        }
        fn touch(&mut self, p: &str) -> Result<(), Status> {
            self.files.touch(p)
        }
        fn make_directory(&mut self, p: &str) -> Result<(), Status> {
            self.files.make_directory(p)
        }
        fn read(&mut self, p: &str, o: u64, out: &mut [u8]) -> Result<usize, Status> {
            self.files.read(p, o, out)
        }
        fn write(&mut self, p: &str, o: u64, d: &[u8]) -> Result<u64, Status> {
            self.files.write(p, o, d)
        }
        fn truncate(&mut self, p: &str, l: u64) -> Result<(), Status> {
            self.files.truncate(p, l)
        }
        fn remove(&mut self, p: &str) -> Result<(), Status> {
            self.files.remove(p)
        }
        fn rename(&mut self, a: &str, b: &str) -> Result<(), Status> {
            self.files.rename(a, b)
        }
        fn commit_held(&mut self) -> Result<(), Status> {
            if self.fail.get() { Err(Status::DiskError) } else { Ok(()) }
        }
        fn pool_request(&mut self, path: &str, number: u64, _data: &[u8]) -> Result<Vec<u8>, Status> {
            if number == 99 {
                return Ok(alloc::vec![b'x'; 3 * MESSAGE_MAX]);
            }
            Ok(alloc::format!("{path}:{number}").into_bytes())
        }
        fn pool_ended(&mut self) -> bool {
            self.ended.get()
        }
    }

    #[test]
    fn a_pool_is_mounted_at_its_name_asked_by_its_path_and_dropped_when_a_commit_fails() {
        let world = Rc::new(RefCell::new(World::default()));
        let mut m = Mounts::new(Box::new(RamStore::new()), TestSticks(world));
        let fail = Rc::new(core::cell::Cell::new(false));
        let ended = Rc::new(core::cell::Cell::new(false));
        assert!(m.add_pool(String::from("tank"), Box::new(TestPool { files: RamStore::new(), fail: fail.clone(), ended: ended.clone() })).is_ok());
        // Not a stick's or a disk's name, nor one taken.
        assert!(m.add_pool(String::from("disk.2"), Box::new(RamStore::new())).is_err());
        assert!(m.add_pool(String::from("tank"), Box::new(RamStore::new())).is_err());
        m.write("tank/f", 0, b"in the pool").unwrap();
        let mut out = [0u8; 16];
        let n = m.read("tank/f", 0, &mut out).unwrap();
        assert_eq!(&out[..n], b"in the pool");
        assert_eq!(m.write("tank", 0, b"x"), Err(Status::MountPoint));
        assert_eq!(m.rename("tank/f", "g"), Err(Status::CrossMount));
        let mut names = Vec::new();
        m.list("", 0, &mut |name, _, _| {
            names.push(String::from(name));
            true
        })
        .unwrap();
        assert!(names.contains(&String::from("tank")), "{names:?}");
        assert_eq!(m.pool_request("tank", 5, &[]).unwrap(), b":5");
        assert_eq!(m.pool_request("tank/sub", 0, &[]).unwrap(), b"sub:0");
        assert_eq!(m.pool_request("nothere", 0, &[]), Err(Status::NotFound));
        // A removal promised wiped: not on a pool (its wipe is not stepped).
        assert_eq!(m.remove_wiped("tank/f"), Err(Status::NotSupported));
        // An answer longer than a message: cut, its end marked.
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request::new(protocol::POOL, "tank", 99).encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        let length = crate::serve_admin(&mut m, crate::Access::ReadWrite, true, &message[..n], &mut reply).unwrap();
        assert_eq!(length, MESSAGE_MAX);
        assert_eq!(reply[0], Status::Ok as u8);
        assert!(reply[..length].ends_with(b"\n..."));
        // A commit that fails with the pool's mount going on (no room):
        // kept. Then one that ends it: dropped, the rest served.
        fail.set(true);
        assert!(m.commit_held().is_ok());
        assert_eq!(m.pool_names().len(), 1);
        ended.set(true);
        assert!(m.commit_held().is_ok());
        assert!(m.pool_names().is_empty());
        assert_eq!(m.pool_request("tank", 0, &[]), Err(Status::NotFound));
    }

}
