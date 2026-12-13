//! Files on an ext4 volume - or ext2's, or ext3's (TheTaaJ J119):
//! Linux's disks and sticks, through the same protocol as every other
//! file service, on the `ext4` crate.
//!
//! Written (ext4-3) where the crate writes the volume - a clean ext4 one
//! whose features it all knows, on a disk that can be written - every
//! change through the volume's journal, one transaction each, on the
//! disk when it is answered. Any other volume is read only, and
//! `read_only_because` says why: every channel to it is (an open to
//! write is refused at once, EROFS), and a change asked for all the same
//! is refused with ReadOnly - or with what another store would say
//! first: NotFound, Exists, IsDirectory.
//!
//! Unlike FAT, ext4 keeps what POSIX has: modes, owners and groups, times
//! to the nanosecond, hard links (a file's link count), and symbolic
//! links - which the file service follows itself (`find_link`, J77), as
//! it does on its own disk's. Names are bytes, compared exactly; one
//! that is not UTF-8 is listed with U+FFFD in it, and cannot be opened by
//! that name. Devices, pipes and sockets are listed as empty files.
//!
//! A file's stamp (protocol::STAT) is its time changed, to 2^-16 of a
//! second: seconds shifted up 16 bits, the nanoseconds' top bits below.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use ext4::{Device, Entry, Error, Ext4, Kind as Ext4Kind, USER_ATTRIBUTES};
use taajfs::format::{attribute_type, valid_attribute_name, valid_attribute_value, ATTRIBUTES_ROOM, ATTRIBUTE_VALUE_MAX};

use crate::nodes::REMOVED;
use crate::protocol::{self, FileMeta, Kind, Status};
use crate::{valid_directory, valid_path, Attribute, Store};

pub struct Ext4Store<D: Device> {
    volume: Ext4<D>,
    /// REMOVED (ext4-4): files removed while open, by the name the file
    /// service gave each there - orphans on the volume (in its orphan
    /// file, else on its orphan list), with no name of their own. None:
    /// REMOVED is not there. It is never on the volume, so a cut leaves
    /// nothing for Linux to show: e2fsck and every mount free orphans.
    removed: Option<BTreeMap<String, u32>>,
    clock: Option<fn() -> u64>,
}

/// The permissions of what is made: the file service has no umask of
/// its own (FAT's and NTFS's keep none at all).
const FILE_MODE: u16 = 0o644;
const DIRECTORY_MODE: u16 = 0o755;

fn status(error: Error) -> Status {
    match error {
        Error::NotFound => Status::NotFound,
        Error::NotDirectory => Status::NotDirectory,
        Error::IsDirectory => Status::IsDirectory,
        Error::NotLink => Status::BadRequest,
        Error::Name => Status::BadName,
        Error::Device(_) | Error::NotExt4(_) | Error::Unsupported(_) | Error::Journal(_) | Error::ExternalJournal(_) | Error::Corrupt(_) | Error::Checksum(..) => {
            Status::DiskError
        }
        Error::ReadOnly(_) => Status::ReadOnly,
        Error::NotWritten(_) => Status::NotSupported,
        Error::Full => Status::Full,
        Error::Exists => Status::Exists,
        Error::NotEmpty => Status::NotEmpty,
        Error::IntoItself => Status::IntoItself,
        Error::TooBig => Status::TooBig,
    }
}

/// An ext4 attribute as the protocol has it: a user one, its name
/// without "user.", its bytes of type raw - ext4 keeps no types (a typed
/// one written is read back raw). Others (security, trusted, system,
/// ACLs) are not the protocol's: not listed, and kept as they are.
fn attribute(a: ext4::Attribute) -> Option<Attribute> {
    let name = core::str::from_utf8(&a.name).ok()?;
    (a.index == USER_ATTRIBUTES && valid_attribute_name(name) && a.value.len() <= ATTRIBUTE_VALUE_MAX).then(|| Attribute::new(name, attribute_type::RAW, &a.value))
}

fn kind(kind: Ext4Kind) -> Kind {
    match kind {
        Ext4Kind::Directory => Kind::Directory,
        Ext4Kind::Symlink => Kind::Symlink,
        Ext4Kind::File | Ext4Kind::Special => Kind::File,
    }
}

impl<D: Device> Ext4Store<D> {
    /// Mounts the ext4 volume on `device` - written, if `write` and the
    /// volume may be (see `read_only_because`); the error says why not.
    pub fn mount(device: D, write: bool) -> Result<Ext4Store<D>, Error> {
        let mut volume = Ext4::mount(device)?;
        if !write {
            volume.set_read_only("the disk is read-only");
        }
        Ok(Ext4Store { volume, removed: None, clock: None })
    }

