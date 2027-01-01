//! Files on a disk: a TaajFS volume, through any block device.
//!
//! Each request becomes one TaajFS change, and every TaajFS change is
//! copy-on-write and committed by a single superblock write before it
//! returns. So when the client hears "ok", the change is on the disk;
//! and if the power fails at any moment, the disk holds either the state
//! before the request or the state after it - never half of it.
//!
//! The protocol asks for a little more than TaajFS offers directly, and
//! each request still has to be one commit, so that a refused or
//! interrupted request changes nothing:
//!
//!   - writing a file that does not exist yet: `put_at`, its contents
//!     zeros and then the data - create and fill in one commit, instead
//!     of create, then write
//!   - truncate of a file that does not exist yet: `put_at` of nothing
//!     at the length
//!
//! Each name in a path is shorter on TaajFS than the protocol allows:
//! 27 bytes. Directories are TaajFS's own; a path is handed to it whole.
//!
//! A writable clone's files (J114, j114-rest-1) are at `.clones/NAME/...`:
//! `.clones` is this store's, not the volume's - no such directory is on
//! the disk - and each method runs the volume's own operation on the rest
//! of the path inside `Volume::in_clone` (`DiskStore::on`). Hidden from
//! the root's listing, as ZFS's `.zfs`; reached by name.

use taajfs::format::LONG_NAME_MAX as TAAJFS_NAME_MAX;
use taajfs::{BlockDevice, Error, Volume};

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use crate::protocol::{self, Kind, Status};
use crate::{names, valid_directory, valid_path, ResealStep, Store};

/// The directory a volume's writable clones are reached by, at the root
/// (j114-rest-1): `.clones/NAME/...` is the clone NAME's tree.
pub const CLONES: &str = ".clones";

/// Where a path is (j114-rest-1).
#[derive(Debug, PartialEq, Eq)]
enum Place<'a> {
    /// In the live tree: the path as it was given.
    Live(&'a str),
    /// `.clones` itself.
    Clones,
    /// In the clone `name`: the path from its root ("" the root itself).
    Clone { name: &'a str, rest: String },
}

fn place(path: &str) -> Place<'_> {
    let mut parts = names(path);
    if parts.next() != Some(CLONES) {
        return Place::Live(path);
    }
    match parts.next() {
        None => Place::Clones,
        Some(name) => Place::Clone { name, rest: parts.collect::<Vec<_>>().join("/") },
    }
}

/// What `.clones` says of itself: a directory of root's that nobody
/// writes in - clones are made and deleted with CLONE.
const CLONES_META: protocol::FileMeta = protocol::FileMeta { owner: 0, group: 0, mode: 0o555, changed: 0, accessed: 0, links: 2 };

/// How many steps of an owed wipe between saves of how far it came
/// (k184-rest-4): with the service's 256 blocks a step, one commit for
/// each 64 MiB.
const OWED_SAVE_EVERY: u32 = 64;

pub struct DiskStore<D: BlockDevice> {
    volume: Volume<D>,
    /// A scrub under way (J116).
    scrub: Option<taajfs::Scrub>,
    /// A whole-volume trim under way (fstools-1).
    trim: Option<taajfs::Trim>,
    /// A wipe owed since a crash (k184-rest-4), under way, and how many
    /// steps it has taken: its record says how far it came every
    /// OWED_SAVE_EVERY of them.
    owed: Option<taajfs::Trim>,
    owed_steps: u32,
    /// Why the owed wipe could not begin at the mount: said once, by the
    /// next step (`owed_wipe_step`).
    owed_failed: Option<Status>,
    /// Whether changes are refused for now (`rest_while`).
    resting: Option<fn() -> bool>,
    /// Per-user keys (K184, k184-3): how many sessions of each user hold
    /// their key here. USER_KEY_ADD counts one up, USER_KEY_REMOVE one
    /// down; the key is let go only when the last one ends, so a user
    /// logged in on two terminals who logs out of one keeps their files
    /// on the other.
    sessions: alloc::collections::BTreeMap<u16, u32>,
    /// Homes being sealed with their user's key (k184-wipe-1), one per
    /// user at most: stepped between requests (`reseal_step`), dropped
    /// when the user's last session ends (the volume's record keeps it
    /// owed for their next log-in).
    reseals: Vec<taajfs::Reseal>,
    /// Each clone a file's identity was asked in (j114-rest-1), and the
    /// number that tells its files from the live tree's and another
    /// clone's: a clone's inode table numbers its own files from 1 too.
    clone_ids: BTreeMap<String, u64>,
    /// A volume on a pool (fs-pool-1, phase 3): its POOL requests and its
    /// walk (`crate::pool`). None on any other device.
    pool: Option<alloc::boxed::Box<dyn crate::pool::PoolOps<D>>>,
}

/// What a TaajFS error means to a client.
fn status(error: Error) -> Status {
    match error {
        Error::NotFound => Status::NotFound,
        Error::Name => Status::BadName,
        Error::Full => Status::Full,
        Error::TooBig => Status::TooBig,
        Error::Exists => Status::Exists,
        Error::NotDirectory => Status::NotDirectory,
        Error::IsDirectory => Status::IsDirectory,
        Error::NotEmpty => Status::NotEmpty,
        Error::IntoItself => Status::IntoItself,
        Error::BadSize | Error::SealRoom(_) | Error::SealGrowth(_) => Status::BadRequest,
        // A request that reached a symbolic link (J77) where it wanted
        // what the link points to: the client follows it (`find_link`).
        // READLINK of something that is not one: EINVAL.
        Error::IsLink => Status::Link,
        // A socket's node (unix-named-1), read or written as a file.
        Error::IsSocket => Status::NotSupported,
        // A file sealed with a user's key that is not loaded (K184): its
        // user is not logged in.
        Error::Locked => Status::Locked,
        Error::NotLink => Status::BadRequest,
        // Queries (J112).
        Error::Query(_) => Status::BadQuery,
        Error::NotIndexed => Status::NotIndexed,
        Error::InUse(_) => Status::Full,
        Error::Quota(_) => Status::Quota,
        Error::NoCopies | Error::Encrypted(_) | Error::InClone(_) => Status::NotSupported,
        // Made smaller while a program runs from a file held for it (J29
        // part 2): asked again once it ends.
        Error::Held => Status::Busy,
        // A block that is not what was written (J74) is the disk's fault
        // too: an error, never wrong data.
        Error::Device(_) | Error::Magic | Error::NoSuper | Error::Corrupt(_) | Error::Checksum(_) => Status::DiskError,
    }
}

/// A protocol path, to a file, that TaajFS can also store.
fn check(path: &str) -> Result<&str, Status> {
    if valid_path(path) { check_directory(path) } else { Err(Status::BadName) }
}

/// The same, for a path that may also be the root.
fn check_directory(path: &str) -> Result<&str, Status> {
    if valid_directory(path) && names(path).all(|name| name.len() <= TAAJFS_NAME_MAX) {
        Ok(path)
    } else {
        Err(Status::BadName)
    }
}

fn kind(file: &taajfs::FileInfo) -> Kind {
    kind_of(file.kind)
}

#[cfg(test)]
impl<D: BlockDevice> DiskStore<D> {
    /// The volume's version, for tests outside this file.
    pub(crate) fn version(&self) -> u32 {
        self.volume.superblock().version
    }

    pub(crate) fn device_mut(&mut self) -> &mut D {
        self.volume.device_mut()
    }
}

/// A socket node's stamp with its volume's id (`socket_identity`):
/// FNV-1a over both - not a secret, only two numbers made one.
fn mix_identity(volume: [u8; 16], stamp: u64) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in volume.iter().chain(stamp.to_le_bytes().iter()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn kind_of(kind: u32) -> Kind {
    match kind {
        taajfs::format::TYPE_DIR => Kind::Directory,
        taajfs::format::TYPE_SYMLINK => Kind::Symlink,
        taajfs::format::TYPE_SOCKET => Kind::Socket,
        _ => Kind::File,
    }
}

impl<D: BlockDevice> DiskStore<D> {
    /// Mounts the volume on `device`. The error says why not - most
    /// often, that there is no TaajFS volume there.
    ///
    /// The volume is made one whose files carry change stamps and
    /// times (version 6, `Volume::allow_times`; stamps came with
    /// version 4), so that `make` can tell what changed last and `ls -l`
    /// when - and one that keeps its free map on the disk (version 7,
    /// `Volume::allow_free_map`, J73), so that the next mount reads the
    /// map, not the whole tree - and one whose every pointer carries
    /// its block's checksum (version 8, `Volume::allow_checksums`, J74),
    /// so that a disk returning wrong bytes is an error, never wrong
    /// data. If that cannot be written the volume is
    /// used as it is: the disk is then refusing writes anyway, and a cut
    /// partway leaves it as safe to use as before (see `raise_version`).
    pub fn mount(device: D) -> Result<DiskStore<D>, Error> {
        Ok(Self::serving(Volume::mount(device)?))
    }

    /// `mount` with no falling back to the older superblock slot
    /// (taajfs-fallback-1, `Volume::mount_newest`): for the system disk
    /// opened with the key kept in fs's hold (k109key-1), which must never
    /// open an older state than the newest - a log-in's password decides
    /// that. Refused: the device back, nothing written.
    pub fn mount_newest(device: D) -> Result<DiskStore<D>, (D, Error)> {
        Volume::mount_newest(device).map(Self::serving)
    }

    /// A volume mounted, made ready to serve (`mount`).
    fn serving(volume: Volume<D>) -> DiskStore<D> {
        let mut volume = volume;
        let _ = volume.allow_times();
        let _ = volume.allow_free_map();
        let _ = volume.allow_checksums();
        // Small files in their inodes (version 19, inline-1): a data
        // block less to write and read for each - from the first small
        // file written. A volume only mounted, or only read, is not
        // written: it keeps its version byte for byte.
        volume.set_inline_raise(true);
        // Commits with a record of what they wrote (version 22, j115-3):
        // the superblock goes with the tree, one flush a commit, not two.
        // From the first change, as above.
        volume.set_record_raise(true);
        // A commit's blocks side by side, one run on the disk (J115).
        volume.set_meta_runs(true);
        // A key file's removal whose wipe a crash cut short (k184-rest-4,
        // `Volume::delete_wiped`'s record): begun now, from where its
        // record says it reached, and stepped between requests
        // (`owed_wipe_step`), so the service answers meanwhile. Nothing
        // is written when none is owed; a disk refusing writes keeps the
        // record for the next mount, and why it could not begin is the
        // first step's answer, for the service to say.
        let (owed, owed_failed) = match volume.wipe_owed_start() {
            Ok(owed) => (owed, None),
            Err(error) => (None, Some(status(error))),
        };
        // A volume with no id (volid-1) gets one at its first change, from
        // the source the service gives (`set_volume_id_source`); not now.
        DiskStore { volume, scrub: None, trim: None, owed, owed_failed, owed_steps: 0, resting: None, sessions: alloc::collections::BTreeMap::new(), reseals: Vec::new(), clone_ids: BTreeMap::new(), pool: None }
    }

    /// Where a volume without an id gets one, at its first change
    /// (volid-1): on TheTaaJ, its random source. Nothing is written now.
    pub fn set_volume_id_source(&mut self, source: fn() -> [u8; 16]) {
        self.volume.set_volume_id_source(source);
    }

    /// Where the times of files written from now on come from:
    /// nanoseconds since 1970 (the machine's clock, on TheTaaJ).
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.volume.set_clock(clock);
    }

    /// Whether the blocks commits free are told to the device (J117):
    /// for a disk that takes discards.
    pub fn set_discard(&mut self, on: bool) {
        self.volume.set_discard(on);
    }

    /// Whether the blocks freed are told only when the service is idle
    /// (`Store::discard_step`, j115-commit-2), not by each commit.
    pub fn set_discard_later(&mut self, on: bool) {
        self.volume.set_discard_later(on);
    }

    /// No change is tried while `resting` says so (disk-gone-1): each is
    /// refused with DiskError, as the disk just did with one, and what is
    /// on the disk is still read. Each failed commit ends the service -
    /// what it has in memory is then not what the disk holds - and init
    /// gives up on one that ends again and again: a worn-out disk took
    /// every file with it that could still be read.
    pub fn rest_while(&mut self, resting: fn() -> bool) {
        self.resting = Some(resting);
    }

    /// The volume, to change it.
    fn changed(&mut self) -> Result<&mut Volume<D>, Status> {
        if self.resting.is_some_and(|resting| resting()) {
            return Err(Status::DiskError);
        }
        self.resting = None;
        Ok(&mut self.volume)
    }

    pub fn free_blocks(&self) -> u64 {
        self.volume.free_blocks()
    }

    /// The volume is on a pool (fs-pool-1, phase 3): `ops` answers its
    /// POOL requests and steps its walk.
    pub fn set_pool(&mut self, ops: alloc::boxed::Box<dyn crate::pool::PoolOps<D>>) {
        self.pool = Some(ops);
    }

    /// The device changed - what it keeps of its own: K109's user slots
    /// on a sealed system disk (`crate::unlock`) - then, if `change` said
    /// yes, commits of the superblock alone write it (with whatever was
    /// held): a second one while `pending` says the change is still to
    /// be written (a slot change waits one commit while the other
    /// superblock is behind: `Sealed::user_slots_pending`). DiskError,
    /// as any change, while the disk rests.
    pub fn change_device<T, E>(&mut self, change: impl FnOnce(&mut D) -> Result<T, E>, pending: impl Fn(&D) -> bool) -> Result<Result<T, E>, Status> {
        let volume = self.changed()?;
        let changed = change(volume.device_mut());
        if changed.is_ok() {
            volume.commit_superblock().map_err(status)?;
            if pending(volume.device()) {
                volume.commit_superblock().map_err(status)?;
            }
            if pending(volume.device()) {
                return Err(Status::DiskError);
            }
        }
        Ok(changed)
    }

    /// The device, to read what it keeps of its own.
    pub fn device(&self) -> &D {
        self.volume.device()
    }

    pub fn total_blocks(&self) -> u64 {
        self.volume.superblock().total_blocks
    }

    /// Why the mount took the older superblock slot, if it did
    /// (taajfs-fallback-1, `Volume::fallen_back`): the newer one's root or
    /// free map does not read. For the service to say at once - the next
    /// commit writes over the slot passed over.
    pub fn fallen_back(&self) -> Option<&str> {
        self.volume.fallen_back()
    }

    /// Unmounts, handing the device back.
    pub fn into_device(self) -> D {
        self.volume.into_device()
    }

    /// The size of the file `name`, or None if there is nothing there.
    fn existing(&mut self, name: &str) -> Result<Option<u64>, Status> {
        match self.on(name, |v, path| v.lookup(path)) {
            Ok(file) if kind(&file) == Kind::Directory => Err(Status::IsDirectory),
            Ok(file) => Ok(Some(file.size)),
            Err(Status::NotFound) => Ok(None),
            Err(status) => Err(status),
        }
    }

    /// STAT's answer from what `Volume::metadata` found at `path` (a
    /// path `check_directory` took, not `.clones`).
    fn stat_all_of(&mut self, path: &str, meta: &taajfs::Metadata) -> crate::StatAll {
        let kind = kind_of(meta.kind);
        let directory = kind == Kind::Directory;
        // Which file, from the same walk (`Volume::metadata`'s number):
        // what `identity` says, without walking the path again.
        let file = if meta.number == 0 { 0 } else { self.numbered(path, meta.number) };
        crate::StatAll {
            file,
            kind,
            size: meta.size,
            stamp: if directory { 0 } else { meta.stamp },
            time: if directory { 0 } else { meta.modified },
            meta: protocol::FileMeta {
                owner: meta.owner,
                group: meta.group,
                mode: u32::from(meta.mode),
                changed: meta.changed,
                accessed: meta.accessed,
                links: u32::from(meta.links),
            },
        }
    }

    /// `work` done on the tree `path` is in, given the path in that tree
    /// (j114-rest-1): the live tree's, or a clone's - inside
    /// `Volume::in_clone`, so what it reads is the clone's and what it
    /// changes goes to the clone, one commit as any change. `.clones`
    /// itself is no tree: NotPermitted (what it may answer, each caller
    /// says first).
    fn on<T>(&mut self, path: &str, mut work: impl FnMut(&mut Volume<D>, &str) -> Result<T, Error>) -> Result<T, Status> {
        let mut once = |volume: &mut Volume<D>| match place(path) {
            Place::Live(path) => Some(work(volume, path)),
            Place::Clones => None,
            Place::Clone { name, rest } => Some(volume.in_clone(name, |v| work(v, &rest))),
        };
        let Some(result) = once(&mut self.volume) else { return Err(Status::NotPermitted) };
        roomier(&mut self.volume, result, once).map_err(status)
    }

    /// Which file the inode-table number `number` is at `path` (J109,
    /// `identity`): the number itself in the live tree; in a clone
    /// (j114-rest-1), the number in the clone's own table with the
    /// clone's place among those asked about above it - never a live
    /// file's, nor another clone's. Never 0: numbers are from 1.
    fn numbered(&mut self, path: &str, number: u32) -> u64 {
        match place(path) {
            Place::Clone { name, .. } => {
                let next = self.clone_ids.len() as u64 + 1;
                let id = *self.clone_ids.entry(String::from(name)).or_insert(next);
                id << 32 | u64::from(number)
            }
            _ => u64::from(number),
        }
    }

    /// `on`, for a change: refused while the disk rests (`changed`).
    fn on_changed<T>(&mut self, path: &str, work: impl FnMut(&mut Volume<D>, &str) -> Result<T, Error>) -> Result<T, Status> {
        self.changed()?;
        self.on(path, work)
    }

    /// `on_changed`, for a change that makes, removes or renames what
    /// `path` names: never `.clones`, nor a clone's root - a clone is
    /// made and deleted with CLONE, by its name.
    fn on_named<T>(&mut self, path: &str, work: impl FnMut(&mut Volume<D>, &str) -> Result<T, Error>) -> Result<T, Status> {
        match place(path) {
            Place::Clones => Err(Status::NotPermitted),
            Place::Clone { rest, .. } if rest.is_empty() => Err(Status::NotPermitted),
            _ => self.on_changed(path, work),
        }
    }

    /// `work` on two paths in one tree (a rename, a link): both the live
    /// tree's or both one clone's. Between trees: CrossMount (EXDEV), as
    /// between volumes - they are different trees, which share blocks
    /// but no names.
    fn on_two(&mut self, from: &str, to: &str, work: impl FnMut(&mut Volume<D>, &str, &str) -> Result<(), Error>) -> Result<(), Status> {
        self.changed()?;
        let named = |place: &Place| match place {
            Place::Clones => false,
            Place::Clone { rest, .. } => !rest.is_empty(),
            Place::Live(_) => true,
        };
        let (from, to) = (place(from), place(to));
        if !named(&from) || !named(&to) {
            return Err(Status::NotPermitted);
        }
        let mut work = work;
        let mut once = |volume: &mut Volume<D>| match (&from, &to) {
            (Place::Live(from), Place::Live(to)) => Some(work(volume, from, to)),
            (Place::Clone { name, rest: from }, Place::Clone { name: other, rest: to }) if name == other => Some(volume.in_clone(name, |v| work(v, from, to))),
            _ => None,
        };
        let Some(result) = once(&mut self.volume) else { return Err(Status::CrossMount) };
        roomier(&mut self.volume, result, once).map_err(status)
    }
}