    /// Why it is read-only; None if it is written.
    pub fn read_only_because(&self) -> Option<&'static str> {
        self.volume.read_only_because()
    }

    /// Where the time comes from: nanoseconds since 1970.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.volume.set_clock(clock);
        self.clock = Some(clock);
    }

    /// The name in REMOVED `path` is, if it is in REMOVED.
    fn aside<'a>(path: &'a str) -> Option<&'a str> {
        path.strip_prefix(REMOVED)?.strip_prefix('/')
    }

    fn writable(&self) -> bool {
        self.volume.read_only_because().is_none()
    }

    /// The directory a path is in, and its last name.
    fn parent_of<'a>(&mut self, path: &'a str) -> Result<(u32, &'a str), Status> {
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
        let inode = self.inode(directory)?;
        Ok((inode, name))
    }

    /// The file at `path`, made (empty) if it is not there.
    fn file(&mut self, path: &str) -> Result<u32, Status> {
        match self.inode(path) {
            Ok(inode) => Ok(inode),
            Err(Status::NotFound) => {
                let (parent, name) = self.parent_of(path)?;
                self.volume.create(parent, name.as_bytes(), FILE_MODE).map_err(status)
            }
            Err(status) => Err(status),
        }
    }

    pub fn label(&self) -> &str {
        self.volume.label()
    }

    /// Whether it was cleanly unmounted (if not, but its journal needs
    /// nothing replayed, it is read all the same).
    pub fn clean(&self) -> bool {
        self.volume.clean()
    }

    /// How many journal transactions were replayed in memory, if it was
    /// not cleanly unmounted and so its journal was (ext4-2).
    pub fn replayed(&self) -> Option<u32> {
        self.volume.replayed()
    }

    /// Whether Linux found errors in it that e2fsck has not mended.
    pub fn has_errors(&self) -> bool {
        self.volume.has_errors()
    }

    pub fn free_bytes(&self) -> u64 {
        self.volume.free_blocks() * self.volume.block_size()
    }

    pub fn total_bytes(&self) -> u64 {
        self.volume.blocks() * self.volume.block_size()
    }

    pub fn into_device(self) -> D {
        self.volume.into_device()
    }

    fn inode(&mut self, path: &str) -> Result<u32, Status> {
        if !valid_directory(path) {
            return Err(Status::BadName);
        }
        if let Some(name) = Self::aside(path) {
            return self.removed.as_ref().and_then(|r| r.get(name).copied()).ok_or(Status::NotFound);
        }
        if path == REMOVED && self.removed.is_some() {
            // Not on the volume: nothing but its listing and its removal.
            return Err(Status::IsDirectory);
        }
        self.volume.lookup(path).map_err(status)
    }

    fn stat_of(&mut self, path: &str) -> Result<ext4::Stat, Status> {
        let inode = self.inode(path)?;
        self.volume.stat(inode).map_err(status)
    }

    /// A change asked for at `path`: refused, saying why as the other
    /// stores would.
    fn refuse(&mut self, path: &str) -> Status {
        if !valid_path(path) {
            return Status::BadName;
        }
        match self.stat_of(path) {
            Ok(stat) if stat.kind == Ext4Kind::Directory => Status::IsDirectory,
            Ok(_) | Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        }
    }

    /// `path` must name something; if it does, it cannot be changed.
    /// The file at `path`, whose attributes are to change: refused for a
    /// directory, as TaajFS's (the protocol's attributes are files').
    fn attributed(&mut self, path: &str) -> Result<u32, Status> {
        if !self.writable() {
            return Err(self.refuse_existing(path));
        }
        let inode = self.inode(path)?;
        if self.volume.stat(inode).map_err(status)?.kind == Ext4Kind::Directory {
            return Err(Status::IsDirectory);
        }
        Ok(inode)
    }

    fn refuse_existing(&mut self, path: &str) -> Status {
        match self.stat_of(path) {
            Ok(_) => Status::ReadOnly,
            Err(status) => status,
        }
    }
}