/// A change refused for want of room while changes are held (fs-meta-1):
/// the held ones committed - what they removed or replaced is free once
/// committed, not before - and the change tried once more. A removal
/// held by the intent log would otherwise make a write after it fail,
/// on a nearly full volume, for room its commit gives back: ENOSPC that
/// is not so. A change that fails does nothing (`Volume::hold`), so the
/// second try is the first's. The commit is `commit_held_and_go_on`'s:
/// holding goes on after it, and one that fails leaves the volume's
/// next `commit_held` failing too - the request loop then tells every
/// change it held as lost, as for any commit that fails. The request
/// itself is answered with the commit's own error (Full for a commit
/// that does not fit, DiskError for a device's).
fn roomier<D: BlockDevice, T>(volume: &mut Volume<D>, result: Result<T, Error>, mut again: impl FnMut(&mut Volume<D>) -> Option<Result<T, Error>>) -> Result<T, Error> {
    match result {
        Err(Error::Full) if volume.has_held_changes() => {
            volume.commit_held_and_go_on()?;
            again(volume).unwrap_or(Err(Error::Full))
        }
        result => result,
    }
}

/// A volume's size as the protocol gives it, a u32: every volume's
/// fits (the format's limit), so TooBig is for one that does not.
fn blocks32(blocks: u64) -> Result<u32, Status> {
    u32::try_from(blocks).map_err(|_| Status::TooBig)
}

impl<D: BlockDevice> Store for DiskStore<D> {
    /// K108's views: TaajFS keeps names as they are written.
    fn exact_names(&self) -> bool {
        true
    }

    /// The volume is this service's alone: every change to it is a
    /// request, seen by the MAP cache (J79).
    fn shares_maps(&self) -> bool {
        true
    }

    /// TaajFS keeps a held file's blocks (J29 part 2,
    /// `Volume::hold_file`): in memory only, so nothing of a hold
    /// outlives the service.
    fn hold_file(&mut self, path: &str) -> Result<(u64, u64), Status> {
        // The live tree's files only: a clone's are answered a copy.
        let Place::Live(path) = place(check(path)?) else { return Err(Status::NotPermitted) };
        let id = self.volume.hold_file(path).map_err(status)?;
        Ok((id, self.volume.held_size(id).unwrap_or(0)))
    }

    fn read_held(&mut self, id: u64, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.volume.read_held(id, offset, out).map_err(status)
    }

    fn release_hold(&mut self, id: u64) {
        self.volume.release_hold(id);
    }

    fn held_version(&self, id: u64) -> Option<Vec<u8>> {
        self.volume.held_version(id).map(|version| version.to_bytes().to_vec())
    }

    /// Only the version the live tree still has (k88-restart-1,
    /// `Volume::hold_version`): an older one's blocks are free on the
    /// disk, and may be another file's by now.
    fn hold_again(&mut self, path: &str, version: &[u8]) -> Result<(u64, u64), Status> {
        let Place::Live(path) = place(check(path)?) else { return Err(Status::NotPermitted) };
        let version = taajfs::HeldVersion::from_bytes(version).ok_or(Status::BadRequest)?;
        let id = self.volume.hold_version(path, version).map_err(status)?.ok_or(Status::NotFound)?;
        Ok((id, self.volume.held_size(id).unwrap_or(0)))
    }

    fn list(
        &mut self,
        directory: &str,
        from: usize,
        each: &mut dyn FnMut(&str, Kind, u64) -> bool,
    ) -> Result<(), Status> {
        self.list_identified(directory, from, &mut |name, kind, size, _| each(name, kind, size))
    }

    /// `list`, with each file's `identity` - its number in the inode table
    /// where it has one (J109), read with the directory (`FileInfo`'s
    /// `number`): no walk per name.
    fn list_identified(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64, u64) -> bool) -> Result<(), Status> {
        // On disk, a directory is in the order things were made; the
        // protocol promises name order, so that paging is stable.
        let directory = check_directory(directory)?;
        // `.clones`: each clone, a directory.
        if place(directory) == Place::Clones {
            let mut clones = self.volume.clone_times().map_err(status)?;
            clones.sort();
            for (name, _) in clones.iter().skip(from) {
                if !each(name, Kind::Directory, 0, 0) {
                    break;
                }
            }
            return Ok(());
        }
        let mut files = self.on(directory, |v, path| v.list_in(path))?;
        // The root's: `.clones` is not listed (nor a `.clones` of the
        // volume's own, which it shadows).
        if names(directory).next().is_none() {
            files.retain(|file| file.name != CLONES);
        }
        files.sort_by(|a, b| a.name.cmp(&b.name));
        for file in files.iter().skip(from) {
            let identity = if file.number == 0 { 0 } else { self.numbered(directory, file.number) };
            if !each(&file.name, kind(file), file.size, identity) {
                break;
            }
        }
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        let path = check_directory(path)?;
        if place(path) == Place::Clones {
            return Ok((Kind::Directory, 0));
        }
        let file = self.on(path, |v, path| v.lookup(path))?;
        Ok((kind(&file), file.size))
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        let path = check_directory(path)?;
        if place(path) == Place::Clones {
            return Ok(0);
        }
        self.on(path, |v, path| {
            let file = v.lookup(path)?;
            v.stamp(&file)
        })
    }

    fn time(&mut self, path: &str) -> Result<u64, Status> {
        let path = check_directory(path)?;
        if place(path) == Place::Clones {
            return Ok(0);
        }
        self.on(path, |v, path| {
            let file = v.lookup(path)?;
            v.time(&file)
        })
    }

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        self.on_named(check(name)?, |v, path| v.touch(path))
    }

    /// STAT's answer from one walk of the path (smallfiles-2, J115): the
    /// four calls each walked it, and a lookup was three quarters of the
    /// request's work. The same answer: a directory's stamp and time are
    /// 0, as `stamp` and `time` say.
    fn stat_all(&mut self, path: &str, follow: bool) -> Result<crate::StatAll, Status> {
        let path = check_directory(path)?;
        if place(path) == Place::Clones {
            return Ok(crate::StatAll { kind: Kind::Directory, size: 0, stamp: 0, time: 0, meta: CLONES_META, file: 0 });
        }
        let meta = self.on(path, |v, path| v.metadata(path))?;
        if kind_of(meta.kind) == Kind::Symlink && follow {
            return Err(Status::Link);
        }
        Ok(self.stat_all_of(path, &meta))
    }

    /// `stat_all` and the file's bytes from the same walk (fs-small-1,
    /// `Volume::metadata_and_first`). A path `read` would refuse (the
    /// root, a name not valid as a file's) and `.clones` go as two looks,
    /// as before: so the bytes are only ever what `read` gives.
    fn stat_first(&mut self, path: &str, out: &mut [u8]) -> Result<(crate::StatAll, Option<usize>), Status> {
        if check(path).is_err() || place(path) == Place::Clones {
            return crate::stat_then_read(self, path, out);
        }
        let (meta, first) = self.on(path, |v, path| v.metadata_and_first(path, out))?;
        Ok((self.stat_all_of(path, &meta), first))
    }

    /// TaajFS keeps them (version 8, J76); an older layout reads as
    /// the volume's defaults.
    fn metadata(&mut self, path: &str) -> Result<protocol::FileMeta, Status> {
        let path = check_directory(path)?;
        if place(path) == Place::Clones {
            return Ok(CLONES_META);
        }
        let meta = self.on(path, |v, path| v.metadata(path))?;
        Ok(protocol::FileMeta {
            owner: meta.owner,
            group: meta.group,
            mode: u32::from(meta.mode),
            changed: meta.changed,
            accessed: meta.accessed,
            links: u32::from(meta.links),
        })
    }

    fn set_mode(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        self.on_changed(check_directory(path)?, |v, path| v.set_mode(path, mode))
    }

    fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<(), Status> {
        self.on_changed(check_directory(path)?, |v, path| v.set_owner(path, owner, group))
    }

    fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status> {
        self.on_changed(check_directory(path)?, |v, path| v.set_times(path, accessed, modified))
    }

    // (A directory's too, the root's among them: TaajFS version 23.)
    fn attributes(&mut self, path: &str) -> Result<alloc::vec::Vec<crate::Attribute>, Status> {
        self.on(check_directory(path)?, |v, path| v.attributes(path))
    }

    fn set_attribute(&mut self, path: &str, attribute: crate::Attribute) -> Result<(), Status> {
        self.on_changed(check_directory(path)?, |v, path| v.set_attribute(path, attribute.clone()))
    }

    fn remove_attribute(&mut self, path: &str, name: &str) -> Result<(), Status> {
        match self.on_changed(check_directory(path)?, |v, path| v.remove_attribute(path, name))? {
            true => Ok(()),
            false => Err(Status::NoAttribute),
        }
    }

    /// In a clone, from the clone's own indexes. `.clones` holds no files
    /// of its own to find.
    fn query(&mut self, path: &str, text: &str) -> Result<alloc::vec::Vec<alloc::string::String>, Status> {
        let path = check_directory(path)?;
        if place(path) == Place::Clones {
            return Err(Status::NotSupported);
        }
        self.on(path, |v, path| v.query(path, text))
    }

    /// As `query`: in a clone, from the clone's own indexes.
    fn query_file(&mut self, dir: &str, path: &str, text: &str) -> Result<Option<alloc::vec::Vec<(alloc::string::String, bool)>>, Status> {
        let dir = check_directory(dir)?;
        if place(dir) == Place::Clones {
            return Err(Status::NotSupported);
        }
        self.on(dir, |v, dir| v.query_file(dir, path, text))
    }

    /// The volume's (`Volume::other_names`); in a clone, from the
    /// clone's own names map, given back under `.clones/NAME/`.
    fn other_names(&mut self, path: &str) -> Result<alloc::vec::Vec<alloc::string::String>, Status> {
        // The root too (a directory: none) - a stick's, at its mount
        // point, is "" here.
        let path = check_directory(path)?;
        let prefix = match place(path) {
            Place::Clones => return Ok(alloc::vec::Vec::new()),
            Place::Clone { name, .. } => alloc::format!("{CLONES}/{name}/"),
            Place::Live(_) => alloc::string::String::new(),
        };
        let names = self.on(path, |v, path| v.other_names(path))?;
        Ok(names.into_iter().map(|name| alloc::format!("{prefix}{name}")).collect())
    }

    fn indexes(&mut self) -> Result<alloc::vec::Vec<(alloc::string::String, u32)>, Status> {
        self.volume.indexes().map_err(status)
    }

    /// The volume's blocks, and the free map's count of the free ones.
    /// Every free block is a program's to have: TaajFS keeps none back
    /// (a commit that would not fit is refused, Full, and the volume is
    /// left as it was).
    fn space(&mut self) -> Result<crate::protocol::Space, Status> {
        let free = self.volume.free_blocks();
        Ok(crate::protocol::Space {
            block_size: taajfs::format::BLOCK_SIZE as u32,
            blocks: self.volume.superblock().total_blocks,
            free,
            available: free,
            name_max: taajfs::format::LONG_NAME_MAX as u32,
            flags: 0,
            volume_id: self.volume.volume_id(),
        })
    }

    fn make_index(&mut self, name: &str, kind: u32) -> Result<(), Status> {
        self.changed()?.make_index(name, kind).map_err(status)
    }

    fn remove_index(&mut self, name: &str) -> Result<(), Status> {
        match self.changed()?.remove_index(name).map_err(status)? {
            true => Ok(()),
            false => Err(Status::NoAttribute),
        }
    }

    /// A file with more than one name: its number in TaajFS's inode
    /// table (J109), the same for each name.
    /// In a clone (j114-rest-1), the number in the clone's own table with
    /// the clone's place among those asked about above it: never a live
    /// file's, nor another clone's.
    fn identity(&mut self, path: &str) -> Option<u64> {
        let path = check_directory(path).ok()?;
        let number = self.on(path, |v, path| v.link_number(path)).ok().flatten()?;
        Some(self.numbered(path, number))
    }

    fn link(&mut self, from: &str, to: &str) -> Result<(), Status> {
        let (from, to) = (check(from)?, check(to)?);
        self.on_two(from, to, |v, from, to| v.link(from, to))
    }

    fn symlink(&mut self, path: &str, target: &[u8]) -> Result<(), Status> {
        self.on_named(check(path)?, |v, path| v.symlink(path, target))
    }

    /// A socket's node (unix-named-1): TaajFS's version 25, raised to at
    /// the first.
    fn make_socket(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        self.on_named(check(path)?, |v, path| v.make_socket(path, mode))
    }

    /// A socket node's identity (unix-named-2): its inode's stamp - the
    /// commit that made it, which TaajFS keeps through renames and
    /// changes of owner, mode and times (only its bytes would change it,
    /// and it has none) - with the volume's id mixed in, so that a node
    /// of another volume mounted at the path, made in a commit of the
    /// same number, is not taken for it. A roll back brings nodes of
    /// older commits; a node made later has a later stamp.
    ///
    /// Never the same for two socket nodes of one volume: TaajFS makes
    /// each in a commit no other was made in (`Volume::make_socket`
    /// commits what is held first - the second review found two made in
    /// one request group sharing one), and generations only go up, a
    /// roll back's too - for 2^32 commits, a generation's u32. Across
    /// volumes, the bound is their ids: two volumes with none (made
    /// before volid-1 and never changed by a service with random bytes
    /// - one that has them gives an id at the first change, a socket's
    /// node included) mix the same zeros, and a node of one may be taken
    /// for the other's made in a commit of the same number; and a 64-bit
    /// FNV-1a of two different inputs may meet, about one in 2^64.
    fn socket_identity(&mut self, path: &str) -> Result<u64, Status> {
        if self.stat(path)?.0 != Kind::Socket {
            return Err(Status::NotSupported);
        }
        let stamp = self.stamp(path)?;
        Ok(mix_identity(self.volume.volume_id().unwrap_or([0; 16]), stamp))
    }

    fn read_link(&mut self, path: &str) -> Result<alloc::vec::Vec<u8>, Status> {
        self.on(check(path)?, |v, path| v.read_link(path))
    }

    /// Each name on the way down, looked up in turn, until one is a
    /// link: asked only after a request failed, so a path with none
    /// costs nothing more.
    fn find_link(&mut self, path: &str, last: bool) -> Option<(usize, alloc::vec::Vec<u8>)> {
        let parts: alloc::vec::Vec<&str> = names(path).collect();
        for at in 1..=parts.len() {
            if at == parts.len() && !last {
                return None;
            }
            let prefix = parts[..at].join("/");
            // `.clones` and a clone's root are directories, never links.
            match place(&prefix) {
                Place::Clones => continue,
                Place::Clone { rest, .. } if rest.is_empty() => continue,
                _ => {}
            }
            let file = self.on(&prefix, |v, path| v.lookup(path)).ok()?;
            if file.kind == taajfs::format::TYPE_SYMLINK {
                let target = self.on(&prefix, |v, path| v.read_link(path)).ok()?;
                return Some((prefix.len(), target));
            }
            if file.kind != taajfs::format::TYPE_DIR {
                return None;
            }
        }
        None
    }

    /// `.clones` is there already (Exists); a clone is made with CLONE.
    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        let path = check(path)?;
        if place(path) == Place::Clones {
            return Err(Status::Exists);
        }
        self.on_named(path, |v, path| v.make_directory(path))
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.on(check(name)?, |v, path| {
            let file = v.lookup(path)?;
            v.read_at(&file, offset, out)
        })
    }

    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        let name = check(name)?;
        let size = self.existing(name)?;
        let start = if offset == protocol::APPEND { size.unwrap_or(0) } else { offset };
        // Past what a file may reach (just under 4 GiB below version 8;
        // the volume's size at 8): refused before anything is done.
        let end = start.checked_add(data.len() as u64).filter(|&end| end <= self.volume.max_file_size()).ok_or(Status::TooBig)?;
        match size {
            Some(size) => {
                self.on_changed(name, |v, path| v.write_at(path, start, data))?;
                Ok(size.max(end))
            }
            None => {
                // New: made and filled in one commit.
                self.on_named(name, |v, path| v.put_at(path, start, data))?;
                Ok(end)
            }
        }
    }

    /// One commit (`Volume::put`): the old contents replaced, the file's
    /// owner, group, mode and attributes kept, or the file made.
    fn write_whole(&mut self, name: &str, data: &[u8]) -> Result<u64, Status> {
        let name = check(name)?;
        self.existing(name)?;
        if data.len() as u64 > self.volume.max_file_size() {
            return Err(Status::TooBig);
        }
        self.on_named(name, |v, path| v.put(path, data))?;
        Ok(data.len() as u64)
    }

    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        let name = check(name)?;
        // Cut or grown in place - what it keeps is not read - or, not
        // there yet, made that long.
        match self.existing(name)? {
            Some(_) => self.on_changed(name, |v, path| v.truncate(path, length)),
            None => self.on_named(name, |v, path| v.put_at(path, length, &[])),
        }
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        self.on_named(check(name)?, |v, path| v.delete(path))
    }

    /// The removal and the record of the wipe owed in one commit, then
    /// the wipe begun from the free space's first block, stepped as an
    /// owed wipe is (`owed_wipe_step`). One under way already starts
    /// again from the first block: the new removal freed blocks it may
    /// have passed. In a clone: NotSupported (the record is the whole
    /// volume's).
    fn remove_wiped(&mut self, name: &str) -> Result<u8, Status> {
        if self.trim.is_some() {
            return Err(Status::Busy);
        }
        let begun = self.on_named(check(name)?, |v, path| v.delete_wiped_begin(path))?;
        let still_reached = match begun {
            taajfs::WipeBegun::Sealed => return Ok(protocol::WIPE_SEALED),
            taajfs::WipeBegun::Owed { still_reached } => still_reached,
        };
        self.owed_steps = 0;
        self.owed_failed = None;
        match self.volume.wipe_owed_start() {
            Ok(owed) => self.owed = owed,
            // Said by the next step, the record kept for the next mount.
            Err(error) => {
                self.owed = None;
                self.owed_failed = Some(status(error));
            }
        }
        Ok(if still_reached { protocol::WIPE_STILL_REACHED } else { protocol::WIPE_OWED })
    }

    fn hold(&mut self) {
        self.volume.hold();
    }

    fn commit_held(&mut self) -> Result<(), Status> {
        self.volume.commit_held().map_err(status)
    }

    fn holds_changes(&self) -> bool {
        self.volume.has_held_changes()
    }

    /// TaajFS holds a change in its pending tree until `commit_held`
    /// (J71), and says how much (write-batch-1).
    fn defers_writes(&self) -> bool {
        true
    }

    fn held_bytes(&self) -> u64 {
        self.volume.held_blocks() as u64 * taajfs::format::BLOCK_SIZE as u64
    }

    fn free_for_writes(&self) -> u64 {
        self.volume.free_blocks() * taajfs::format::BLOCK_SIZE as u64
    }

    fn committed_generation(&self) -> Option<u64> {
        Some(self.volume.superblock().generation)
    }

    fn sync(&mut self) -> Result<(), Status> {
        self.volume.flush().map_err(status)
    }

    fn cache_counts(&self) -> Option<(u64, u64)> {
        self.volume.device().cache_counts()
    }

    fn cache_bytes(&self) -> u64 {
        (self.volume.device().cache_held() * taajfs::format::BLOCK_SIZE) as u64
    }

    fn cache_limit(&mut self, bytes: Option<u64>) -> u64 {
        let size = taajfs::format::BLOCK_SIZE as u64;
        let blocks = bytes.map(|bytes| usize::try_from(bytes / size).unwrap_or(usize::MAX));
        self.volume.device_mut().cache_limit(blocks) as u64 * size
    }

    fn cache_drop(&mut self) -> u64 {
        self.volume.device_mut().cache_drop() as u64 * taajfs::format::BLOCK_SIZE as u64
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        // TaajFS does it in one commit, replacing what was there if
        // POSIX allows it: see Volume::rename.
        let (from, to) = (check(from)?, check(to)?);
        self.on_two(from, to, |v, from, to| v.rename(from, to))
    }

    /// One scrub at a time: a second one asked for while it runs is
    /// Busy.
    fn scrub_start(&mut self) -> Result<(), Status> {
        // (One walk of a volume at a time: a pool's own is under way.)
        if self.scrub.is_some() || self.pool.as_ref().is_some_and(|p| p.walking()) {
            return Err(Status::Busy);
        }
        self.scrub = Some(self.changed()?.scrub_start().map_err(status)?);
        Ok(())
    }

    /// The scrub's next step; it is over, done or not, if the step fails.
    fn scrub_step(&mut self, budget: usize) -> Result<Option<[u64; 4]>, Status> {
        let Some(mut scrub) = self.scrub.take() else {
            return Err(Status::BadRequest);
        };
        let done = match self.volume.scrub_step(&mut scrub, budget) {
            Ok(done) => done,
            Err(error) => {
                // Over: commits stop telling it what they free.
                self.volume.scrub_stop();
                return Err(status(error));
            }
        };
        if !done {
            self.scrub = Some(scrub);
            return Ok(None);
        }
        let counts = scrub.counts();
        Ok(Some([counts.pairs, counts.mended, counts.lost, counts.unknown]))
    }

    fn mended_on_reads(&self) -> u64 {
        self.volume.mended_on_reads()
    }

    fn pool_request(&mut self, _path: &str, number: u64, data: &[u8]) -> Result<Vec<u8>, Status> {
        let ops = self.pool.as_mut().ok_or(Status::NotSupported)?;
        if self.resting.is_some_and(|resting| resting()) {
            return Err(Status::DiskError);
        }
        ops.request(&mut self.volume, number, data)
    }

    /// Not while the store's own SCRUB walks (one walk at a time), nor
    /// while resting (`pool_step` takes none then).
    fn pool_owed(&mut self) -> bool {
        self.scrub.is_none() && !self.resting.is_some_and(|resting| resting()) && self.pool.as_mut().is_some_and(|p| p.owed(&mut self.volume))
    }

    fn pool_due_ms(&mut self) -> Option<u64> {
        match self.pool.as_mut() {
            Some(ops) if self.scrub.is_none() => ops.due_in_ms(&mut self.volume),
            _ => None,
        }
    }

    fn pool_ended(&mut self) -> bool {
        match self.pool.as_mut() {
            Some(ops) => ops.ended(&mut self.volume),
            None => false,
        }
    }

    fn pool_step(&mut self) -> Vec<String> {
        if self.scrub.is_some() || self.resting.is_some_and(|resting| resting()) {
            return Vec::new();
        }
        match self.pool.as_mut() {
            Some(ops) => ops.step(&mut self.volume),
            None => Vec::new(),
        }
    }

    /// One trim at a time; none on a disk that takes no discards (its
    /// count would be of blocks nothing was told of).
    fn trim_start(&mut self) -> Result<(), Status> {
        if self.trim.is_some() {
            return Err(Status::Busy);
        }
        if !self.volume.takes_discards() {
            return Err(Status::NotSupported);
        }
        self.trim = Some(self.changed()?.trim_start().map_err(status)?);
        Ok(())
    }

    /// A wipe of the free space (k184-rest-1): stepped as a trim is, one
    /// at a time with it. Any disk takes it: zeroes are written, not
    /// discards asked.
    fn wipe_start(&mut self) -> Result<(), Status> {
        if self.trim.is_some() {
            return Err(Status::Busy);
        }
        if self.volume.encrypted() {
            return Err(Status::NotSupported);
        }
        self.trim = Some(self.changed()?.wipe_start().map_err(status)?);
        Ok(())
    }

    /// Not while changes are refused (`rest_while`), as `owed_wipe`.
    fn discards_waiting(&self) -> bool {
        self.volume.discards_waiting() && !self.resting.is_some_and(|resting| resting())
    }

    fn discard_step(&mut self, runs: usize) -> u32 {
        match self.changed() {
            // (Never more than the volume's blocks, which fit a u32.)
            Ok(volume) => u32::try_from(volume.discard_waiting(runs)).unwrap_or(u32::MAX),
            Err(_) => 0,
        }
    }

    /// Not while changes are refused (`rest_while`): the service would
    /// only spin, its wait given up at once for a step that waits.
    fn owed_wipe(&self) -> bool {
        (self.owed.is_some() || self.owed_failed.is_some()) && !self.resting.is_some_and(|resting| resting())
    }

    /// The owed wipe's next step: once done, its record removed and how
    /// many blocks were written with zeroes. It stops if a step fails,
    /// its record kept for the next mount; it waits while changes are
    /// refused (`rest_while`).
    fn owed_wipe_step(&mut self, budget: u32) -> Option<Result<u32, Status>> {
        if self.resting.is_some_and(|resting| resting()) {
            return None;
        }
        if let Some(failed) = self.owed_failed.take() {
            return Some(Err(failed));
        }
        let mut wipe = self.owed.take()?;
        match self.changed().map(|v| v.trim_step(&mut wipe, u64::from(budget))) {
            Err(status) => Some(Err(status)),
            Ok(Err(error)) => Some(Err(status(error))),
            Ok(Ok(false)) => {
                self.owed_steps += 1;
                if self.owed_steps % OWED_SAVE_EVERY == 0 {
                    let _ = self.volume.wipe_owed_save(&wipe);
                }
                self.owed = Some(wipe);
                None
            }
            Ok(Ok(true)) => Some(self.volume.wipe_owed_end().map_err(status).and_then(|()| u32::try_from(wipe.told()).map_err(|_| Status::TooBig))),
        }
    }

    /// The trim's next step; it is over, done or not, if the step fails.
    fn trim_step(&mut self, budget: u32) -> Result<Option<u64>, Status> {
        let Some(mut trim) = self.trim.take() else {
            return Err(Status::BadRequest);
        };
        if !self.volume.trim_step(&mut trim, u64::from(budget)).map_err(status)? {
            self.trim = Some(trim);
            return Ok(None);
        }
        Ok(Some(trim.told()))
    }

    fn quotas(&mut self, owner: Option<u32>) -> Result<alloc::vec::Vec<(u32, [u64; 4])>, Status> {
        let quotas = self.volume.quotas().ok_or(Status::NotSupported)?;
        let said = |q: &taajfs::format::Quota| [q.block_limit, q.file_limit, q.blocks, q.files];
        Ok(match owner {
            Some(owner) => alloc::vec![(owner, quotas.get(&owner).map_or([0; 4], said))],
            None => quotas.iter().map(|(&owner, q)| (owner, said(q))).collect(),
        })
    }

    fn set_quota(&mut self, owner: u32, blocks: u64, files: u64) -> Result<(), Status> {
        self.changed()?.set_quota(owner, blocks, files).map_err(status)
    }

    /// Bigger only, and not past what the device holds; not while a scrub
    /// or a trim runs, whose places the new size would move (a volume
    /// with copies has them dropped and made again, `Volume::resize`).
    fn grow(&mut self, blocks: Option<u32>) -> Result<(u32, u32), Status> {
        if self.scrub.is_some() || self.trim.is_some() {
            return Err(Status::Busy);
        }
        let old = self.volume.superblock().total_blocks;
        let room = self.volume.device_blocks();
        let new = match (blocks.map(u64::from), room) {
            (Some(blocks), Some(room)) if blocks > room => return Err(Status::TooBig),
            (Some(blocks), _) => blocks,
            (None, Some(room)) => room,
            (None, None) => return Err(Status::NotSupported),
        };
        if new < old {
            return Err(Status::BadRequest);
        }
        let old32 = blocks32(old)?;
        self.changed()?.resize(new).map_err(status)?;
        // (A size the volume took fits: resize refuses any past the format's.)
        Ok((old32, blocks32(new)?))
    }

    /// Smaller (shrink-1): not bigger, and not while a scrub or a trim
    /// runs, as `grow`. What does not fit below the new end: Full.
    fn shrink(&mut self, blocks: u32) -> Result<(u32, u32), Status> {
        self.not_walking()?;
        let old = self.volume.superblock().total_blocks;
        if u64::from(blocks) > old {
            return Err(Status::BadRequest);
        }
        let old = blocks32(old)?;
        self.changed()?.resize(u64::from(blocks)).map_err(status)?;
        Ok((old, blocks))
    }

    // Snapshots and clones (J114, snap-3): the volume's own. What changes
    // which trees there are waits for a scrub or a trim to end, as grow
    // does: each walks the trees as they were when it began.
    fn snapshot_take(&mut self, name: &str) -> Result<(), Status> {
        self.not_walking()?;
        self.changed()?.snapshot(name).map_err(status)
    }

    fn snapshot_list(&mut self) -> Result<alloc::vec::Vec<(alloc::string::String, u64)>, Status> {
        self.volume.snapshot_times().map_err(status)
    }

    fn snapshot_delete(&mut self, name: &str) -> Result<(), Status> {
        self.not_walking()?;
        self.changed()?.delete_snapshot(name).map_err(status)
    }

    fn clone_make(&mut self, snapshot: &str, name: &str) -> Result<(), Status> {
        self.not_walking()?;
        self.changed()?.clone_snapshot(snapshot, name).map_err(status)
    }

    fn clone_list(&mut self) -> Result<alloc::vec::Vec<(alloc::string::String, u64)>, Status> {
        self.volume.clone_times().map_err(status)
    }

    fn clone_delete(&mut self, name: &str) -> Result<(), Status> {
        self.not_walking()?;
        self.changed()?.delete_clone(name).map_err(status)
    }

    fn roll_back(&mut self, name: &str, keep: Option<&str>) -> Result<Option<alloc::string::String>, Status> {
        self.not_walking()?;
        let keep = match keep {
            Some("") => Some(self.volume.rollback_name().map_err(status)?),
            Some(keep) => Some(alloc::string::String::from(keep)),
            None => None,
        };
        self.changed()?.roll_back_keeping(name, keep.as_deref()).map_err(status)?;
        Ok(keep)
    }

    /// A session of `user`'s more (k184-3). The first loads their key; a
    /// later one must bring the same key (Exists if not, and nothing
    /// counted), since a second key for one user would seal their files
    /// with two.
    fn user_key_add(&mut self, user: u16, key: &[u8; 32]) -> Result<(), Status> {
        if !self.volume.has_user_keys() {
            return Err(Status::NotSupported);
        }
        let held = self.sessions.get(&user).copied().unwrap_or(0);
        if held > 0 {
            match self.volume.device_mut().user_key_is(user, key) {
                Some(true) => {
                    self.sessions.insert(user, held.saturating_add(1));
                    return Ok(());
                }
                Some(false) => return Err(Status::Exists),
                // Counted but not loaded: not possible while this store
                // is the only one to load and let go - loaded again below.
                None => {}
            }
        }
        if !self.volume.device_mut().load_user_key(user, key) {
            return Err(Status::NotSupported);
        }
        self.sessions.insert(user, 1);
        Ok(())
    }

    /// A session of `user`'s ended (k184-3). While another holds their
    /// key, nothing else happens. When the last one ends, what is waiting
    /// to be written of theirs goes first, sealed with their key; then
    /// what the cache holds opened is forgotten, and the key let go.
    fn user_key_remove(&mut self, user: u16) -> Result<bool, Status> {
        if !self.volume.has_user_keys() {
            return Err(Status::NotSupported);
        }
        match self.sessions.get(&user).copied() {
            Some(held) if held > 1 => {
                self.sessions.insert(user, held - 1);
                return Ok(false);
            }
            _ => {
                self.sessions.remove(&user);
            }
        }
        // Their home's re-seal stops with their key; the volume's record
        // keeps it owed, and their next log-in begins it again.
        self.reseals.retain(|reseal| reseal.user() != user);
        self.volume.device_mut().flush().map_err(|_| Status::DiskError)?;
        self.volume.device_mut().forget_cached();
        self.volume.device_mut().drop_user_key(user);
        Ok(true)
    }

    /// An empty directory takes the key at once (`set_key`); one that is
    /// not (a home made before per-user keys, k184-wipe-1) is sealed with
    /// it file by file between requests (`reseal_begin`, `reseal_step`),
    /// which needs the user's key loaded. One already done, or under way,
    /// begins nothing.
    fn user_key_set(&mut self, path: &str, user: u16) -> Result<bool, Status> {
        if !self.volume.has_user_keys() {
            return Err(Status::NotSupported);
        }
        // A clone's files keep the keys they were sealed with: a key is
        // given to the live tree's directories.
        let path = match place(path) {
            Place::Live(path) => path,
            Place::Clones => return Err(Status::NotPermitted),
            Place::Clone { .. } => return Err(Status::NotSupported),
        };
        match self.changed()?.set_key(path, user) {
            Ok(()) => return Ok(false),
            Err(Error::NotEmpty) if user != 0 => {}
            Err(error) => return Err(status(error)),
        }
        if self.reseals.iter().any(|reseal| reseal.user() == user) {
            return Ok(true);
        }
        match self.volume.reseal_begin(path, user).map_err(status)? {
            Some(reseal) => {
                self.reseals.push(reseal);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Not while changes are refused (`rest_while`), as an owed wipe.
    fn reseal_owed(&self) -> bool {
        !self.reseals.is_empty() && !self.resting.is_some_and(|resting| resting())
    }

    /// The first re-seal's next step; it is over when done or when a step
    /// fails (the volume's record keeps it owed).
    fn reseal_step(&mut self) -> Option<ResealStep> {
        if self.resting.is_some_and(|resting| resting()) || self.reseals.is_empty() {
            return None;
        }
        let mut reseal = self.reseals.remove(0);
        let user = reseal.user();
        match self.changed().map(|v| v.reseal_step(&mut reseal)) {
            Ok(Ok(false)) => {
                // By turns, if several users' homes are being sealed.
                self.reseals.push(reseal);
                None
            }
            Ok(Ok(true)) => Some(ResealStep::Done { user, files: reseal.files, others: reseal.others }),
            Ok(Err(error)) => Some(ResealStep::Stopped { user, status: status(error) }),
            Err(status) => Some(ResealStep::Stopped { user, status }),
        }
    }

    fn user_key_volume(&mut self) -> Result<[u8; 16], Status> {
        if !self.volume.has_user_keys() {
            return Err(Status::NotSupported);
        }
        Ok(self.volume.superblock().volume_id)
    }
}

impl<D: BlockDevice> DiskStore<D> {
    /// Busy while a scrub or a trim runs.
    fn not_walking(&self) -> Result<(), Status> {
        match self.scrub.is_some() || self.trim.is_some() {
            true => Err(Status::Busy),
            false => Ok(()),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::protocol::{Request, APPEND, LIST, MESSAGE_MAX, READ};
    use crate::{serve, Access};
    use taajfs::format::BLOCK_SIZE;
    use taajfs::{format_volume, MemDevice};

    const BLOCKS: u64 = 256;

    pub(crate) fn fresh() -> DiskStore<MemDevice> {
        let mut device = MemDevice::new(BLOCKS);
        format_volume(&mut device, BLOCKS).unwrap();
        DiskStore::mount(device).unwrap()
    }

    /// fs-small-1: `stat_first`'s one walk says exactly what `stat_all`
    /// then `read` say - of every kind of name, in the live tree and a
    /// clone - and reads a file only whole, only if it fits.
    #[test]
    fn stat_first_is_stat_all_then_a_whole_read() {
        let mut store = fresh();
        store.write("small", 0, b"hello").unwrap();
        store.write("page", 0, &[7u8; 4096]).unwrap();
        store.write("big", 0, &[8u8; 4097]).unwrap();
        store.write("empty", 0, &[]).unwrap();
        store.make_directory("d").unwrap();
        store.write("d/inner", 0, b"in").unwrap();
        store.symlink("link", b"small").unwrap();
        store.write("named", 0, b"two names").unwrap();
        crate::link_node(&mut store, "named", "other").unwrap();
        store.snapshot_take("s").unwrap();
        store.clone_make("s", "c").unwrap();
        let names = [
            "small", "page", "big", "empty", "d", "d/inner", "link", "named", "other", "none", "small/x", "d/none", "", "bad\0name",
            ".clones", ".clones/c", ".clones/c/small", ".clones/c/d/inner", ".clones/none/small",
        ];
        for room in [4096usize, 5, 4, 0] {
            for name in names {
                let mut one = vec![0u8; room];
                let mut two = vec![0u8; room];
                let first = store.stat_first(name, &mut one);
                let then = crate::stat_then_read(&mut store, name, &mut two);
                assert_eq!(first, then, "{name} in {room}");
                assert_eq!(one, two, "{name} in {room}: the same bytes");
                if let Ok((all, Some(n))) = first {
                    assert_eq!(n as u64, all.size, "{name}: whole");
                    let mut read = vec![0u8; n];
                    assert_eq!(store.read(name, 0, &mut read), Ok(n));
                    assert_eq!(&one[..n], &read[..], "{name}: the file's bytes");
                }
            }
        }
        let mut out = [0u8; 4096];
        assert_eq!(store.stat_first("small", &mut out).unwrap().1, Some(5));
        assert_eq!(store.stat_first("page", &mut out).unwrap().1, Some(4096));
        assert_eq!(store.stat_first("big", &mut out).unwrap().1, None, "too big");
        assert_eq!(store.stat_first("empty", &mut out).unwrap().1, None, "nothing to carry");
        assert_eq!(store.stat_first("link", &mut out).unwrap().0.kind, Kind::Symlink, "a link is itself");
        assert_eq!(store.stat_first("link", &mut out).unwrap().1, None);
        assert_eq!(store.stat_first(".clones/c/small", &mut out).unwrap().1, Some(5), "in a clone");
    }

    /// Each entry of `directory` as LIST_IDS lists it: name and file.
    fn listed_ids(store: &mut DiskStore<MemDevice>, directory: &str) -> Vec<(String, u64)> {
        let mut listed = Vec::new();
        store
            .list_identified(directory, 0, &mut |name, _, _, file| {
                listed.push((String::from(name), file));
                true
            })
            .unwrap();
        listed
    }

    /// k264-3: STAT's `file` and LIST_IDS's numbers say which file a name
    /// is - the same for each name of a file with two (J109), whatever
    /// was done to it since; 0 for one with a single name, a directory,
    /// a symbolic link, which their paths number - and both say the
    /// same, so readdir's d_ino is stat's st_ino. From one walk each.
    #[test]
    fn each_name_of_a_file_says_the_same_file() {
        let mut s = fresh();
        s.make_directory("d").unwrap();
        s.write("d/a", 0, b"one").unwrap();
        s.write("lone", 0, b"one name").unwrap();
        s.link("d/a", "b").unwrap();
        s.symlink("l", b"d/a").unwrap();
        let file = |s: &mut DiskStore<MemDevice>, path: &str| s.stat_all(path, false).unwrap().file;
        let a = file(&mut s, "d/a");
        assert_ne!(a, 0, "a file with two names is numbered");
        assert_eq!(file(&mut s, "b"), a, "its other name, the same");
        assert_eq!(s.identity("b"), Some(a), "as `identity` says (locks)");
        assert_eq!((file(&mut s, "lone"), file(&mut s, "d"), file(&mut s, "l")), (0, 0, 0), "one name, a directory, a link");
        assert_eq!(s.stat_all("l", true), Err(Status::Link), "followed by the client");
        // Changed through one name: still the same file, at both.
        s.write("b", 0, b"changed").unwrap();
        s.set_mode("d/a", 0o600).unwrap();
        assert_eq!((file(&mut s, "d/a"), file(&mut s, "b")), (a, a));
        // Listed: the same numbers.
        assert_eq!(listed_ids(&mut s, ""), [(String::from("b"), a), (String::from("d"), 0), (String::from("l"), 0), (String::from("lone"), 0)]);
        assert_eq!(listed_ids(&mut s, "d"), [(String::from("a"), a)]);
        // A second file with two names: another number.
        s.link("lone", "lone2").unwrap();
        let lone = file(&mut s, "lone");
        assert!(lone != 0 && lone != a);
        assert_eq!(file(&mut s, "lone2"), lone);
        // After a remount, the same.
        let mut s = remount(s);
        assert_eq!((file(&mut s, "d/a"), file(&mut s, "b"), file(&mut s, "lone2")), (a, a, lone));
        // STAT's answer carries it (version 3), and LIST with LIST_IDS.
        let mut message = [0u8; crate::protocol::MESSAGE_MAX];
        let mut reply = [0u8; crate::protocol::MESSAGE_MAX];
        let length = crate::protocol::Request::new(crate::protocol::STAT, "b", 0).encode(&mut message).unwrap();
        let n = crate::serve(&mut s, crate::Access::ReadOnly, &message[..length], &mut reply);
        assert_eq!(n, 1 + crate::protocol::STAT_SIZE);
        assert_eq!(crate::protocol::file(&reply[1..n]), a);
        let request = crate::protocol::Request { op: crate::protocol::LIST, name: "", number: 0, data: &[crate::protocol::LIST_IDS] };
        let length = request.encode(&mut message).unwrap();
        let n = crate::serve(&mut s, crate::Access::ReadOnly, &message[..length], &mut reply);
        assert_eq!(reply[1], 0, "LIST_IDS's layout: a 0 byte first");
        let listed: Vec<(&str, u64)> = crate::protocol::entries_identified(&reply[1..n]).map(|(name, _, _, file)| (name, file)).collect();
        assert_eq!(listed, [("b", a), ("d", 0), ("l", 0), ("lone", lone), ("lone2", lone)]);
        // Without it, version 2's layout: no 0 byte, no numbers.
        let length = crate::protocol::Request::new(crate::protocol::LIST, "", 0).encode(&mut message).unwrap();
        let n = crate::serve(&mut s, crate::Access::ReadOnly, &message[..length], &mut reply);
        assert_ne!(reply[1], 0);
        assert_eq!(crate::protocol::entries_identified(&reply[1..n]).map(|(_, _, _, file)| file).collect::<Vec<_>>(), [0; 5]);
        assert_eq!(crate::protocol::entries(&reply[1..n]).count(), 5);
        // Past the end, with LIST_IDS: an empty payload, the end.
        let request = crate::protocol::Request { op: crate::protocol::LIST, name: "", number: 5, data: &[crate::protocol::LIST_IDS] };
        let length = request.encode(&mut message).unwrap();
        assert_eq!(crate::serve(&mut s, crate::Access::ReadOnly, &message[..length], &mut reply), 1);
    }

    /// As if the machine rebooted: only what reached the disk is left.
    fn remount(store: DiskStore<MemDevice>) -> DiskStore<MemDevice> {
        DiskStore::mount(store.into_device()).unwrap()
    }

    #[test]
    fn a_socket_nodes_identity_is_its_volumes_too_and_outlives_a_remount() {
        let made = |source: fn() -> [u8; 16]| {
            let mut store = fresh();
            store.set_volume_id_source(source);
            store.make_socket("s", 0o700).unwrap();
            store
        };
        let mut a = made(|| [1; 16]);
        let mut b = made(|| [2; 16]);
        assert_eq!(a.stamp("s"), b.stamp("s"), "made in commits of the same number");
        let id = a.socket_identity("s").unwrap();
        assert_ne!(Ok(id), b.socket_identity("s"), "another volume's node, at the same path");
        let mut a = remount(a);
        assert_eq!(a.socket_identity("s"), Ok(id));
        a.write("f", 0, b"x").unwrap();
        assert_eq!(a.socket_identity("f"), Err(Status::NotSupported));
        assert_eq!(a.socket_identity("none"), Err(Status::NotFound));
    }

    #[test]
    fn a_socket_node_is_kept_on_the_disk_and_is_no_file() {
        let mut store = fresh();
        store.make_directory("run").unwrap();
        store.make_socket("run/s", 0o640).unwrap();
        assert_eq!(store.make_socket("run/s", 0o640), Err(Status::Exists));
        let mut store = remount(store);
        assert_eq!(store.stat("run/s"), Ok((Kind::Socket, 0)));
        assert_eq!(store.metadata("run/s").map(|meta| meta.mode), Ok(0o640));
        assert_eq!(store.volume.superblock().version, taajfs::format::VERSION_SOCKETS);
        assert_eq!(store.read("run/s", 0, &mut [0u8; 4]), Err(Status::NotSupported));
        assert_eq!(store.write("run/s", 0, b"x"), Err(Status::NotSupported));
        let mut kinds = Vec::new();
        store.list("run", 0, &mut |name, kind, _| {
            kinds.push((String::from(name), kind));
            true
        })
        .unwrap();
        assert_eq!(kinds, [(String::from("s"), Kind::Socket)]);
        store.remove("run/s").unwrap();
        assert_eq!(store.stat("run/s"), Err(Status::NotFound));
    }

    fn contents(store: &mut DiskStore<MemDevice>, name: &str) -> Vec<u8> {
        let mut data = vec![0u8; store.size(name).unwrap() as usize];
        let n = store.read(name, 0, &mut data).unwrap();
        data.truncate(n);
        data
    }

    /// smallfiles-2: the service looks for more requests to share a
    /// commit only while something is held - so only a change makes it
    /// look, and every change still does.
    /// A disk that refused a write is only read for a while: every
    /// change refused, nothing sent to it, and what it holds still given;
    /// then it is changed again.
    #[test]
    fn a_resting_disk_is_read_and_not_changed() {
        use core::sync::atomic::{AtomicBool, Ordering};
        static RESTING: AtomicBool = AtomicBool::new(true);
        let mut s = fresh();
        s.write("kept", 0, b"as it was").unwrap();
        s.make_directory("d").unwrap();
        s.rest_while(|| RESTING.load(Ordering::Relaxed));
        let before = s.volume.device().blocks.clone();
        let refused = [
            s.write("kept", 0, b"x").map(|_| ()),
            s.write("new", 0, b"x").map(|_| ()),
            s.write_whole("kept", b"x").map(|_| ()),
            s.truncate("kept", 0),
            s.remove("kept"),
            s.rename("kept", "other"),
            s.link("kept", "other"),
            s.symlink("other", b"kept"),
            s.make_directory("e"),
            s.touch("kept"),
            s.set_mode("kept", 0o600),
            s.set_owner("kept", 1, 1),
            s.set_times("kept", Some(1), Some(1)),
        ];
        assert!(refused.iter().all(|&answer| answer == Err(Status::DiskError)), "{refused:?}");
        assert_eq!(s.commit_held(), Ok(()), "nothing to commit: the service goes on");
        assert!(s.volume.device().blocks == before, "the disk was written");
        let mut out = [0; 9];
        assert_eq!(s.read("kept", 0, &mut out), Ok(9));
        assert_eq!(&out, b"as it was");
        assert_eq!(s.stat("d").map(|(kind, _)| kind), Ok(Kind::Directory));
        RESTING.store(false, Ordering::Relaxed);
        assert_eq!(s.write("kept", 0, b"changed").map(|_| ()), Ok(()));
        assert_eq!(s.remove("d"), Ok(()));
    }

    #[test]
    fn only_changes_are_held_for_a_commit() {
        let mut s = fresh();
        s.write("f", 0, b"x").unwrap();
        s.hold();
        assert!(!s.holds_changes(), "nothing yet");
        let _ = s.stat("f");
        let mut buffer = [0u8; 4];
        let _ = s.read("f", 0, &mut buffer);
        let _ = s.stat_all("f", true);
        let _ = s.stat("missing");
        assert!(!s.holds_changes(), "reads change nothing");
        assert_eq!(s.remove("missing"), Err(Status::NotFound));
        assert!(!s.holds_changes(), "a refused change changes nothing");
        s.write("g", 0, b"y").unwrap();
        assert!(s.holds_changes(), "a write is held");
        s.commit_held().unwrap();
        assert!(!s.holds_changes(), "committed");
        for change in [0, 1, 2, 3] {
            s.hold();
            match change {
                0 => s.make_directory("d").unwrap(),
                1 => s.rename("g", "h").unwrap(),
                2 => s.truncate("h", 0).unwrap(),
                _ => s.remove("h").unwrap(),
            }
            assert!(s.holds_changes(), "change {change} is held");
            s.commit_held().unwrap();
        }
    }

    /// STAT's four calls, one after another, as STAT made them before
    /// `stat_all` (`Store::stat_all`'s default).
    fn four_calls(store: &mut DiskStore<MemDevice>, path: &str, follow: bool) -> Result<crate::StatAll, Status> {
        let (kind, size) = store.stat(path)?;
        if kind == Kind::Symlink && follow {
            return Err(Status::Link);
        }
        let (stamp, time, meta) = (store.stamp(path)?, store.time(path)?, store.metadata(path)?);
        let file = store.identity(path).unwrap_or(0);
        Ok(crate::StatAll { kind, size, stamp, time, meta, file })
    }

    /// smallfiles-2: DiskStore's STAT from one walk of the path answers
    /// as the four walks did - for every kind of thing, errors too, after
    /// changes and after a remount.
    #[test]
    fn a_stat_in_one_walk_answers_as_four_did() {
        let mut s = fresh();
        // A clock: times that are not 0, so that a directory's (0 in
        // STAT, its contents' time in its metadata) is told apart.
        fn later() -> u64 {
            static NOW: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1_700_000_000_000_000_000);
            NOW.fetch_add(1_000, core::sync::atomic::Ordering::Relaxed)
        }
        s.set_clock(later);
        s.make_directory("d").unwrap();
        s.make_directory("d/e").unwrap();
        s.write("d/f", 0, b"hello").unwrap();
        s.write("empty", APPEND, &[]).unwrap();
        s.write("big", 0, &vec![7; 2 * BLOCK_SIZE + 3]).unwrap();
        s.symlink("link", b"d/f").unwrap();
        s.symlink("dangling", b"nowhere").unwrap();
        s.link("d/f", "d/hard").unwrap();
        let paths = ["", "d", "d/e", "d/f", "d/hard", "empty", "big", "link", "dangling", "missing", "d/missing", "d/f/below", "link/below", "bad//name"];
        let compare = |s: &mut DiskStore<MemDevice>, when: &str| {
            for path in paths {
                for follow in [false, true] {
                    assert_eq!(s.stat_all(path, follow), four_calls(s, path, follow), "{path:?}, follow {follow}, {when}");
                }
            }
        };
        compare(&mut s, "made");
        s.write("d/f", APPEND, b" world").unwrap();
        s.truncate("big", 1).unwrap();
        s.touch("empty").unwrap();
        s.set_mode("d/e", 0o700).unwrap();
        s.set_owner("big", 5, 6).unwrap();
        compare(&mut s, "changed");
        let mut s = remount(s);
        compare(&mut s, "remounted");
        let file = s.stat_all("d/f", true).unwrap();
        assert!(file.time > 0 && file.stamp > 0, "a timed, stamped file: {file:?}");
        assert_eq!((s.stat_all("d", true).unwrap().time, s.metadata("d").unwrap().changed > 0), (0, true), "a directory: time 0 in STAT, though it has times");
        assert_eq!(s.stat_all("d/f", true).map(|all| (all.kind, all.size, all.meta.links)), Ok((Kind::File, 11, 2)));
    }

    /// A disk whose wiped removal of a key file was cut after its
    /// removal and record were committed: a wipe owed (k184-rest-4).
    pub(crate) fn owing_a_wipe() -> MemDevice {
        let mut store = fresh();
        store.write("disk.key", 0, b"k184-rest-4: a key owed a wipe!!").unwrap();
        store.write("keep", 0, b"kept").unwrap();
        let base = store.into_device();
        for allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(allowed) };
            let mut volume = Volume::mount(device).unwrap();
            assert!(volume.delete_wiped("disk.key").is_err(), "no cut left a wipe owed");
            let mut device = volume.into_device();
            device.writes_left = None;
            let probe = MemDevice { blocks: device.blocks.clone(), writes_left: None };
            let mut volume = Volume::mount(probe).unwrap();
            if volume.lookup("disk.key").is_err() {
                return device;
            }
        }
        unreachable!()
    }

    #[test]
    fn an_owed_wipe_that_cannot_begin_says_why_once() {
        let mut device = owing_a_wipe();
        device.writes_left = Some(0);
        let mut store = DiskStore::mount(device).unwrap();
        assert!(store.owed_wipe(), "said, not dropped");
        assert!(matches!(store.owed_wipe_step(16), Some(Err(_))));
        assert!(!store.owed_wipe(), "once: the record waits for the next mount");
    }

    #[test]
    fn an_owed_wipe_is_not_asked_for_while_changes_are_refused() {
        let mut store = DiskStore::mount(owing_a_wipe()).unwrap();
        assert!(store.owed_wipe());
        store.rest_while(|| true);
        assert!(!store.owed_wipe(), "resting: the service would spin on it");
        assert!(store.owed_wipe_step(16).is_none());
        store.rest_while(|| false);
        assert!(store.owed_wipe());
        while store.owed_wipe() {
            if let Some(done) = store.owed_wipe_step(64) {
                assert!(done.unwrap() > 0);
            }
        }
    }

    #[test]
    fn a_mount_finishes_a_key_files_wipe_a_crash_cut_short() {
        const KEY: [u8; 32] = *b"k184-rest-4: a key the fs wipes!";
        let holds = |device: &MemDevice| device.blocks.iter().any(|b| b.windows(KEY.len()).any(|w| w == KEY));
        let mut store = fresh();
        store.write("disk.key", 0, &KEY).unwrap();
        store.write("keep", 0, b"kept").unwrap();
        let base = store.into_device();
        let mut owed = 0;
        for allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(allowed) };
            let mut volume = Volume::mount(device).unwrap();
            let done = volume.delete_wiped("disk.key").is_ok();
            let mut device = volume.into_device();
            device.writes_left = None;
            let cut_with_bytes = holds(&device);
            let mut store = DiskStore::mount(device).unwrap();
            // The service answers while the owed wipe goes on in steps.
            let mut steps = 0;
            loop {
                let mut kept = [0u8; 16];
                let n = store.read("keep", 0, &mut kept).unwrap();
                assert_eq!(&kept[..n], b"kept");
                if !store.owed_wipe() {
                    break;
                }
                steps += 1;
                if let Some(done) = store.owed_wipe_step(16) {
                    done.unwrap();
                }
            }
            assert!(steps == 0 || steps > 2, "{steps} steps: in steps, not at once");
            let gone = store.metadata("disk.key").is_err();
            let device = store.into_device();
            // Done: its record gone, so the next mount owes nothing.
            let device = {
                let again = DiskStore::mount(device).unwrap();
                assert!(!again.owed_wipe(), "after {allowed} writes: owed again");
                again.into_device()
            };
            if gone {
                owed += usize::from(cut_with_bytes);
                assert!(!holds(&device), "removed, so wiped at the mount: after {allowed} writes");
            }
            if done {
                break;
            }
        }
        assert!(owed > 0, "some cut left the removal with its wipe owed");
    }

    #[test]
    fn a_scrub_runs_in_steps_one_at_a_time_and_says_what_it_mended() {
        // No copies: not this store's to scrub.
        let mut store = fresh();
        assert_eq!(store.scrub_start(), Err(Status::NotSupported));
        // With copies, and a directory block damaged on the medium.
        store.write("a", 0, b"one").unwrap();
        store.make_directory("d").unwrap();
        store.write("d/b", 0, b"two").unwrap();
        store.volume.allow_copies().unwrap();
        let mut device = store.into_device();
        let mut volume = taajfs::Volume::mount(device).unwrap();
        let dir = volume.lookup("d").unwrap().inode;
        device = volume.into_device();
        device.blocks[dir as usize][100] ^= 0x40;
        let mut store = DiskStore::mount(device).unwrap();
        store.scrub_start().unwrap();
        assert_eq!(store.scrub_start(), Err(Status::Busy));
        let mut steps = 0;
        let counts = loop {
            steps += 1;
            if let Some(counts) = store.scrub_step(2).unwrap() {
                break counts;
            }
        };
        assert!(steps > 2, "{steps} steps");
        assert_eq!(counts[1..], [1, 0, 0], "{counts:?}");
        // Done: no scrub left to step, and a new one may start.
        assert_eq!(store.scrub_step(2), Err(Status::BadRequest));
        store.scrub_start().unwrap();
        assert_eq!(contents(&mut store, "d/b"), b"two");
    }

    #[test]
    fn a_quota_refused_is_said_as_quota() {
        // (J117: EDQUOT in libc.)
        let mut s = fresh();
        s.write("mine", 0, b"x").unwrap();
        s.set_owner("mine", 1000, 1000).unwrap();
        s.volume.set_quota(1000, 2, 0).unwrap();
        let block = vec![7u8; BLOCK_SIZE];
        assert_eq!(s.write("mine", 0, &block), Ok(BLOCK_SIZE as u64));
        assert_eq!(s.write("mine", BLOCK_SIZE as u64, &block), Err(Status::Quota));
        assert_eq!(s.size("mine"), Ok(BLOCK_SIZE as u64), "nothing written");
        assert_eq!(Status::from_u8(Status::Quota as u8), Status::Quota);
        assert_eq!(Status::Quota.describe(), "over the disk quota");
    }

    #[test]
    fn files_survive_a_remount() {
        let mut s = fresh();
        assert_eq!(s.write("notes", 0, b"hello\n"), Ok(6));
        assert_eq!(s.write("notes", APPEND, b"world\n"), Ok(12));
        assert_eq!(s.write("big", 0, &vec![7; 3 * BLOCK_SIZE + 5]), Ok(3 * BLOCK_SIZE as u64 + 5));
        let mut s = remount(s);
        assert_eq!(contents(&mut s, "notes"), b"hello\nworld\n");
        assert_eq!(contents(&mut s, "big"), vec![7; 3 * BLOCK_SIZE + 5]);
        assert_eq!(s.size("notes"), Ok(12));
    }

    #[test]
    fn the_protocol_works_over_a_disk() {
        // The same requests the shell sends, through serve.
        let mut s = fresh();
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let mut call = |s: &mut DiskStore<MemDevice>, request: Request| {
            let n = request.encode(&mut message).unwrap();
            let length = serve(s, Access::ReadWrite, &message[..n], &mut reply);
            (Status::from_u8(reply[0]), reply[1..length].to_vec())
        };
        for name in ["zebra", "apple", "mango"] {
            assert_eq!(call(&mut s, Request { op: protocol::WRITE, name, number: 0, data: name.as_bytes() }).0, Status::Ok);
        }
        let (status, payload) = call(&mut s, Request::new(LIST, "", 0));
        let names: Vec<&str> = protocol::entries(&payload).map(|(n, _, _)| n).collect();
        assert_eq!((status, names), (Status::Ok, vec!["apple", "mango", "zebra"]), "name order, not creation order");
        let (_, payload) = call(&mut s, Request::new(LIST, "", 2));
        assert_eq!(protocol::entries(&payload).count(), 1, "paging from an index");
        assert_eq!(call(&mut s, Request::new(READ, "mango", 2)), (Status::Ok, b"ngo".to_vec()));
        assert_eq!(call(&mut s, Request::new(READ, "kiwi", 0)).0, Status::NotFound);
    }

    #[test]
    fn writes_past_the_end_and_truncate() {
        let mut s = fresh();
        assert_eq!(s.write("gap", 5, b"x"), Ok(6), "a new file with a gap");
        assert_eq!(contents(&mut s, "gap"), b"\0\0\0\0\0x");
        s.write("gap", 8, b"yz").unwrap();
        assert_eq!(contents(&mut s, "gap"), b"\0\0\0\0\0x\0\0yz");
        s.truncate("gap", 6).unwrap();
        assert_eq!(contents(&mut s, "gap"), b"\0\0\0\0\0x");
        s.truncate("gap", 0).unwrap();
        assert_eq!(s.size("gap"), Ok(0));
        s.truncate("new", 3).unwrap();
        assert_eq!(contents(&mut remount(s), "new"), b"\0\0\0");
    }

    /// A file grown by truncate is sparse (selfbuild-5): ftruncate - std's
    /// `File::set_len` - on TheTaaJ makes holes, not blocks of zeros, so
    /// tfstool's mkfs on TheTaaJ makes a 128 MiB run disk without taking
    /// 128 MiB, as on the host. Here an image as big as the whole volume
    /// (the most a file may be on version 8 and later: `max_file_size`,
    /// holes or not - one block more is TooBig), then one block written in
    /// its middle, as tfstool writes.
    #[test]
    fn a_file_grown_by_truncate_takes_no_blocks_for_its_zeros() {
        const BLOCK_SIZE: usize = taajfs::format::BLOCK_SIZE;
        let mut s = fresh();
        let free = s.free_blocks();
        let image = BLOCKS * BLOCK_SIZE as u64;
        assert_eq!(s.truncate("too.img", image + 1), Err(Status::TooBig));
        s.truncate("disk.img", image).unwrap();
        assert_eq!(s.size("disk.img"), Ok(image));
        let made = free - s.free_blocks();
        assert!(made < 8, "a grown file of {BLOCKS} blocks took {made} of the {free} free");
        let block = [0x5Au8; BLOCK_SIZE];
        let middle = image / 2;
        s.write("disk.img", middle, &block).unwrap();
        let written = free - s.free_blocks();
        assert!(written < made + 4, "one block written took {} blocks", written - made);
        let mut s = remount(s);
        assert_eq!(s.size("disk.img"), Ok(image));
        let mut out = vec![0xFFu8; 3 * BLOCK_SIZE];
        assert_eq!(s.read("disk.img", middle - BLOCK_SIZE as u64, &mut out), Ok(3 * BLOCK_SIZE));
        assert!(out[..BLOCK_SIZE].iter().all(|&b| b == 0), "the hole before reads as zeros");
        assert_eq!(&out[BLOCK_SIZE..2 * BLOCK_SIZE], &block[..]);
        assert!(out[2 * BLOCK_SIZE..].iter().all(|&b| b == 0), "the hole after reads as zeros");
    }

    /// fs-meta-1: on a full volume, a removal held (as the intent log
    /// lets the request loop hold one) and then a write into the room it
    /// leaves: the held changes committed and the write tried again -
    /// never ENOSPC for room the commit gives back. Holding goes on after.
    #[test]
    fn a_write_after_a_held_removal_on_a_full_volume_is_not_refused() {
        let mut s = fresh();
        let piece = vec![0xA5u8; 64 << 10];
        let mut size = 0u64;
        while s.write("a", APPEND, &piece).is_ok() {
            size += piece.len() as u64;
        }
        assert!(size > 4 * piece.len() as u64, "{size}");
        assert_eq!(s.write("x", 0, &piece), Err(Status::Full), "full");
        s.hold();
        s.write("small", 0, b"held too").unwrap();
        s.remove("a").unwrap();
        let wanted = vec![0x3Cu8; (size / 2) as usize];
        let generation = s.committed_generation();
        assert_eq!(s.write("b", 0, &wanted), Ok(wanted.len() as u64), "written into what the removal gives back");
        assert_ne!(s.committed_generation(), generation, "by committing what was held first");
        s.write("after", 0, b"still held").unwrap();
        assert!(s.volume.has_held_changes(), "a change after it is held again");
        s.commit_held().unwrap();
        let mut s = remount(s);
        assert_eq!(s.stat("a"), Err(Status::NotFound));
        let mut out = vec![0u8; wanted.len()];
        assert_eq!(s.read("b", 0, &mut out), Ok(wanted.len()));
        assert_eq!(out, wanted);
        let mut small = [0u8; 8];
        assert_eq!(s.read("small", 0, &mut small), Ok(8));
        assert_eq!(&small, b"held too");
        // Too big even with everything committed: Full, as ever - what
        // was held committed by the try, and holding going on.
        s.hold();
        s.write("held", 0, b"kept").unwrap();
        let generation = s.committed_generation();
        assert_eq!(s.write("huge", 0, &vec![1u8; size as usize]), Err(Status::Full));
        assert_ne!(s.committed_generation(), generation, "the held change committed for the try");
        assert!(!s.holds_changes(), "nothing left held");
        s.write("later", 0, b"held").unwrap();
        assert!(s.holds_changes(), "holding goes on");
        s.commit_held().unwrap();
        let mut s = remount(s);
        assert_eq!(whole(&mut s, "held"), Some(b"kept".to_vec()));
        assert_eq!(s.stat("huge"), Err(Status::NotFound), "the refused write made nothing");
    }

    #[test]
    fn refusals_change_nothing() {
        let mut s = fresh();
        s.write("keep", 0, b"safe").unwrap();
        let free = s.free_blocks();
        assert_eq!(s.write(&"n".repeat(27), 0, b"x").map(|_| ()), Ok(()), "27 bytes fit a slot");
        assert_eq!(s.write(&"m".repeat(64), 0, b"x").map(|_| ()), Ok(()), "64 fit two");
        assert_eq!(s.write(&"l".repeat(255), 0, b"x").map(|_| ()), Ok(()), "255 fit five (version 17)");
        assert_eq!(s.write(&"n".repeat(256), 0, b"x"), Err(Status::BadName), "256 do not");
        assert_eq!(s.write("a/b", 0, b"x"), Err(Status::NotFound), "no directory a");
        assert_eq!(s.write("keep/b", 0, b"x"), Err(Status::NotDirectory));
        assert_eq!(s.write("a/..", 0, b"x"), Err(Status::BadName));
        let most = s.volume.max_file_size() as usize;
        assert_eq!(s.write("big", 0, &vec![0; most + 1]), Err(Status::TooBig));
        assert_eq!(s.write("big", u64::from(u32::MAX) + 1, b"x"), Err(Status::TooBig));
        // A disk of 256 blocks cannot hold a megabyte: full, and the
        // half-written file is not there.
        assert_eq!(s.write("huge", 0, &vec![1; 1 << 20]), Err(Status::Full));
        assert_eq!(s.size("huge"), Err(Status::NotFound));
        assert_eq!(s.remove("nothing"), Err(Status::NotFound));
        s.remove(&"n".repeat(27)).unwrap();
        s.remove(&"m".repeat(64)).unwrap();
        s.remove(&"l".repeat(255)).unwrap();
        assert_eq!(s.free_blocks(), free, "every block of the refused writes came back");
        assert_eq!(contents(&mut remount(s), "keep"), b"safe");
    }

    /// Fills the volume with 4 KiB pieces of `name` until one is refused.
    fn fill(s: &mut DiskStore<MemDevice>, name: &str) {
        let mut at = s.size(name).unwrap_or(0);
        while s.write(name, at, &[9; 4096]).is_ok() {
            at += 4096;
        }
    }

    /// truncate on a full disk (batch1-watch-fix, MaK's find: libc's
    /// truncate rewrote the file and a full disk left it empty). What
    /// libc now asks - one TRUNCATE - cuts a file short on a full volume
    /// with its first bytes kept; a growth that does not fit is refused
    /// with the file as it was, and one that fits (holes) keeps them.
    #[test]
    fn a_truncate_on_a_full_disk_never_loses_what_it_keeps() {
        let mut s = fresh();
        let data: Vec<u8> = (0..40_000u32).map(|n| (n * 7 + n / 251) as u8).collect();
        s.write("keep", 0, &data).unwrap();
        fill(&mut s, "filler");
        assert_eq!(s.write("more", 0, &[1; 4096]), Err(Status::Full), "full");
        s.truncate("keep", 10_000).unwrap();
        assert_eq!(contents(&mut s, "keep"), &data[..10_000], "cut short, its first bytes kept");
        fill(&mut s, "filler");
        let grown = s.truncate("keep", 200 << 10);
        match grown {
            Err(status) => {
                assert_eq!(status, Status::Full, "a growth refused for room");
                assert_eq!(contents(&mut s, "keep"), &data[..10_000], "refused: as it was");
            }
            Ok(()) => {
                let got = contents(&mut s, "keep");
                assert_eq!((got.len(), &got[..10_000]), (200 << 10, &data[..10_000]), "grown with holes: kept");
                assert!(got[10_000..].iter().all(|&b| b == 0));
                s.truncate("keep", 10_000).unwrap();
            }
        }
        // To nothing, and the bytes back after a remount.
        s.truncate("keep", 3).unwrap();
        let mut s = remount(s);
        assert_eq!(contents(&mut s, "keep"), &data[..3]);
    }

    #[test]
    fn a_rename_replaces_a_file_on_a_disk() {
        let mut s = fresh();
        s.write("new", 0, b"the new one").unwrap();
        s.write("old", 0, &[7; 9000]).unwrap();
        let free = s.free_blocks();
        s.rename("new", "old").unwrap();
        assert_eq!(contents(&mut s, "old"), b"the new one");
        assert_eq!(s.stat("new"), Err(Status::NotFound));
        assert_eq!(s.free_blocks(), free + 4, "the old file's three blocks and its inode are free");
        assert_eq!(contents(&mut remount(s), "old"), b"the new one");
    }

    fn at_1700000000() -> u64 {
        1_700_000_000_000_000_000
    }

    #[test]
    fn a_disk_says_when_a_file_changed() {
        let mut s = fresh();
        s.set_clock(at_1700000000);
        s.write("f", 0, b"x").unwrap();
        assert_eq!(s.time("f"), Ok(1_700_000_000_000_000_000));
        s.write("g", 0, b"y").unwrap();
        assert_eq!(s.time("g"), Ok(1_700_000_000_000_000_001), "the same clock: a nanosecond on");
        assert_eq!(s.time(""), Ok(0), "a directory has none");
    }

    #[test]
    fn renaming_on_a_disk() {
        let mut s = fresh();
        s.make_directory("docs").unwrap();
        s.make_directory("docs/notes").unwrap();
        s.write("docs/notes/today", 0, b"deep").unwrap();
        s.write("docs/stay", 0, b"s").unwrap();
        s.write("top", 0, b"t").unwrap();
        let free = s.free_blocks();
        let call = |s: &mut DiskStore<MemDevice>, access: Access, from: &str, to: &str| {
            let mut message = [0u8; MESSAGE_MAX];
            let mut reply = [0u8; MESSAGE_MAX];
            let request = Request { op: protocol::RENAME, name: from, number: 0, data: to.as_bytes() };
            let n = request.encode(&mut message).unwrap();
            assert_eq!(serve(s, access, &message[..n], &mut reply), 1, "a status and nothing more");
            Status::from_u8(reply[0])
        };
        let rw = Access::ReadWrite;
        assert_eq!(call(&mut s, Access::ReadOnly, "top", "bottom"), Status::ReadOnly);
        assert_eq!(call(&mut s, rw, "top", "bottom"), Status::Ok);
        assert_eq!(call(&mut s, rw, "bottom", "docs/notes/bottom"), Status::Ok);
        assert_eq!(call(&mut s, rw, "docs/notes", "notes"), Status::Ok);
        assert_eq!(call(&mut s, rw, "notes", "docs"), Status::NotEmpty);
        assert_eq!(call(&mut s, rw, "notes", "docs/stay"), Status::NotDirectory);
        assert_eq!(call(&mut s, rw, "docs/stay", "notes"), Status::IsDirectory);
        assert_eq!(call(&mut s, rw, "notes", "notes/inside"), Status::IntoItself);
        assert_eq!(call(&mut s, rw, "nothing", "x"), Status::NotFound);
        assert_eq!(call(&mut s, rw, "notes", "nowhere/x"), Status::NotFound);
        assert_eq!(call(&mut s, rw, "docs", "notes/today/x"), Status::NotDirectory);
        assert_eq!(call(&mut s, rw, "notes", "a/../b"), Status::BadName);
        assert_eq!(call(&mut s, rw, "notes", &"n".repeat(256)), Status::NameTooLong, "too long for TaajFS");
        assert_eq!(call(&mut s, rw, "notes", &"a-name-of-forty-bytes-for-the-notes-dir."), Status::Ok);
        assert_eq!(call(&mut s, rw, "a-name-of-forty-bytes-for-the-notes-dir.", "notes"), Status::Ok);
        assert_eq!(call(&mut s, rw, "notes", ""), Status::BadName);
        assert_eq!(s.free_blocks(), free, "a move keeps no blocks, and a refused one takes none");

        let mut s = remount(s);
        assert_eq!(contents(&mut s, "notes/today"), b"deep");
        assert_eq!(contents(&mut s, "notes/bottom"), b"t");
        assert_eq!(s.stat("top"), Err(Status::NotFound));
        assert_eq!(s.stat("docs/notes"), Err(Status::NotFound));
        assert_eq!(s.stat("docs"), Ok((Kind::Directory, 0)));
    }

    #[test]
    fn directories_on_a_disk() {
        let mut s = fresh();
        // The first change raises the volume to 22 (j115-3), whose last
        // commit's record keeps a block: counted from after it.
        assert_eq!(s.make_directory("first"), Ok(()));
        assert_eq!(s.remove("first"), Ok(()));
        let free = s.free_blocks();
        assert_eq!(s.make_directory("docs"), Ok(()));
        assert_eq!(s.make_directory("docs/notes"), Ok(()));
        assert_eq!(s.write("docs/notes/today", 0, b"deep"), Ok(4));
        assert_eq!(s.write("docs/notes/today", APPEND, b"er"), Ok(6));
        assert_eq!(s.truncate("docs/plan", 3), Ok(()));
        assert_eq!(s.write("top", 0, b"t"), Ok(1));

        let mut s = remount(s);
        let call = |s: &mut DiskStore<MemDevice>, request: Request| {
            let mut message = [0u8; MESSAGE_MAX];
            let mut reply = [0u8; MESSAGE_MAX];
            let n = request.encode(&mut message).unwrap();
            let length = serve(s, Access::ReadWrite, &message[..n], &mut reply);
            (Status::from_u8(reply[0]), reply[1..length].to_vec())
        };
        let listing = |payload: &[u8]| -> Vec<(String, Kind, u64)> {
            protocol::entries(payload).map(|(n, k, s)| (n.to_string(), k, s)).collect()
        };
        let (status, payload) = call(&mut s, Request::new(LIST, "", 0));
        assert_eq!(status, Status::Ok);
        assert_eq!(listing(&payload), [("docs".to_string(), Kind::Directory, 0), ("top".to_string(), Kind::File, 1)]);
        let (_, payload) = call(&mut s, Request::new(LIST, "/docs/", 0));
        assert_eq!(listing(&payload), [("notes".to_string(), Kind::Directory, 0), ("plan".to_string(), Kind::File, 3)]);
        assert_eq!(call(&mut s, Request::new(LIST, "top", 0)).0, Status::NotDirectory);
        assert_eq!(call(&mut s, Request::new(LIST, "nowhere", 0)).0, Status::NotFound);
        assert_eq!(call(&mut s, Request::new(READ, "docs/notes/today", 0)), (Status::Ok, b"deeper".to_vec()));
        assert_eq!(protocol::stat(&call(&mut s, Request::new(protocol::STAT, "docs", 0)).1), Some((Kind::Directory, 0)));
        assert_eq!(protocol::stat(&call(&mut s, Request::new(protocol::STAT, "", 0)).1), Some((Kind::Directory, 0)));
        assert_eq!(call(&mut s, Request::new(protocol::MKDIR, "docs", 0)).0, Status::Exists);
        assert_eq!(call(&mut s, Request::new(READ, "docs", 0)).0, Status::IsDirectory);
        assert_eq!(call(&mut s, Request::new(protocol::TRUNCATE, "docs", 0)).0, Status::IsDirectory);
        assert_eq!(call(&mut s, Request { op: protocol::WRITE, name: "docs", number: 0, data: b"x" }).0, Status::IsDirectory);
        assert_eq!(call(&mut s, Request::new(protocol::REMOVE, "docs", 0)).0, Status::NotEmpty);

        for path in ["docs/notes/today", "docs/notes", "docs/plan", "docs", "top"] {
            assert_eq!(s.remove(path), Ok(()), "{path}");
        }
        assert_eq!(s.free_blocks(), free, "every block came back");
        assert_eq!(remount(s).free_blocks(), free);
    }

    #[test]
    fn a_power_cut_during_any_request_leaves_old_or_new() {
        // The copy-on-write promise, through the protocol's operations:
        // cut the power after every possible number of writes.
        let mut base = fresh();
        base.write("log", 0, b"one\n").unwrap();
        let base = base.into_device();
        for allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(allowed) };
            let mut s = DiskStore::mount(device).unwrap();
            let done = s.write("log", APPEND, b"two\n").is_ok() && s.truncate("log", 4).is_ok();
            let mut device = s.into_device();
            device.writes_left = None;
            let mut s = DiskStore::mount(device).expect("always mountable");
            let log = contents(&mut s, "log");
            assert!(
                log == b"one\n" || log == b"one\ntwo\n",
                "after {allowed} writes: {:?}",
                String::from_utf8_lossy(&log)
            );
            if done {
                assert_eq!(log, b"one\n", "both requests done: appended, then cut back");
                break;
            }
        }
    }

    #[test]
    fn requests_answered_while_holding_reach_the_disk_in_one_commit() {
        // What the request loop does with the requests already waiting
        // (J71): each served on the tree the one before it left, none on
        // the disk until commit_held, then all of them at once.
        let mut s = fresh();
        s.write("log", 0, b"one\n").unwrap();
        let before = s.stamp("log").unwrap();
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let mut call = |s: &mut DiskStore<MemDevice>, request: Request| {
            let n = request.encode(&mut message).unwrap();
            let length = serve(s, Access::ReadWrite, &message[..n], &mut reply);
            (Status::from_u8(reply[0]), reply[1..length].to_vec())
        };
        s.hold();
        assert_eq!(call(&mut s, Request { op: protocol::WRITE, name: "log", number: APPEND, data: b"two\n" }).0, Status::Ok);
        assert_eq!(call(&mut s, Request { op: protocol::WRITE, name: "new", number: 0, data: b"made" }).0, Status::Ok);
        assert_eq!(call(&mut s, Request::new(READ, "log", 0)), (Status::Ok, b"one\ntwo\n".to_vec()), "it reads what the one before wrote");
        assert_eq!(call(&mut s, Request::new(READ, "kiwi", 0)).0, Status::NotFound, "a refusal changes nothing");
        assert_eq!(call(&mut s, Request::new(protocol::REMOVE, "new", 0)).0, Status::Ok);
        s.commit_held().unwrap();
        // One commit: one stamp more, whatever it carried.
        assert_eq!(s.stamp("log").unwrap(), before + 1);
        let mut s = remount(s);
        assert_eq!(contents(&mut s, "log"), b"one\ntwo\n");
        assert_eq!(s.stat("new"), Err(Status::NotFound));
    }

    #[test]
    fn a_held_commit_that_fails_is_a_disk_error_and_changes_nothing() {
        // The power goes after every possible number of writes: while
        // the held request writes, or at the commit. A request that
        // succeeded, in a commit that did not, leaves nothing on the
        // disk, and the store reads as the disk is at once.
        let mut base = fresh();
        base.write("log", 0, b"one\n").unwrap();
        let base = base.into_device();
        let mut commit_failed = 0;
        for allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(allowed) };
            let mut s = DiskStore::mount(device).unwrap();
            s.hold();
            let written = s.write("log", APPEND, b"two\n").is_ok();
            let committed = s.commit_held();
            if written && committed.is_ok() {
                let mut s = remount(s);
                assert_eq!(contents(&mut s, "log"), b"one\ntwo\n");
                break;
            }
            if written {
                assert_eq!(committed, Err(Status::DiskError));
                commit_failed += 1;
            }
            assert_eq!(contents(&mut s, "log"), b"one\n", "after {allowed} writes");
            let mut device = s.into_device();
            device.writes_left = None;
            let mut s = DiskStore::mount(device).unwrap();
            assert_eq!(contents(&mut s, "log"), b"one\n", "after {allowed} writes, mounted again");
        }
        assert!(commit_failed > 0, "no cut came at the commit");
    }

    // ---- a big write in groups (cp-big-1) ---------------------------------------

    /// A big file's pieces, as `write_through_memory` sends them: each a
    /// request, WRITES_IN_FLIGHT of them waiting together, so served in
    /// one group with the store holding (the request loop's J71 groups).
    /// Smaller pieces than its megabytes, the same shape: several blocks
    /// and a part of one each.
    const PIECE: usize = 3 * BLOCK_SIZE + 100;
    const PIECES: usize = 16;
    const IN_FLIGHT: usize = 8;

    fn piece_bytes() -> Vec<u8> {
        (0..PIECE * PIECES).map(|i| (i * 7 + i / BLOCK_SIZE) as u8).collect()
    }

    /// The pieces written in groups of IN_FLIGHT, each group committed
    /// once; how many groups were committed before something failed.
    fn write_in_groups(s: &mut DiskStore<MemDevice>, data: &[u8]) -> usize {
        for (group, pieces) in data.chunks(PIECE * IN_FLIGHT).enumerate() {
            s.hold();
            for (n, piece) in pieces.chunks(PIECE).enumerate() {
                let offset = (group * IN_FLIGHT + n) * PIECE;
                if s.write("copy", offset as u64, piece).is_err() {
                    return group;
                }
            }
            if s.commit_held().is_err() {
                return group;
            }
        }
        data.len().div_ceil(PIECE * IN_FLIGHT)
    }

    #[test]
    fn a_big_write_sent_in_groups_is_a_commit_a_group_and_the_same_bytes() {
        let data = piece_bytes();
        // One at a time, as before: a commit a piece.
        let mut s = fresh();
        s.write("copy", 0, &[]).unwrap();
        let before = s.stamp("copy").unwrap();
        for (n, piece) in data.chunks(PIECE).enumerate() {
            s.write("copy", (n * PIECE) as u64, piece).unwrap();
        }
        assert_eq!(s.stamp("copy").unwrap() - before, PIECES as u64);
        // In groups: a commit a group.
        let mut s = fresh();
        s.write("copy", 0, &[]).unwrap();
        let before = s.stamp("copy").unwrap();
        assert_eq!(write_in_groups(&mut s, &data), PIECES / IN_FLIGHT);
        assert_eq!(s.stamp("copy").unwrap() - before, (PIECES / IN_FLIGHT) as u64);
        let mut s = remount(s);
        assert_eq!(contents(&mut s, "copy"), data, "byte for byte");
    }

    #[test]
    fn a_power_cut_in_a_big_grouped_write_leaves_a_group_boundary() {
        // The old file, shorter, then the new bytes over it in groups;
        // the power cut after every possible number of writes. What the
        // disk holds is the old file or the file after a whole group -
        // what had been answered - never part of a group, or a block
        // half one and half the other.
        let data = piece_bytes();
        let old: Vec<u8> = vec![0xee; BLOCK_SIZE + 10];
        let mut base = fresh();
        base.write("copy", 0, &old).unwrap();
        let base = base.into_device();
        let after = |groups: usize| {
            let mut file = old.clone();
            let end = (groups * IN_FLIGHT * PIECE).min(data.len());
            if file.len() < end {
                file.resize(end, 0);
            }
            file[..end].copy_from_slice(&data[..end]);
            file
        };
        let mut seen = [false; PIECES / IN_FLIGHT + 1];
        for allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(allowed) };
            let mut s = DiskStore::mount(device).unwrap();
            let committed = write_in_groups(&mut s, &data);
            let mut device = s.into_device();
            device.writes_left = None;
            let mut s = DiskStore::mount(device).expect("always mountable");
            let file = contents(&mut s, "copy");
            let groups = (0..=PIECES / IN_FLIGHT).find(|&g| file == after(g));
            let Some(groups) = groups else { panic!("after {allowed} writes: not the old file nor a group's end") };
            assert!(groups >= committed, "after {allowed} writes: a committed group lost");
            seen[groups] = true;
            if committed == PIECES / IN_FLIGHT {
                assert_eq!(file, data);
                break;
            }
        }
        assert!(seen.iter().all(|&s| s), "a cut came before, between and after the groups: {seen:?}");
    }

    // ---- READ_INTO_AT (cp-big-2) ------------------------------------------------

    /// A READ_INTO_AT of `name` from `offset` into `into` at `start`, for
    /// `length` (the place as raw `place` bytes if given): the status and
    /// how many.
    fn into_at(s: &mut DiskStore<MemDevice>, name: &str, offset: u64, into: &mut [u8], place: &[u8]) -> (Status, Option<u64>) {
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request { op: protocol::READ_INTO_AT, name, number: offset, data: place }.encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        let length = crate::serve_into(s, &message[..n], into, &mut reply).expect("a READ_INTO_AT");
        (Status::from_u8(reply[0]), (length == 9).then(|| u64::from_le_bytes(reply[1..9].try_into().unwrap())))
    }

    fn place(start: u64, length: u64) -> Vec<u8> {
        [start.to_le_bytes(), length.to_le_bytes()].concat()
    }

    #[test]
    fn a_big_read_through_a_window_crosses_blocks_and_stops_at_the_end() {
        let mut s = fresh();
        let data: Vec<u8> = (0..3 * BLOCK_SIZE + 100).map(|i| (i * 13 + i / BLOCK_SIZE) as u8).collect();
        s.write("big", 0, &data).unwrap();
        // Windows that start and end inside blocks, placed 7 bytes into
        // the object: the file's bytes in order, each window where the
        // request put it, nothing outside it touched.
        let window = BLOCK_SIZE + 10;
        let mut into = vec![0xaau8; 7 + window + 3];
        let mut read = Vec::new();
        let mut offset = 0u64;
        loop {
            let (status, got) = into_at(&mut s, "big", offset, &mut into, &place(7, window as u64));
            assert_eq!(status, Status::Ok);
            let got = got.unwrap() as usize;
            assert!(into[..7].iter().chain(&into[7 + window..]).all(|&b| b == 0xaa), "outside the place");
            read.extend_from_slice(&into[7..7 + got]);
            offset += got as u64;
            if got < window {
                break;
            }
        }
        assert_eq!(read, data, "byte for byte");
        // At the end: what is left, then nothing; past it, nothing.
        let mut into = vec![0u8; 100];
        assert_eq!(into_at(&mut s, "big", data.len() as u64 - 5, &mut into, &place(0, 100)), (Status::Ok, Some(5)));
        assert_eq!(&into[..5], &data[data.len() - 5..]);
        assert_eq!(into_at(&mut s, "big", data.len() as u64, &mut into, &place(0, 100)), (Status::Ok, Some(0)));
        assert_eq!(into_at(&mut s, "big", data.len() as u64 + 1000, &mut into, &place(0, 100)), (Status::Ok, Some(0)));
    }

    #[test]
    fn a_window_read_of_a_sparse_or_short_file_and_a_bad_place() {
        let mut s = fresh();
        // Sparse: a hole of two blocks, then ten bytes. The hole reads
        // as zeros, over a window that held something else.
        s.write("sparse", 2 * BLOCK_SIZE as u64, b"0123456789").unwrap();
        let mut into = vec![0xaau8; 3 * BLOCK_SIZE];
        assert_eq!(into_at(&mut s, "sparse", 0, &mut into, &place(0, 3 * BLOCK_SIZE as u64)), (Status::Ok, Some(2 * BLOCK_SIZE as u64 + 10)));
        assert!(into[..2 * BLOCK_SIZE].iter().all(|&b| b == 0), "the hole is zeros");
        assert_eq!(&into[2 * BLOCK_SIZE..2 * BLOCK_SIZE + 10], b"0123456789");
        // Short: ten bytes in a big window, the rest of it untouched.
        s.write("short", 0, b"ten bytes!").unwrap();
        let mut into = vec![0xaau8; 1000];
        assert_eq!(into_at(&mut s, "short", 0, &mut into, &place(0, 1000)), (Status::Ok, Some(10)));
        assert_eq!(&into[..10], b"ten bytes!");
        assert!(into[10..].iter().all(|&b| b == 0xaa));
        // Not there, a directory: said so.
        assert_eq!(into_at(&mut s, "nothing", 0, &mut into, &place(0, 10)), (Status::NotFound, None));
        s.make_directory("d").unwrap();
        assert_eq!(into_at(&mut s, "d", 0, &mut into, &place(0, 10)).0, Status::IsDirectory);
        // A place past the object, one longer than READ_INTO_MAX, or not
        // a place at all: refused, the object untouched.
        let before = into.clone();
        assert_eq!(into_at(&mut s, "short", 0, &mut into, &place(995, 10)), (Status::BadRequest, None));
        assert_eq!(into_at(&mut s, "short", 0, &mut into, &place(u64::MAX, 2)), (Status::BadRequest, None));
        let mut huge = vec![0u8; protocol::READ_INTO_MAX + 1];
        assert_eq!(into_at(&mut s, "short", 0, &mut huge, &place(0, protocol::READ_INTO_MAX as u64 + 1)), (Status::BadRequest, None));
        assert_eq!(into_at(&mut s, "short", 0, &mut into, &[0u8; 8]), (Status::BadRequest, None));
        assert_eq!(into, before);
        // Without its memory object, on the ordinary path: refused.
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request { op: protocol::READ_INTO_AT, name: "short", number: 0, data: &place(0, 10) }.encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        serve(&mut s, Access::ReadWrite, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::BadRequest);
    }

    // ---- WRITE_WHOLE (write-whole-1) ------------------------------------------

    #[test]
    fn a_whole_write_is_one_commit_and_refused_as_a_write() {
        let mut device = taajfs::CachingDisk::new(vec![[0u8; BLOCK_SIZE]; 512], None);
        format_volume(&mut device, 512).unwrap();
        let mut s = DiskStore::mount(device).unwrap();
        s.make_directory("docs").unwrap();
        s.write("old", 0, b"what was here before, longer").unwrap();
        let whole = |s: &mut DiskStore<taajfs::CachingDisk>, access: crate::Access, name: &str, data: &[u8]| {
            let mut message = [0u8; protocol::MESSAGE_MAX];
            let n = Request { op: protocol::WRITE_WHOLE, name, number: 0, data }.encode(&mut message).unwrap();
            let mut reply = [0u8; protocol::MESSAGE_MAX];
            let length = serve(s, access, &message[..n], &mut reply);
            (Status::from_u8(reply[0]), protocol::number(&reply[1..length]))
        };
        let rw = crate::Access::ReadWrite;
        let contents = |s: &mut DiskStore<taajfs::CachingDisk>, name: &str| {
            let mut data = vec![0u8; s.size(name).unwrap() as usize];
            let n = s.read(name, 0, &mut data).unwrap();
            data.truncate(n);
            data
        };
        // One commit, two flushes - TRUNCATE and WRITE were two and four.
        // (Version 22, j115-3: one - the superblock goes with its tree.)
        let flushes = s.volume.device().flushes;
        assert_eq!(whole(&mut s, rw, "old", b"new"), (Status::Ok, Some(3)));
        assert_eq!(s.volume.device().flushes - flushes, 1);
        assert_eq!(contents(&mut s, "old"), b"new", "the old contents gone, not kept past the new end");
        let flushes = s.volume.device().flushes;
        assert_eq!(whole(&mut s, rw, "made", b"made whole"), (Status::Ok, Some(10)));
        assert_eq!(s.volume.device().flushes - flushes, 1);
        assert_eq!(contents(&mut s, "made"), b"made whole");
        assert_eq!(whole(&mut s, rw, "empty", b""), (Status::Ok, Some(0)));
        assert_eq!(s.size("empty"), Ok(0));
        // Its owner and mode kept, as a write's.
        s.set_mode("made", 0o600).unwrap();
        whole(&mut s, rw, "made", b"again");
        assert_eq!(s.metadata("made").unwrap().mode, 0o600);
        // Refused as WRITE is.
        assert_eq!(whole(&mut s, crate::Access::ReadOnly, "ro", b"x").0, Status::ReadOnly);
        assert_eq!(whole(&mut s, rw, "docs", b"x").0, Status::IsDirectory);
        assert_eq!(whole(&mut s, rw, &"n".repeat(256), b"x").0, Status::NameTooLong, "as WRITE: longnames-stores-1's status");
        assert_eq!(whole(&mut s, rw, "nowhere/x", b"x").0, Status::NotFound);
        s.volume.set_quota(0, 1, 0).unwrap();
        assert_eq!(whole(&mut s, rw, "quota", &[1; 5000]).0, Status::Quota);
        s.volume.set_quota(0, 0, 0).unwrap();
        assert_eq!(s.size("ro"), Err(Status::NotFound));
        // A service from before: the request unknown, BadRequest - what
        // makes the client fall back to TRUNCATE and WRITE.
        let mut message = [0u8; protocol::MESSAGE_MAX];
        let n = Request { op: protocol::LONG + 120, name: "made", number: 0, data: b"x" }.encode(&mut message).unwrap();
        let mut reply = [0u8; protocol::MESSAGE_MAX];
        serve(&mut s, rw, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::BadRequest);
        // Other stores: a TRUNCATE and a WRITE, the same answer.
        let mut ram = crate::ram::RamStore::new();
        assert_eq!(whole(&mut DiskStore::mount(s.into_device()).unwrap(), rw, "x", b"1").0, Status::Ok);
        let mut message = [0u8; protocol::MESSAGE_MAX];
        let n = Request { op: protocol::WRITE_WHOLE, name: "r", number: 0, data: b"in memory" }.encode(&mut message).unwrap();
        let mut reply = [0u8; protocol::MESSAGE_MAX];
        serve(&mut ram, rw, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok);
        assert_eq!(ram.size("r"), Ok(9));
    }

    // ---- a clone's files at .clones/NAME (j114-rest-1) --------------------

    fn names_in(s: &mut DiskStore<MemDevice>, directory: &str) -> Vec<String> {
        let mut names = Vec::new();
        s.list(directory, 0, &mut |name, _, _| {
            names.push(String::from(name));
            true
        })
        .unwrap();
        names
    }

    fn big() -> DiskStore<MemDevice> {
        let mut device = MemDevice::new(2048);
        format_volume(&mut device, 2048).unwrap();
        DiskStore::mount(device).unwrap()
    }

    /// Every kind of request, in a clone, through its path: what it reads
    /// is the clone's, what it changes goes to the clone alone, and
    /// `.clones` itself and a clone's root are not to be made, removed or
    /// renamed. On the disk after a remount, and clean.
    #[test]
    fn a_clone_is_read_and_written_at_its_path() {
        use taajfs::format::attribute_type::INT32;
        let mut s = big();
        s.write("app.cfg", 0, b"version 1").unwrap();
        s.make_directory("d").unwrap();
        s.write("d/x", 0, b"x").unwrap();
        s.link("d/x", "d/y").unwrap();
        s.make_index("rating", INT32).unwrap();
        s.snapshot_take("before").unwrap();
        s.clone_make("before", "trial").unwrap();
        // .clones: a directory of root's, not written in, not in the
        // root's listing; each clone a directory in it.
        assert_eq!(names_in(&mut s, ""), ["app.cfg", "d"]);
        assert_eq!(names_in(&mut s, ".clones"), ["trial"]);
        assert_eq!(names_in(&mut s, "/.clones/"), ["trial"], "the path's slashes as anywhere");
        assert_eq!(s.stat(".clones"), Ok((Kind::Directory, 0)));
        assert_eq!(s.metadata(".clones").unwrap().mode, 0o555);
        assert_eq!(s.stat_all(".clones", true).unwrap().kind, Kind::Directory);
        assert_eq!(s.stat(".clones/trial").unwrap().0, Kind::Directory);
        assert_eq!(names_in(&mut s, ".clones/trial"), ["app.cfg", "d"]);
        assert_eq!(contents(&mut s, ".clones/trial/app.cfg"), b"version 1");
        // Every kind of change, in the clone.
        s.write(".clones/trial/app.cfg", 0, b"version 2").unwrap();
        s.write(".clones/trial/app.cfg", APPEND, b", patched").unwrap();
        s.write_whole(".clones/trial/whole", b"whole").unwrap();
        s.write(".clones/trial/new", 0, b"new").unwrap();
        s.make_directory(".clones/trial/e").unwrap();
        s.rename(".clones/trial/new", ".clones/trial/e/new").unwrap();
        s.truncate(".clones/trial/whole", 3).unwrap();
        s.truncate(".clones/trial/made-by-truncate", 2).unwrap();
        s.set_mode(".clones/trial/app.cfg", 0o600).unwrap();
        s.set_owner(".clones/trial/app.cfg", 5, 6).unwrap();
        s.set_times(".clones/trial/app.cfg", None, Some(7_000_000_000)).unwrap();
        s.touch(".clones/trial/whole").unwrap();
        s.set_attribute(".clones/trial/app.cfg", crate::Attribute::new("rating", INT32, &5i32.to_le_bytes())).unwrap();
        s.set_attribute(".clones/trial/whole", crate::Attribute::new("other", INT32, &1i32.to_le_bytes())).unwrap();
        s.remove_attribute(".clones/trial/whole", "other").unwrap();
        s.symlink(".clones/trial/l", b"d").unwrap();
        s.remove(".clones/trial/d/y").unwrap();
        s.link(".clones/trial/d/x", ".clones/trial/z").unwrap();
        // The clone reads as changed...
        assert_eq!(contents(&mut s, ".clones/trial/app.cfg"), b"version 2, patched");
        assert_eq!(contents(&mut s, ".clones/trial/e/new"), b"new");
        assert_eq!(contents(&mut s, ".clones/trial/whole"), b"who");
        assert_eq!(contents(&mut s, ".clones/trial/made-by-truncate"), [0, 0]);
        let meta = s.metadata(".clones/trial/app.cfg").unwrap();
        assert_eq!((meta.mode, meta.owner, meta.group), (0o600, 5, 6));
        assert_eq!(s.time(".clones/trial/app.cfg"), Ok(7_000_000_000));
        assert_eq!(s.attributes(".clones/trial/app.cfg").unwrap().len(), 1);
        assert!(s.attributes(".clones/trial/whole").unwrap().is_empty());
        assert_eq!(s.query(".clones/trial", "rating == 5"), Ok(vec![String::from("app.cfg")]), "from the clone's own index");
        assert_eq!(s.read_link(".clones/trial/l"), Ok(b"d".to_vec()));
        assert_eq!(s.find_link(".clones/trial/l/x", true), Some((".clones/trial/l".len(), b"d".to_vec())));
        assert_eq!(s.find_link(".clones/trial/d/x", true), None);
        assert_eq!(names_in(&mut s, ".clones/trial"), ["app.cfg", "d", "e", "l", "made-by-truncate", "whole", "z"]);
        // ...and the live tree as it was.
        assert_eq!(contents(&mut s, "app.cfg"), b"version 1");
        assert_eq!(names_in(&mut s, ""), ["app.cfg", "d"]);
        assert_eq!(names_in(&mut s, "d"), ["x", "y"]);
        assert!(s.query("", "rating == 5").unwrap().is_empty());
        assert_eq!(s.metadata("app.cfg").unwrap().mode, 0o644);
        // Two names of one file: the same identity in the clone, never the
        // live file's of the same number.
        let live = s.identity("d/x").unwrap();
        let cloned = s.identity(".clones/trial/d/x").unwrap();
        assert_eq!(s.identity(".clones/trial/z"), Some(cloned));
        assert_eq!(s.identity("d/y"), Some(live));
        assert_ne!(live, cloned);
        assert_eq!(cloned & 0xffff_ffff, live, "the clone's table number, with the clone's id above it");
        // STAT and LIST_IDS say the same (k264-3).
        assert_eq!((s.stat_all(".clones/trial/z", false).unwrap().file, s.stat_all("d/y", false).unwrap().file), (cloned, live));
        assert!(listed_ids(&mut s, ".clones/trial/d").contains(&(String::from("x"), cloned)));
        assert!(listed_ids(&mut s, "d").contains(&(String::from("x"), live)));
        // Refused: .clones and a clone's root, as names; across trees.
        assert_eq!(s.make_directory(".clones"), Err(Status::Exists));
        assert_eq!(s.make_directory(".clones/other"), Err(Status::NotPermitted));
        assert_eq!(s.write(".clones/other", 0, b"x"), Err(Status::NotPermitted));
        assert_eq!(s.remove(".clones/trial"), Err(Status::NotPermitted));
        assert_eq!(s.remove(".clones"), Err(Status::NotPermitted));
        assert_eq!(s.rename(".clones/trial", "t"), Err(Status::NotPermitted));
        assert_eq!(s.rename("app.cfg", ".clones"), Err(Status::NotPermitted));
        assert_eq!(s.set_mode(".clones", 0o777), Err(Status::NotPermitted));
        assert_eq!(s.read(".clones", 0, &mut [0; 4]), Err(Status::NotPermitted));
        assert_eq!(s.query(".clones", "rating == 5"), Err(Status::NotSupported));
        assert_eq!(s.rename("app.cfg", ".clones/trial/live"), Err(Status::CrossMount));
        assert_eq!(s.rename(".clones/trial/app.cfg", "from-clone"), Err(Status::CrossMount));
        assert_eq!(s.link("app.cfg", ".clones/trial/live"), Err(Status::CrossMount));
        assert_eq!(s.write(".clones/none/f", 0, b"x"), Err(Status::NotFound));
        assert_eq!(s.stat(".clones/none"), Err(Status::NotFound));
        assert_eq!(s.stat(".clones/trial/nothing"), Err(Status::NotFound));
        // Held: a clone's change and a live one in one commit.
        s.hold();
        s.write(".clones/trial/held", 0, b"held in the clone").unwrap();
        s.write("held", 0, b"held live").unwrap();
        s.commit_held().unwrap();
        // On the disk: remounted, as left; clean.
        let mut s = remount(s);
        assert_eq!(contents(&mut s, ".clones/trial/held"), b"held in the clone");
        assert_eq!(contents(&mut s, "held"), b"held live");
        assert_eq!(contents(&mut s, ".clones/trial/app.cfg"), b"version 2, patched");
        assert_eq!(contents(&mut s, "app.cfg"), b"version 1");
        // The clone deleted: its paths are gone, the live tree is not.
        s.clone_delete("trial").unwrap();
        assert!(names_in(&mut s, ".clones").is_empty());
        assert_eq!(s.stat(".clones/trial"), Err(Status::NotFound));
        assert_eq!(contents(&mut s, "held"), b"held live");
        let mut device = s.into_device();
        let report = taajfs::check::check(&mut device).unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
    }

    /// A clone's paths through the protocol, as a program asks: WRITE,
    /// READ, STAT, LIST; the root's listing leaves .clones out; a
    /// volume's own .clones (written offline) is shadowed, not listed.
    #[test]
    fn a_clone_through_the_protocol_and_a_volume_s_own_clones_shadowed() {
        let rw = crate::Access::ReadWrite;
        let mut s = big();
        // A `.clones` the volume itself has (as tfstool could write).
        s.volume.make_directory(".clones").unwrap();
        s.volume.put(".clones/own", b"the volume's own").unwrap();
        s.write("f", 0, b"live").unwrap();
        s.snapshot_take("s").unwrap();
        s.clone_make("s", "c").unwrap();
        let ask = |s: &mut DiskStore<MemDevice>, op: u8, name: &str, data: &[u8]| {
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op, name, number: 0, data }.encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            let length = serve(s, rw, &message[..n], &mut reply);
            (Status::from_u8(reply[0]), reply[1..length].to_vec())
        };
        assert_eq!(ask(&mut s, protocol::WRITE, ".clones/c/f", b"in the clone").0, Status::Ok);
        assert_eq!(contents(&mut s, ".clones/c/f"), b"in the clone");
        assert_eq!(contents(&mut s, "f"), b"live");
        assert_eq!(ask(&mut s, protocol::STAT, ".clones/c", &[]).0, Status::Ok);
        assert_eq!(ask(&mut s, protocol::STAT, ".clones", &[]).0, Status::Ok);
        assert_eq!(names_in(&mut s, ""), ["f"], "neither .clones listed");
        assert_eq!(names_in(&mut s, ".clones"), ["c"], "the clones, not the volume's own directory");
        assert_eq!(s.stat(".clones/own"), Err(Status::NotFound));
        assert_eq!(ask(&mut s, LIST, ".clones/c", &[]).0, Status::Ok);
        // The volume's own is still there, untouched, for tfstool.
        let own = s.volume.lookup(".clones/own").unwrap();
        assert_eq!(s.volume.read_all(&own).unwrap(), b"the volume's own");
    }

    /// J29 part 2: a file held for a paged object reads as it was, after
    /// it is written, cut and removed; let go, a read of the hold fails.
    /// Directories, links, clones and paths not there are not held.
    #[test]
    fn a_held_file_is_read_as_it_was() {
        let mut s = fresh();
        let old: Vec<u8> = (0..3 * BLOCK_SIZE as u32 + 7).map(|n| n as u8).collect();
        s.write("p", 0, &old).unwrap();
        let (id, size) = s.hold_file("p").unwrap();
        assert_eq!(size, old.len() as u64);
        s.write("p", 0, &[9; 100]).unwrap();
        s.truncate("p", 5).unwrap();
        s.remove("p").unwrap();
        s.write("q", 0, &[7; 3 * BLOCK_SIZE]).unwrap();
        let mut out = vec![0; old.len() + 10];
        assert_eq!(s.read_held(id, 0, &mut out).unwrap(), old.len());
        assert_eq!(out[..old.len()], old[..]);
        assert_eq!(s.read_held(id, BLOCK_SIZE as u64 + 3, &mut out[..10]).unwrap(), 10);
        assert_eq!(out[..10], old[BLOCK_SIZE + 3..BLOCK_SIZE + 13]);
        s.release_hold(id);
        assert!(s.read_held(id, 0, &mut out).is_err());
        s.make_directory("d").unwrap();
        assert!(s.hold_file("d").is_err());
        assert!(s.hold_file("nothing").is_err());
        assert_eq!(s.hold_file(".clones/x/q"), Err(Status::NotPermitted));
    }

    /// k88-restart-1: a hold's version, kept as bytes, holds the file
    /// again in a store mounted anew - while the live tree still has that
    /// version; NotFound once it is written over or removed.
    #[test]
    fn a_held_file_is_held_again_by_its_version_after_a_restart() {
        let mut s = fresh();
        let bytes: Vec<u8> = (0..5 * BLOCK_SIZE as u32).map(|n| (n * 7) as u8).collect();
        s.write("kept", 0, &bytes).unwrap();
        s.write("written", 0, &bytes).unwrap();
        s.write("removed", 0, &bytes).unwrap();
        let ids = ["kept", "written", "removed"].map(|path| s.hold_file(path).unwrap().0);
        let versions = ids.map(|id| s.held_version(id).unwrap());
        assert_eq!(s.held_version(999), None);
        s.write("written", 0, b"new").unwrap();
        s.remove("removed").unwrap();
        // The service ends; a new one mounts the disk.
        let mut s = DiskStore::mount(s.into_device()).unwrap();
        let (id, size) = s.hold_again("kept", &versions[0]).unwrap();
        assert_eq!(size, bytes.len() as u64);
        let mut out = vec![0; bytes.len()];
        assert_eq!(s.read_held(id, 0, &mut out).unwrap(), bytes.len());
        assert_eq!(out, bytes);
        assert_eq!(s.hold_again("written", &versions[1]), Err(Status::NotFound), "another version now");
        assert_eq!(s.hold_again("removed", &versions[2]), Err(Status::NotFound), "not there");
        assert_eq!(s.hold_again("kept", &versions[0][..15]), Err(Status::BadRequest));
        assert_eq!(s.hold_again(".clones/x/kept", &versions[0]), Err(Status::NotPermitted));
    }

    // ---- write-back (write-batch-1) ------------------------------------------
    //
    // The request loop now answers a plain write before its commit and
    // holds it over several groups (`hold` again at each, nothing
    // committed) until a request judged Now, a deadline or fsync commits
    // all of it (`crate::writeback`). These cut the power after every
    // number of the disk's requests, on a disk with a write cache whose
    // cached writes land or not by a pattern, and check what is found:
    // a whole prefix of the requests, never part of one.

    /// A volume on a disk with a write cache, `setup` done and on the
    /// medium: its blocks.
    fn cached_base(setup: impl FnOnce(&mut DiskStore<taajfs::CachingDisk>)) -> Vec<taajfs::format::Block> {
        let mut device = taajfs::CachingDisk::new(vec![[0u8; BLOCK_SIZE]; 512], None);
        format_volume(&mut device, 512).unwrap();
        let mut s = DiskStore::mount(device).unwrap();
        setup(&mut s);
        let mut device = s.into_device();
        taajfs::BlockDevice::flush(&mut device).unwrap();
        device.blocks
    }

    /// The power gone: each cached write landed if `pattern`'s bit for it
    /// says so; the volume checked clean, and mounted again.
    fn cut_cached(mut device: taajfs::CachingDisk, pattern: u32) -> DiskStore<taajfs::CachingDisk> {
        let mut n = 0u32;
        device.lose_power(|_| {
            n += 1;
            pattern >> (n % 32) & 1 == 1
        });
        let report = taajfs::check::check(&mut device).expect("a volume");
        assert!(report.is_clean(), "nothing corrupt: {:?}", report.problems);
        DiskStore::mount(device).expect("always mountable")
    }

    /// One request through the protocol, as the loop serves it: its status.
    fn ask<D: BlockDevice>(s: &mut DiskStore<D>, op: u8, name: &str, number: u64, data: &[u8]) -> Status {
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let n = Request { op, name, number, data }.encode(&mut message).unwrap();
        serve(s, Access::ReadWrite, &message[..n], &mut reply);
        Status::from_u8(reply[0])
    }

    fn whole<D: BlockDevice>(s: &mut DiskStore<D>, name: &str) -> Option<Vec<u8>> {
        let size = s.size(name).ok()?;
        let mut data = vec![0u8; size as usize];
        assert_eq!(s.read(name, 0, &mut data), Ok(size as usize));
        Some(data)
    }

    const PATTERNS: [u32; 4] = [0, u32::MAX, 0x5555_5555, 0x0f0f_3c3c];

    /// As `a_write_after_a_held_removal_on_a_full_volume_is_not_refused`,
    /// for a rename (`on_two`): one that needs a block on a full volume,
    /// after a held removal, has the removal committed and is made.
    #[test]
    fn a_rename_after_a_held_removal_on_a_full_volume_is_not_refused() {
        let mut s = fresh();
        s.make_directory("dir").unwrap();
        for n in 0..4 {
            s.write(&format!("dir/{}", "e".repeat(200 + n)), 0, b"x").unwrap();
        }
        s.write("small", 0, b"moved").unwrap();
        let piece = vec![0xA5u8; 64 << 10];
        while s.write("a", APPEND, &piece).is_ok() {}
        while s.write("a", APPEND, &[1u8; BLOCK_SIZE]).is_ok() {}
        let long = format!("dir/{}", "n".repeat(255));
        let full = s.rename("small", &long);
        assert_eq!(full, Err(Status::Full), "a rename that needs a block on a full volume");
        s.hold();
        s.remove("a").unwrap();
        let generation = s.committed_generation();
        assert_eq!(s.rename("small", &long), Ok(()), "made in the room the removal gives back");
        assert_ne!(s.committed_generation(), generation, "by committing what was held first");
        s.commit_held().unwrap();
        let mut s = remount(s);
        assert_eq!(whole(&mut s, &long), Some(b"moved".to_vec()));
        assert_eq!(s.stat("small"), Err(Status::NotFound));
        assert_eq!(s.stat("a"), Err(Status::NotFound));
    }

    /// One request as the loop serves it where the intent log lets it
    /// hold a REMOVE (fs-meta-1): judged by `judge_logged`, and what is
    /// held committed before the answer of one judged Now.
    fn ask_logged<D: BlockDevice>(s: &mut DiskStore<D>, op: u8, name: &str, number: u64, data: &[u8]) -> Status {
        let mut message = [0u8; MESSAGE_MAX];
        let n = Request { op, name, number, data }.encode(&mut message).unwrap();
        let now = crate::writeback::judge_logged(&message[..n], true) == crate::writeback::Commit::Now;
        s.hold();
        let status = ask(s, op, name, number, data);
        if now {
            s.commit_held().unwrap();
        }
        status
    }

    /// fs-meta-1: the system programs' ordering steps hold across a power
    /// cut with removals held (the loop's judging and the store's
    /// commits; the intent log is the crash model's, changes.rs). Each removes with REMOVE_COMMIT
    /// (`Files::remove`) - pkg's records (pkg::system, pkg::record through
    /// pkgdisk), settingsd's and logd's old files, init's hold files,
    /// keyd's, kernels' - so the removal is on the disk before its answer,
    /// and before the step after it; libc's unlink holds it (POSIX's),
    /// and the directory's fsync after it puts it there. A held removal
    /// and what follows it are lost together, never the removal alone
    /// kept or the step after it alone: a commit is a prefix.
    #[test]
    fn a_programs_removal_before_its_next_step_survives_a_power_cut() {
        let base = cached_base(|s| {
            s.make_directory("var").unwrap();
            for name in ["var/record", "var/lock", "var/old", "var/unlinked"] {
                s.write(name, 0, b"there").unwrap();
            }
        });
        for pattern in PATTERNS {
            // The power gone right after the step after the removal: the
            // removal there, the write after it (held) not.
            let mut s = DiskStore::mount(taajfs::CachingDisk::new(base.clone(), None)).unwrap();
            assert_eq!(ask_logged(&mut s, protocol::REMOVE, "var/record", protocol::REMOVE_COMMIT, &[]), Status::Ok);
            assert_eq!(ask_logged(&mut s, protocol::WRITE, "var/package", 0, b"new"), Status::Ok);
            let mut s = cut_cached(s.into_device(), pattern);
            assert_eq!(s.stat("var/record"), Err(Status::NotFound), "pattern {pattern:#x}: the removal on the disk at its answer");
            assert_eq!(s.stat("var/package"), Err(Status::NotFound), "pattern {pattern:#x}: the write after it held, lost");

            let mut s = DiskStore::mount(taajfs::CachingDisk::new(base.clone(), None)).unwrap();
            // The program's step: a record removed, then what it vouched
            // for changed (held: a plain write).
            assert_eq!(ask_logged(&mut s, protocol::REMOVE, "var/record", protocol::REMOVE_COMMIT, &[]), Status::Ok);
            assert_eq!(ask_logged(&mut s, protocol::WRITE, "var/package", 0, b"new"), Status::Ok);
            // A lock let go: on the disk at its answer.
            assert_eq!(ask_logged(&mut s, protocol::REMOVE, "var/lock", protocol::REMOVE_COMMIT, &[]), Status::Ok);
            // POSIX's unlink then the directory's fsync.
            assert_eq!(ask_logged(&mut s, protocol::REMOVE, "var/unlinked", 0, &[]), Status::Ok);
            assert!(s.holds_changes(), "unlink's removal held");
            assert_eq!(ask_logged(&mut s, protocol::STAT, "var", protocol::STAT_SYNC, &[]), Status::Ok);
            // Held, and then the power goes: lost with what came after.
            assert_eq!(ask_logged(&mut s, protocol::REMOVE, "var/old", 0, &[]), Status::Ok);
            assert_eq!(ask_logged(&mut s, protocol::WRITE, "var/after", 0, b"after"), Status::Ok);
            let mut s = cut_cached(s.into_device(), pattern);
            for gone in ["var/record", "var/lock", "var/unlinked"] {
                assert_eq!(s.stat(gone), Err(Status::NotFound), "pattern {pattern:#x}: {gone} was on the disk before its next step");
            }
            assert_eq!(whole(&mut s, "var/package"), Some(b"new".to_vec()), "pattern {pattern:#x}: the step after it, committed with the next removal");
            assert_eq!(whole(&mut s, "var/old"), Some(b"there".to_vec()), "pattern {pattern:#x}: a held removal lost");
            assert_eq!(s.stat("var/after"), Err(Status::NotFound), "pattern {pattern:#x}: and what came after it with it");
        }
    }

    #[test]
    fn a_file_replaced_by_a_rename_over_it_is_old_or_new_after_any_power_cut() {
        // The atomic replace: the new file written (answered, held, in
        // two groups), then renamed over the old one - the rename judged
        // Now, so it commits the held data with it. Never the old name
        // with an empty or partly written file (ext4's auto_da_alloc
        // case): copy-on-write and one commit for all of it.
        let old = vec![0x11u8; 2 * BLOCK_SIZE + 5];
        let new: Vec<u8> = (0..3 * BLOCK_SIZE + 77).map(|i| (i % 251) as u8).collect();
        let base = cached_base(|s| s.write("conf", 0, &old).map(|_| ()).unwrap());
        // As the loop judges them: the writes held, the rename committing.
        let judged = |op, name, data: &[u8]| {
            let mut message = [0u8; MESSAGE_MAX];
            let n = Request { op, name, number: 0, data }.encode(&mut message).unwrap();
            crate::writeback::judge(&message[..n])
        };
        assert_eq!(judged(protocol::WRITE, "conf.new", &new[..8]), crate::writeback::Commit::Defer);
        assert_eq!(judged(protocol::RENAME, "conf.new", b"conf"), crate::writeback::Commit::Now);
        for pattern in PATTERNS {
            let mut cuts = 0;
            for allowed in 0.. {
                let mut s = match DiskStore::mount(taajfs::CachingDisk::new(base.clone(), Some(allowed))) {
                    Ok(s) => s,
                    Err(_) => continue,
                };
                s.hold();
                let mut done = ask(&mut s, protocol::WRITE, "conf.new", 0, &new[..BLOCK_SIZE]) == Status::Ok;
                s.hold();
                done &= ask(&mut s, protocol::WRITE, "conf.new", BLOCK_SIZE as u64, &new[BLOCK_SIZE..]) == Status::Ok;
                s.hold();
                done &= ask(&mut s, protocol::RENAME, "conf.new", 0, b"conf") == Status::Ok;
                let committed = done && s.commit_held().is_ok();
                let mut s = cut_cached(s.into_device(), pattern);
                let conf = whole(&mut s, "conf");
                assert!(conf.as_ref() == Some(&old) || conf.as_ref() == Some(&new), "after {allowed} requests, pattern {pattern:#x}: {} bytes", conf.map_or(0, |c| c.len()));
                assert_eq!(s.stat("conf.new"), Err(Status::NotFound), "the new name never alone: it is committed only with its rename");
                if committed {
                    assert_eq!(conf, Some(new.clone()), "committed: the new file");
                    break;
                }
                cuts += 1;
            }
            assert!(cuts > 3, "cuts came at the commit");
        }
    }

    #[test]
    fn a_file_emptied_and_rewritten_while_held_is_old_or_new_after_any_power_cut() {
        // O_TRUNC, then the writes: all held, then committed at once (an
        // fsync, or one deadline for all of them). The emptying is held
        // with them, so a crash finds the old bytes, never the file empty.
        // (Split by a deadline, it is not all or nothing: the module's
        // docs.)
        let old = vec![0x22u8; BLOCK_SIZE + 9];
        let new: Vec<u8> = (0..2 * BLOCK_SIZE + 3).map(|i| (i % 13) as u8 + 1).collect();
        let base = cached_base(|s| s.write("data", 0, &old).map(|_| ()).unwrap());
        for pattern in PATTERNS {
            for allowed in 0.. {
                let Ok(mut s) = DiskStore::mount(taajfs::CachingDisk::new(base.clone(), Some(allowed))) else { continue };
                s.hold();
                let mut done = ask(&mut s, protocol::TRUNCATE, "data", 0, &[]) == Status::Ok;
                for (n, piece) in new.chunks(BLOCK_SIZE / 2).enumerate() {
                    s.hold();
                    done &= ask(&mut s, protocol::WRITE, "data", (n * BLOCK_SIZE / 2) as u64, piece) == Status::Ok;
                }
                let committed = done && s.commit_held().is_ok();
                let mut s = cut_cached(s.into_device(), pattern);
                let data = whole(&mut s, "data");
                assert!(data.as_ref() == Some(&old) || data.as_ref() == Some(&new), "after {allowed} requests: {:?} bytes", data.map(|d| d.len()));
                if committed {
                    assert_eq!(data, Some(new.clone()));
                    break;
                }
            }
        }
    }

    #[test]
    fn a_power_cut_loses_only_the_writes_held_since_the_last_commit_whole() {
        // Appends answered and held; one fsync between them. The power
        // cut finds everything up to the fsync, and nothing after it -
        // whole requests, from the end.
        let base = cached_base(|s| s.write("log", 0, b"a\n").map(|_| ()).unwrap());
        for pattern in PATTERNS {
            let mut s = DiskStore::mount(taajfs::CachingDisk::new(base.clone(), None)).unwrap();
            s.hold();
            assert_eq!(ask(&mut s, protocol::WRITE, "log", APPEND, b"b\n"), Status::Ok);
            s.hold();
            assert_eq!(ask(&mut s, protocol::WRITE, "log", APPEND, b"c\n"), Status::Ok);
            assert_eq!(whole(&mut s, "log"), Some(b"a\nb\nc\n".to_vec()), "held writes read at once");
            // fsync: a request judged Now - the group commits.
            s.hold();
            assert_eq!(ask(&mut s, protocol::STAT, "log", protocol::STAT_SYNC, &[]), Status::Ok);
            s.commit_held().unwrap();
            s.hold();
            assert_eq!(ask(&mut s, protocol::WRITE, "log", APPEND, b"d\n"), Status::Ok);
            s.hold();
            assert_eq!(ask(&mut s, protocol::WRITE, "made", 0, b"new"), Status::Ok);
            assert!(s.holds_changes() && s.held_bytes() > 0, "held, and how much");
            let mut s = cut_cached(s.into_device(), pattern);
            assert_eq!(whole(&mut s, "log"), Some(b"a\nb\nc\n".to_vec()), "pattern {pattern:#x}: up to the fsync");
            assert_eq!(s.stat("made"), Err(Status::NotFound), "made after it: gone");
        }
    }

    #[test]
    fn a_held_write_past_the_space_is_refused_at_the_write_and_the_rest_commits() {
        // Space is given at the write, not at the commit: the write that
        // does not fit is refused (ENOSPC at write()), the ones before
        // it, answered, commit - the commit's own blocks were kept back.
        let mut s = fresh();
        let free = s.free_for_writes();
        assert_eq!(s.held_bytes(), 0, "nothing held");
        s.hold();
        // (A write that does not fit while changes are held has them
        // committed and is tried again, fs-meta-1: what is counted held
        // is what came after the last such commit.)
        let piece = vec![7u8; 4 * BLOCK_SIZE];
        let mut written = 0u64;
        let (mut since, mut generation) = (0u64, s.committed_generation());
        let mut owed_commit = false;
        let refused = loop {
            // What the loop would have done before the store filled:
            // committed at once, the held blocks past what is left - asked
            // before a write that then fits.
            let owed = s.held_bytes() > 0 && crate::writeback::must_commit_now(s.held_bytes() + piece.len() as u64, s.free_for_writes());
            match s.write("big", written, &piece) {
                Ok(_) => {
                    written += piece.len() as u64;
                    owed_commit |= owed;
                }
                Err(status) => break status,
            }
            if s.committed_generation() != generation {
                (since, generation) = (written - piece.len() as u64, s.committed_generation());
            }
            s.hold();
            assert!(s.held_bytes() >= written - since, "the blocks held counted");
            assert!(s.free_for_writes() < free, "and taken from what is free");
        };
        assert_eq!(refused, Status::Full);
        assert!(written > 0);
        assert!(owed_commit, "held past what is left: the loop commits at once before the store fills");
        assert_eq!(s.held_bytes(), 0, "the refused write had what was held committed first");
        s.commit_held().unwrap();
        assert_eq!(s.held_bytes(), 0);
        let mut s = remount(s);
        assert_eq!(s.size("big"), Ok(written), "every write answered is there");
        assert_eq!(contents(&mut s, "big"), vec![7u8; written as usize]);
    }
}