impl<D: Device> Store for Ext4Store<D> {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        if directory == REMOVED {
            let removed: Vec<(String, u32)> = self.removed.as_ref().ok_or(Status::NotFound)?.iter().map(|(k, &v)| (k.clone(), v)).collect();
            for (name, inode) in removed.into_iter().skip(from) {
                let size = self.volume.stat(inode).map_err(status)?.size;
                if !each(&name, Kind::File, size) {
                    break;
                }
            }
            return Ok(());
        }
        let inode = self.inode(directory)?;
        let mut entries: Vec<Entry> = self.volume.list(inode).map_err(status)?;
        entries.sort_by(|a, b| a.bytes.cmp(&b.bytes));
        for entry in entries.iter().skip(from) {
            let size = match entry.kind {
                Ext4Kind::Directory | Ext4Kind::Special => 0,
                _ => self.volume.stat(entry.inode).map_err(status)?.size,
            };
            if !each(&entry.name, kind(entry.kind), size) {
                break;
            }
        }
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        if path == REMOVED && self.removed.is_some() {
            return Ok((Kind::Directory, 0));
        }
        let stat = self.stat_of(path)?;
        Ok(match stat.kind {
            Ext4Kind::Directory => (Kind::Directory, 0),
            Ext4Kind::Special => (Kind::File, 0),
            other => (kind(other), stat.size),
        })
    }

    fn read_only(&self) -> bool {
        !self.writable()
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        if path == REMOVED && self.removed.is_some() {
            return Ok(0);
        }
        let stat = self.stat_of(path)?;
        if stat.kind == Ext4Kind::Directory {
            return Ok(0);
        }
        let t = stat.modified;
        Ok(((t.seconds.max(0) as u64) << 16) | u64::from(t.nanoseconds >> 14))
    }

    fn time(&mut self, path: &str) -> Result<u64, Status> {
        Ok(self.stat_of(path)?.modified.as_nanoseconds())
    }

    fn metadata(&mut self, path: &str) -> Result<FileMeta, Status> {
        let stat = self.stat_of(path)?;
        Ok(FileMeta {
            owner: stat.owner,
            group: stat.group,
            mode: u32::from(stat.mode & 0o7777),
            changed: stat.changed.as_nanoseconds(),
            accessed: stat.accessed.as_nanoseconds(),
            links: u32::from(stat.links),
        })
    }

    fn set_mode(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        if !self.writable() {
            return Err(self.refuse_existing(path));
        }
        let inode = self.inode(path)?;
        self.volume.set_mode(inode, mode).map_err(status)
    }

    fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<(), Status> {
        if !self.writable() {
            return Err(self.refuse_existing(path));
        }
        let inode = self.inode(path)?;
        self.volume.set_owner(inode, owner, group).map_err(status)
    }

    fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status> {
        if !self.writable() {
            return Err(self.refuse_existing(path));
        }
        let inode = self.inode(path)?;
        self.volume.set_times(inode, accessed, modified).map_err(status)
    }

    fn attributes(&mut self, path: &str) -> Result<Vec<Attribute>, Status> {
        if path == REMOVED && self.removed.is_some() {
            return Ok(Vec::new());
        }
        let inode = self.inode(path)?;
        if self.volume.stat(inode).map_err(status)?.kind == Ext4Kind::Directory {
            // As the protocol says: a directory has none (one Linux gave
            // some keeps them, unlisted).
            return Ok(Vec::new());
        }
        Ok(self.volume.attributes(inode).map_err(status)?.into_iter().filter_map(attribute).collect())
    }

    fn set_attribute(&mut self, path: &str, new: Attribute) -> Result<(), Status> {
        let inode = self.attributed(path)?;
        if !valid_attribute_name(&new.name) {
            return Err(Status::BadName);
        }
        if !valid_attribute_value(new.kind, new.value.len()) {
            return Err(Status::BadRequest);
        }
        // As TaajFS's: all of a file's attributes fit one ATTRS answer.
        let mut list: Vec<Attribute> = self.volume.attributes(inode).map_err(status)?.into_iter().filter_map(attribute).collect();
        list.retain(|a| a.name != new.name);
        if list.iter().map(Attribute::room).sum::<usize>() + new.room() > ATTRIBUTES_ROOM {
            return Err(Status::TooBig);
        }
        self.volume.set_attribute(inode, USER_ATTRIBUTES, new.name.as_bytes(), &new.value).map_err(status)
    }

    fn remove_attribute(&mut self, path: &str, name: &str) -> Result<(), Status> {
        let inode = self.attributed(path)?;
        match self.volume.remove_attribute(inode, USER_ATTRIBUTES, name.as_bytes()) {
            Err(Error::NotFound) => Err(Status::NoAttribute),
            result => result.map_err(status),
        }
    }

    fn symlink(&mut self, path: &str, target: &[u8]) -> Result<(), Status> {
        if !valid_path(path) {
            return Err(Status::BadName);
        }
        if !self.writable() {
            return Err(match self.stat_of(path) {
                Ok(_) => Status::Exists,
                Err(Status::NotFound) => Status::ReadOnly,
                Err(status) => status,
            });
        }
        let (parent, name) = self.parent_of(path)?;
        self.volume.symlink(parent, name.as_bytes(), target).map(drop).map_err(status)
    }

    fn read_link(&mut self, path: &str) -> Result<Vec<u8>, Status> {
        let inode = self.inode(path)?;
        self.volume.read_link(inode).map_err(status)
    }

    fn find_link(&mut self, path: &str, last: bool) -> Option<(usize, Vec<u8>)> {
        let names: Vec<&str> = path.split('/').filter(|n| !n.is_empty()).collect();
        let mut prefix = String::new();
        for (n, name) in names.iter().enumerate() {
            if n + 1 == names.len() && !last {
                return None;
            }
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(name);
            let inode = self.volume.lookup(&prefix).ok()?;
            match self.volume.stat(inode).ok()?.kind {
                Ext4Kind::Symlink => return self.volume.read_link(inode).ok().map(|target| (prefix.len(), target)),
                Ext4Kind::Directory => {}
                _ => return None,
            }
        }
        None
    }

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        if !self.writable() {
            return Err(self.refuse_existing(name));
        }
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        let inode = self.file(name)?;
        // Changed now, with a clock (a file just made already is).
        match self.clock {
            Some(clock) => self.volume.set_times(inode, None, Some(clock())).map_err(status),
            None => Ok(()),
        }
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        if !valid_path(path) {
            return Err(Status::BadName);
        }
        if path == REMOVED && self.writable() {
            // Kept in memory: what goes into it is in the orphan file or on the orphan list.
            return match self.removed {
                Some(_) => Err(Status::Exists),
                None => {
                    self.removed = Some(BTreeMap::new());
                    Ok(())
                }
            };
        }
        match self.stat_of(path) {
            Ok(_) => Err(Status::Exists),
            Err(Status::NotFound) if self.writable() => {
                let (parent, name) = self.parent_of(path)?;
                self.volume.make_directory(parent, name.as_bytes(), DIRECTORY_MODE).map(drop).map_err(status)
            }
            Err(Status::NotFound) => Err(Status::ReadOnly),
            Err(status) => Err(status),
        }
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        let inode = self.inode(name)?;
        // A link is followed by the file service, not read as a file.
        if self.volume.stat(inode).map_err(status)?.kind == Ext4Kind::Symlink {
            return Err(Status::Link);
        }
        self.volume.read(inode, offset, out).map_err(status)
    }

    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        if !self.writable() {
            return Err(self.refuse(name));
        }
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        let inode = self.file(name)?;
        let stat = self.volume.stat(inode).map_err(status)?;
        match stat.kind {
            Ext4Kind::Directory => return Err(Status::IsDirectory),
            Ext4Kind::Symlink => return Err(Status::Link),
            _ => {}
        }
        let start = if offset == protocol::APPEND { stat.size } else { offset };
        if data.is_empty() {
            return Ok(stat.size);
        }
        self.volume.write(inode, start, data).map_err(status)
    }

    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        if !self.writable() {
            return Err(self.refuse(name));
        }
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        // Made if it is not there, as every store does.
        let inode = self.file(name)?;
        self.volume.truncate(inode, length).map_err(status)
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        if !self.writable() {
            return Err(self.refuse_existing(name));
        }
        if name == REMOVED {
            return match &self.removed {
                None => Err(Status::NotFound),
                Some(r) if !r.is_empty() => Err(Status::NotEmpty),
                Some(_) => {
                    self.removed = None;
                    Ok(())
                }
            };
        }
        if let Some(aside) = Self::aside(name) {
            // Let go by its last reader: freed, no longer an orphan.
            let inode = self.inode(name)?;
            self.volume.release_orphan(inode).map_err(status)?;
            if let Some(r) = self.removed.as_mut() {
                r.remove(aside);
            }
            return Ok(());
        }
        let inode = self.inode(name)?;
        let (parent, leaf) = self.parent_of(name)?;
        if self.volume.stat(inode).map_err(status)?.kind == Ext4Kind::Directory {
            self.volume.remove_directory(parent, leaf.as_bytes()).map_err(status)
        } else {
            self.volume.unlink(parent, leaf.as_bytes()).map_err(status)
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        if !valid_path(from) || !valid_path(to) {
            return Err(Status::BadName);
        }
        if !self.writable() {
            return Err(self.refuse_existing(from));
        }
        let number = self.inode(from)?;
        match (Self::aside(from), Self::aside(to)) {
            (None, None) => {}
            // Removed while open: an orphan (orphan file or list), not in a directory.
            (None, Some(aside)) => {
                if self.removed.as_ref().is_none_or(|r| r.contains_key(aside)) {
                    return Err(Status::NotFound);
                }
                let (parent, name) = self.parent_of(from)?;
                let inode = self.volume.orphan(parent, name.as_bytes()).map_err(status)?;
                self.removed.as_mut().expect("checked").insert(String::from(aside), inode);
                return Ok(());
            }
            // Put back (the rename it was set aside for failed).
            (Some(aside), None) => {
                let (parent, name) = self.parent_of(to)?;
                self.volume.adopt(number, parent, name.as_bytes()).map_err(status)?;
                self.removed.as_mut().expect("it was there").remove(aside);
                return Ok(());
            }
            (Some(_), Some(_)) => return Err(Status::BadRequest),
        }
        let (from_parent, from_name) = self.parent_of(from)?;
        let (to_parent, to_name) = self.parent_of(to)?;
        self.volume.rename(from_parent, from_name.as_bytes(), to_parent, to_name.as_bytes()).map_err(status)
    }

    fn link(&mut self, from: &str, to: &str) -> Result<(), Status> {
        if !valid_path(from) || !valid_path(to) {
            return Err(Status::BadName);
        }
        if !self.writable() {
            return Err(self.refuse_existing(from));
        }
        let inode = self.inode(from)?;
        let (parent, name) = self.parent_of(to)?;
        self.volume.link(inode, parent, name.as_bytes()).map_err(status)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::protocol::{self, Request, MESSAGE_MAX};
    use crate::{serve, Access};
    use ext4::MemDevice;
    use std::path::Path;
    use std::process::Command;

    /// A volume mkfs.ext4 makes from a small tree; None (and said) if
    /// e2fsprogs is not here.
    fn volume() -> Option<Ext4Store<MemDevice>> {
        volume_written(false)
    }

    /// e2fsck -fn's verdict on what the store leaves: None if clean,
    /// else what it said (None too without e2fsck).
    pub(crate) fn not_clean(store: Ext4Store<MemDevice>) -> Option<String> {
        let e2fsck = ["/usr/sbin/e2fsck", "/sbin/e2fsck"].into_iter().find(|p| Path::new(p).exists())?;
        let image = Path::new(env!("CARGO_MANIFEST_DIR")).join(alloc::format!("target/ext4-check-{}-{:?}.img", std::process::id(), std::thread::current().id()));
        std::fs::write(&image, store.into_device().0).unwrap();
        let out = Command::new(e2fsck).args(["-f", "-n"]).arg(&image).output().unwrap();
        std::fs::remove_file(&image).unwrap();
        (!out.status.success()).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// An empty volume, written - lost+found taken away too, as a test
    /// that lists the root from nothing wants it.
    pub(crate) fn empty_volume() -> Option<Ext4Store<MemDevice>> {
        // Miri (bigendian-fileserver) cannot look at the host or start its tools.
        if cfg!(miri) {
            return None;
        }
        let mkfs = ["/usr/sbin/mkfs.ext4", "/sbin/mkfs.ext4"].into_iter().find(|p| Path::new(p).exists())?;
        let image = Path::new(env!("CARGO_MANIFEST_DIR")).join(alloc::format!("target/ext4-empty-{}-{:?}.img", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_file(&image);
        let ok = Command::new(mkfs).args(["-q", "-F"]).arg(&image).arg("16M").status().unwrap().success();
        assert!(ok, "mkfs.ext4");
        let bytes = std::fs::read(&image).unwrap();
        std::fs::remove_file(&image).unwrap();
        let mut store = Ext4Store::mount(MemDevice(bytes), true).unwrap();
        store.remove("lost+found").unwrap();
        Some(store)
    }

    pub(crate) fn volume_written(write: bool) -> Option<Ext4Store<MemDevice>> {
        // Miri (bigendian-fileserver) cannot look at the host or start its tools.
        if cfg!(miri) {
            return None;
        }
        let mkfs = ["/usr/sbin/mkfs.ext4", "/sbin/mkfs.ext4"].into_iter().find(|p| Path::new(p).exists());
        let Some(mkfs) = mkfs else {
            std::eprintln!("skipped: mkfs.ext4 is not here (sudo apt install e2fsprogs): not tested");
            return None;
        };
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(alloc::format!("target/ext4-store-{}-{:?}", std::process::id(), std::thread::current().id()));
        let tree = dir.join("tree");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(tree.join("docs/deeper")).unwrap();
        std::fs::write(tree.join("hello.txt"), b"hello from the host\n").unwrap();
        std::fs::write(tree.join("docs/deeper/note"), b"a note\n").unwrap();
        std::fs::write(tree.join("big"), alloc::vec![7u8; 50_000]).unwrap();
        std::os::unix::fs::symlink("hello.txt", tree.join("link")).unwrap();
        std::os::unix::fs::symlink("docs/deeper", tree.join("dirlink")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tree.join("hello.txt"), std::fs::Permissions::from_mode(0o640)).unwrap();
        let image = dir.join("v.img");
        let ok = Command::new(mkfs).args(["-q", "-F", "-L", "store", "-d"]).arg(&tree).arg(&image).arg("16M").status().unwrap().success();
        assert!(ok, "mkfs.ext4");
        let bytes = std::fs::read(&image).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        Some(Ext4Store::mount(MemDevice(bytes), write).unwrap())
    }

    fn names(s: &mut Ext4Store<MemDevice>, directory: &str) -> Vec<(String, Kind, u64)> {
        let mut out = Vec::new();
        s.list(directory, 0, &mut |name, kind, size| {
            out.push((String::from(name), kind, size));
            true
        })
        .unwrap();
        out
    }

    #[test]
    fn files_links_and_what_posix_keeps_are_read() {
        let Some(mut s) = volume() else { return };
        assert_eq!(s.label(), "store");
        assert!(s.clean() && !s.has_errors());
        assert!(s.read_only());
        assert!(s.free_bytes() > 0 && s.free_bytes() < s.total_bytes());
        let root = names(&mut s, "");
        let listed: Vec<&str> = root.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(listed, ["big", "dirlink", "docs", "hello.txt", "link", "lost+found"]);
        assert!(root.contains(&(String::from("link"), Kind::Symlink, 9)));
        assert!(root.contains(&(String::from("big"), Kind::File, 50_000)));
        assert!(root.contains(&(String::from("docs"), Kind::Directory, 0)));
        let mut out = [0u8; 64];
        let n = s.read("hello.txt", 0, &mut out).unwrap();
        assert_eq!(&out[..n], b"hello from the host\n");
        assert_eq!(s.read("big", 49_990, &mut out), Ok(10));
        assert_eq!(s.stat("docs/deeper/note"), Ok((Kind::File, 7)));
        // Links: what they say, and where the file service is to follow.
        assert_eq!(s.read_link("link"), Ok(b"hello.txt".to_vec()));
        assert_eq!(s.read_link("hello.txt"), Err(Status::BadRequest));
        assert_eq!(s.read("link", 0, &mut out), Err(Status::Link), "a link is the service's to follow");
        assert_eq!(s.stat("dirlink/note"), Err(Status::NotDirectory));
        assert_eq!(s.find_link("dirlink/note", false), Some((7, b"docs/deeper".to_vec())));
        assert_eq!(s.find_link("link", true), Some((4, b"hello.txt".to_vec())));
        assert_eq!(s.find_link("link", false), None);
        assert_eq!(s.find_link("hello.txt/x", true), None);
        assert_eq!(s.find_link("missing/x", true), None);
        // Modes, owners, times, links.
        let meta = s.metadata("hello.txt").unwrap();
        assert_eq!(meta.mode, 0o640);
        assert_eq!(meta.links, 1);
        assert!(meta.changed > 0);
        assert_eq!(s.metadata("docs").unwrap().links, 3, "a directory: its parent's entry, its own '.', its child's '..'");
        let time = s.time("hello.txt").unwrap();
        assert!(time > 1_600_000_000 * 1_000_000_000);
        assert_eq!(s.stamp("hello.txt").unwrap() >> 16, time / 1_000_000_000);
        assert_eq!(s.stamp("docs"), Ok(0));
        // What is not there, or cannot be.
        assert_eq!(s.stat("missing"), Err(Status::NotFound));
        assert_eq!(s.read("docs", 0, &mut out), Err(Status::IsDirectory));
        assert_eq!(s.read("..", 0, &mut out), Err(Status::BadName));
        assert_eq!(s.list("hello.txt", 0, &mut |_, _, _| true), Err(Status::NotDirectory));
        let mut seen = 0;
        s.list("", 2, &mut |_, _, _| {
            seen += 1;
            false
        })
        .unwrap();
        assert_eq!(seen, 1);
    }

    #[test]
    fn every_change_is_refused() {
        let Some(mut s) = volume() else { return };
        assert_eq!(s.write("hello.txt", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(s.write("new", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(s.write("docs", 0, b"x"), Err(Status::IsDirectory));
        assert_eq!(s.write("..", 0, b"x"), Err(Status::BadName));
        assert_eq!(s.truncate("hello.txt", 0), Err(Status::ReadOnly));
        assert_eq!(s.make_directory("docs"), Err(Status::Exists));
        assert_eq!(s.make_directory("made"), Err(Status::ReadOnly));
        assert_eq!(s.make_directory(""), Err(Status::BadName));
        assert_eq!(s.remove("hello.txt"), Err(Status::ReadOnly));
        assert_eq!(s.remove("missing"), Err(Status::NotFound));
        assert_eq!(s.remove(""), Err(Status::BadName));
        assert_eq!(s.rename("hello.txt", "x"), Err(Status::ReadOnly));
        assert_eq!(s.rename("hello.txt", ".."), Err(Status::BadName));
        assert_eq!(s.touch("hello.txt"), Err(Status::ReadOnly));
        assert_eq!(s.set_mode("hello.txt", 0o600), Err(Status::ReadOnly));
        assert_eq!(s.set_owner("hello.txt", 1, 1), Err(Status::ReadOnly));
        assert_eq!(s.set_times("missing", None, None), Err(Status::NotFound));
        assert_eq!(s.read_only_because(), Some("the disk is read-only"), "mounted not to be written");
    }

    #[test]
    fn changes_are_written_and_e2fsck_finds_them_clean() {
        let Some(mut s) = volume_written(true) else { return };
        assert_eq!(s.read_only_because(), None);
        assert!(!s.read_only());
        s.set_clock(|| 1_765_432_100_000_000_000);
        assert_eq!(s.write("new", 0, b"made by writing"), Ok(15));
        assert_eq!(s.write("new", protocol::APPEND, b", then more"), Ok(26));
        assert_eq!(s.write("hello.txt", 0, b"HELLO"), Ok(20));
        assert_eq!(s.truncate("big", 10), Ok(()));
        assert_eq!(s.stat("big"), Ok((Kind::File, 10)));
        assert_eq!(s.truncate("made by truncate", 3), Ok(()));
        assert_eq!(s.touch("touched"), Ok(()));
        assert_eq!(s.make_directory("made"), Ok(()));
        assert_eq!(s.make_directory("made"), Err(Status::Exists));
        assert_eq!(s.make_directory("missing/made"), Err(Status::NotFound));
        assert_eq!(s.write("docs", 0, b"x"), Err(Status::IsDirectory));
        assert_eq!(s.write("link", 0, b"x"), Err(Status::Link));
        assert_eq!(s.rename("new", "made/new"), Ok(()));
        assert_eq!(s.link("made/new", "made/new again"), Ok(()));
        assert_eq!(s.metadata("made/new").unwrap().links, 2);
        assert_eq!(s.link("docs", "docs again"), Err(Status::IsDirectory));
        assert_eq!(s.rename("docs", "docs/deeper/inside"), Err(Status::IntoItself));
        assert_eq!(s.remove("docs"), Err(Status::NotEmpty));
        assert_eq!(s.remove("docs/deeper/note"), Ok(()));
        assert_eq!(s.remove("docs/deeper"), Ok(()));
        assert_eq!(s.rename("touched", "hello.txt"), Ok(()));
        assert_eq!(s.stat("hello.txt"), Ok((Kind::File, 0)));
        let mut out = [0u8; 64];
        let n = s.read("made/new again", 0, &mut out).unwrap();
        assert_eq!(&out[..n], b"made by writing, then more");
        let listed: Vec<String> = names(&mut s, "").into_iter().map(|e| e.0).collect();
        assert_eq!(listed, ["big", "dirlink", "docs", "hello.txt", "link", "lost+found", "made", "made by truncate"]);
        // Linux's e2fsck finds it all clean.
        let Some(e2fsck) = ["/usr/sbin/e2fsck", "/sbin/e2fsck"].into_iter().find(|p| Path::new(p).exists()) else { return };
        let image = Path::new(env!("CARGO_MANIFEST_DIR")).join(alloc::format!("target/ext4-written-{}.img", std::process::id()));
        std::fs::write(&image, s.into_device().0).unwrap();
        let out = Command::new(e2fsck).args(["-f", "-n"]).arg(&image).output().unwrap();
        std::fs::remove_file(&image).unwrap();
        assert!(out.status.success(), "e2fsck -fn: {}", String::from_utf8_lossy(&out.stdout));
    }

    #[test]
    fn links_modes_owners_and_times_are_set() {
        let Some(mut s) = volume_written(true) else { return };
        s.set_clock(|| 1_765_432_100_000_000_000);
        assert_eq!(s.symlink("fast", b"hello.txt"), Ok(()));
        let long = "docs/deeper/".repeat(8);
        assert_eq!(s.symlink("docs/slow", long.as_bytes()), Ok(()));
        assert_eq!(s.symlink("fast", b"x"), Err(Status::Exists));
        assert_eq!(s.read_link("fast"), Ok(b"hello.txt".to_vec()));
        assert_eq!(s.read_link("docs/slow"), Ok(long.clone().into_bytes()));
        assert_eq!(s.stat("fast"), Ok((Kind::Symlink, 9)));
        assert_eq!(s.find_link("fast", true), Some((4, b"hello.txt".to_vec())));
        assert_eq!(s.set_mode("hello.txt", 0o600), Ok(()));
        assert_eq!(s.set_owner("hello.txt", 1000, 100), Ok(()));
        assert_eq!(s.set_times("hello.txt", Some(1_000_000_000_500), Some(2_000_000_000_250)), Ok(()));
        assert_eq!(s.set_mode("missing", 0o600), Err(Status::NotFound));
        let meta = s.metadata("hello.txt").unwrap();
        assert_eq!((meta.mode, meta.owner, meta.group, meta.accessed), (0o600, 1000, 100, 1_000_000_000_500));
        assert_eq!(s.time("hello.txt"), Ok(2_000_000_000_250));
        assert_eq!(meta.changed, 1_765_432_100_000_000_000);
        assert_eq!(s.touch("big"), Ok(()));
        assert_eq!(s.time("big"), Ok(1_765_432_100_000_000_000));
        assert_eq!(s.remove("fast"), Ok(()));
        assert_eq!(not_clean(s), None);
        // Read only: refused.
        let Some(mut s) = volume() else { return };
        assert_eq!(s.symlink("new", b"x"), Err(Status::ReadOnly));
        assert_eq!(s.symlink("hello.txt", b"x"), Err(Status::Exists));
        assert_eq!(s.set_mode("hello.txt", 0o600), Err(Status::ReadOnly));
    }

    #[test]
    fn attributes_are_kept_as_linux_user_attributes() {
        let Some(mut s) = volume_written(true) else { return };
        use taajfs::format::attribute_type::{INT32, RAW, STRING};
        assert_eq!(s.attributes("hello.txt"), Ok(Vec::new()));
        assert_eq!(s.set_attribute("hello.txt", Attribute::new("rating", INT32, &5i32.to_le_bytes())), Ok(()));
        assert_eq!(s.set_attribute("hello.txt", Attribute::new("comment", STRING, &[b'c'; 300])), Ok(()));
        // Typed when written, raw when read: ext4 keeps no types.
        assert_eq!(
            s.attributes("hello.txt"),
            Ok(alloc::vec![Attribute::new("rating", RAW, &5i32.to_le_bytes()), Attribute::new("comment", RAW, &[b'c'; 300])])
        );
        assert_eq!(s.set_attribute("hello.txt", Attribute::new("rating", INT32, &7i32.to_le_bytes())), Ok(()));
        assert_eq!(s.set_attribute("hello.txt", Attribute::new("rating", INT32, b"bad")), Err(Status::BadRequest));
        assert_eq!(s.set_attribute("hello.txt", Attribute::new("", RAW, b"x")), Err(Status::BadName));
        assert_eq!(s.set_attribute("hello.txt", Attribute::new("huge", RAW, &[0; 4000])), Err(Status::TooBig));
        assert_eq!(s.set_attribute("docs", Attribute::new("x", RAW, b"x")), Err(Status::IsDirectory));
        assert_eq!(s.set_attribute("missing", Attribute::new("x", RAW, b"x")), Err(Status::NotFound));
        assert_eq!(s.remove_attribute("hello.txt", "never"), Err(Status::NoAttribute));
        assert_eq!(s.remove_attribute("hello.txt", "comment"), Ok(()));
        assert_eq!(s.attributes("docs"), Ok(Vec::new()));
        // Through the protocol: ATTR_WRITE, then ATTR_READ.
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let mut data = [0u8; 64];
        let length = protocol::attribute_data(&mut data, "tag", b"blue").unwrap();
        let request = Request { op: protocol::ATTR_WRITE, name: "big", number: u64::from(RAW), data: &data[..length] };
        let n = request.encode(&mut message).unwrap();
        let answer = serve(&mut s, Access::ReadWrite, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok, "{:?}", &reply[..answer]);
        let request = Request { op: protocol::ATTR_READ, name: "big", number: 0, data: b"tag" };
        let n = request.encode(&mut message).unwrap();
        let answer = serve(&mut s, Access::ReadOnly, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok);
        assert!(reply[..answer].ends_with(b"blue"));
        // On the volume, as Linux reads them: user.rating, user.tag.
        let image = s.into_device();
        let mut v = Ext4::mount(MemDevice(image.0.clone())).unwrap();
        let hello = v.lookup("hello.txt").unwrap();
        assert_eq!(v.attribute(hello, USER_ATTRIBUTES, b"rating"), Ok(Some(7i32.to_le_bytes().to_vec())));
        assert_eq!(v.attribute(hello, USER_ATTRIBUTES, b"comment"), Ok(None));
        let big = v.lookup("big").unwrap();
        assert_eq!(v.attribute(big, USER_ATTRIBUTES, b"tag"), Ok(Some(b"blue".to_vec())));
        let s = Ext4Store::mount(image, true).unwrap();
        assert_eq!(not_clean(s), None);
        // Read only: refused.
        let Some(mut s) = volume() else { return };
        assert_eq!(s.set_attribute("hello.txt", Attribute::new("x", RAW, b"x")), Err(Status::ReadOnly));
        assert_eq!(s.remove_attribute("hello.txt", "x"), Err(Status::ReadOnly));
        assert_eq!(s.set_attribute("missing", Attribute::new("x", RAW, b"x")), Err(Status::NotFound));
    }

    #[test]
    fn the_protocol_works_over_ext4() {
        let Some(mut s) = volume() else { return };
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let request = Request { op: protocol::READ, name: "hello.txt", number: 0, data: &[] };
        let n = request.encode(&mut message).unwrap();
        let length = serve(&mut s, Access::ReadOnly, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok, "{:?}", &reply[..length]);
        assert!(reply[..length].windows(19).any(|w| w == b"hello from the host"));
        assert_eq!(status(Error::Checksum("an inode", 9)), Status::DiskError);
        assert_eq!(status(Error::Journal("x")), Status::DiskError);
        assert_eq!(status(Error::ExternalJournal([0; 16])), Status::DiskError);
    }
}
