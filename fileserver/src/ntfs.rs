//! Files on an NTFS volume (TheTaaJ J119): Windows' disks and the
//! sticks and external disks people carry from it, through the same
//! protocol as every other file service, on the `ntfs` crate.
//!
//! **Written** (ntfs-2, -3, -4) when mounted so and the volume is clean:
//! files' bytes, in place and past their end; files cut and grown; files
//! and directories made, removed and renamed (a file with hard links one
//! name at a time). What the crate does not write - a compressed, sparse
//! or encrypted file, a file or directory whose attributes are in more
//! than one record - is NotSupported, and nothing changes; a new name
//! when $MFT has no free record (it is not grown) is Full. Modes, owners and times asked for
//! are taken and kept nowhere, as on FAT: NTFS keeps no POSIX ones. A
//! change is flushed at once, or at the end of a group the request loop
//! holds (`hold`, `commit_held`).
//!
//! **Read only** when mounted so (the disk is read-only), or when the
//! volume is marked dirty (`read_only_because` says which): the store
//! says it is read-only, so every channel to it is (an open to write is
//! refused at once, EROFS), and a change asked for all the same is
//! refused with ReadOnly - or with what another store would say first:
//! NotFound, Exists, IsDirectory.
//!
//! Names are found as Windows finds them: as written, or else in other
//! letters (by the volume's $UpCase). A file's hard links are its names;
//! links with a plain relative target (Windows' symbolic links, ntfs-3g's
//! own) are followed by the file service (`find_link`, J77). Another
//! reparse point (a junction, an absolute link) and an encrypted file are
//! listed as files, and opening one is NotSupported. NTFS keeps no POSIX
//! owners or modes: files show as r--, directories as r-x. A file's stamp
//! is its time changed, to 2^-16 of a second.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use ntfs::{Device, Error, Kind as NtfsKind, Ntfs};

use crate::protocol::{self, FileMeta, Kind, Status};
use crate::{valid_directory, valid_path, Store};

pub struct NtfsStore<D: Device> {
    volume: Ntfs<D>,
    /// Why nothing is written, if it is not.
    read_only_because: Option<&'static str>,
    /// Stamps given here, by record: past the volume's own, always
    /// growing.
    stamps: BTreeMap<u64, u64>,
    last_stamp: u64,
    clock: fn() -> u64,
    /// In a group the request loop commits at its end.
    held: bool,
}

fn no_clock() -> u64 {
    0
}

/// A time, in nanoseconds since 1970, as a stamp: seconds, then 2^-16
/// of one.
fn stamp_of(ns: u64) -> u64 {
    ((ns / 1_000_000_000) << 16) | ((ns % 1_000_000_000) >> 14)
}

fn status(error: Error) -> Status {
    match error {
        Error::NotFound => Status::NotFound,
        Error::NotDirectory => Status::NotDirectory,
        Error::IsDirectory => Status::IsDirectory,
        Error::NotLink => Status::BadRequest,
        Error::Name => Status::BadName,
        Error::Unsupported(_) => Status::NotSupported,
        Error::Device(_) | Error::NotNtfs(_) | Error::Hibernated | Error::Unclean | Error::Corrupt(_) | Error::Torn(..) => Status::DiskError,
        Error::ReadOnly(_) => Status::ReadOnly,
        Error::NotWritten(_) => Status::NotSupported,
        Error::Full => Status::Full,
        Error::Exists => Status::Exists,
        Error::NotEmpty => Status::NotEmpty,
        Error::IntoItself => Status::IntoItself,
    }
}

fn kind(kind: NtfsKind) -> Kind {
    match kind {
        NtfsKind::Directory => Kind::Directory,
        NtfsKind::Symlink => Kind::Symlink,
        NtfsKind::File | NtfsKind::Reparse => Kind::File,
    }
}

impl<D: Device> NtfsStore<D> {
    /// Mounts the NTFS volume on `device` - written, if `write` and the
    /// volume may be (see `read_only_because`); the error says why not
    /// (a hibernated Windows, a log not clean, damage).
    pub fn mount(device: D, write: bool) -> Result<NtfsStore<D>, Error> {
        let volume = Ntfs::mount(device)?;
        let read_only_because = if write { volume.read_only_because() } else { Some("the disk is read-only") };
        Ok(NtfsStore { volume, read_only_because, stamps: BTreeMap::new(), last_stamp: 0, clock: no_clock, held: false })
    }

    /// Why it is read-only; None if it is written.
    pub fn read_only_because(&self) -> Option<&'static str> {
        self.read_only_because
    }

    /// Where the time comes from: nanoseconds since 1970.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = clock;
        self.volume.set_clock(clock);
    }

    fn writable(&self) -> bool {
        self.read_only_because.is_none()
    }

    /// A new stamp for record `record`: past every one given, past the
    /// time, and past the one its time on the volume gave it.
    fn changed(&mut self, record: u64) {
        let now = ((self.clock)() / 1_000_000_000) << 16;
        let before = match self.stamps.get(&record) {
            Some(&stamp) => stamp,
            None => self.volume.stat(record).map_or(0, |stat| stamp_of(stat.modified)),
        };
        self.last_stamp = (self.last_stamp + 1).max(now).max(before + 1);
        self.stamps.insert(record, self.last_stamp);
    }

    /// A change made: on the disk, unless the request loop commits a
    /// group later.
    fn done<T>(&mut self, result: Result<T, Status>) -> Result<T, Status> {
        if !self.held {
            self.volume.flush().map_err(status)?;
        }
        result
    }

    /// The directory a path is in, and its last name.
    fn parent_of<'a>(&mut self, path: &'a str) -> Result<(u64, &'a str), Status> {
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
        let record = self.record(directory)?;
        Ok((record, name))
    }

    /// The file at `path`, made (empty) if it is not there.
    fn file(&mut self, path: &str) -> Result<u64, Status> {
        match self.record(path) {
            Ok(record) => Ok(record),
            Err(Status::NotFound) => {
                let (parent, name) = self.parent_of(path)?;
                self.volume.create(parent, name).map_err(status)
            }
            Err(status) => Err(status),
        }
    }

    pub fn label(&self) -> &str {
        self.volume.label()
    }

    /// Whether the volume is marked dirty (chkdsk wanted).
    pub fn dirty(&self) -> bool {
        self.volume.dirty()
    }

    pub fn free_bytes(&mut self) -> u64 {
        self.volume.free_clusters().unwrap_or(0) * self.volume.cluster_size()
    }

    pub fn total_bytes(&self) -> u64 {
        self.volume.clusters() * self.volume.cluster_size()
    }

    pub fn into_device(self) -> D {
        self.volume.into_device()
    }

    fn record(&mut self, path: &str) -> Result<u64, Status> {
        if !valid_directory(path) {
            return Err(Status::BadName);
        }
        self.volume.lookup(path).map_err(status)
    }

    fn stat_of(&mut self, path: &str) -> Result<ntfs::Stat, Status> {
        let record = self.record(path)?;
        self.volume.stat(record).map_err(status)
    }

    fn refuse(&mut self, path: &str) -> Status {
        if !valid_path(path) {
            return Status::BadName;
        }
        match self.stat_of(path) {
            Ok(stat) if stat.kind == NtfsKind::Directory => Status::IsDirectory,
            Ok(_) | Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        }
    }

    fn refuse_existing(&mut self, path: &str) -> Status {
        match self.stat_of(path) {
            Ok(_) => Status::ReadOnly,
            Err(status) => status,
        }
    }
}

impl<D: Device> Store for NtfsStore<D> {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        let record = self.record(directory)?;
        let entries = self.volume.list(record).map_err(status)?;
        // A name of up to 255 UTF-16 units can be longer than 255 bytes
        // in UTF-8 (J118): no request can name it, and a listing's entry
        // could not hold it. Left out - before `from` counts.
        for entry in entries.iter().filter(|e| e.name.len() <= protocol::COMPONENT_MAX).skip(from) {
            let size = match entry.kind {
                NtfsKind::Directory | NtfsKind::Reparse => 0,
                // A link's size is its target's, as on every store.
                NtfsKind::Symlink => self.volume.read_link(entry.record).map_err(status)?.len() as u64,
                NtfsKind::File => self.volume.stat(entry.record).map_err(status)?.size,
            };
            if !each(&entry.name, kind(entry.kind), size) {
                break;
            }
        }
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        let stat = self.stat_of(path)?;
        Ok(match stat.kind {
            NtfsKind::Directory => (Kind::Directory, 0),
            NtfsKind::Reparse => (Kind::File, 0),
            NtfsKind::Symlink => (Kind::Symlink, self.volume.read_link(stat.record).map_err(status)?.len() as u64),
            NtfsKind::File => (Kind::File, stat.size),
        })
    }

    fn read_only(&self) -> bool {
        !self.writable()
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        let stat = self.stat_of(path)?;
        if stat.kind == NtfsKind::Directory {
            return Ok(0);
        }
        if let Some(&stamp) = self.stamps.get(&stat.record) {
            return Ok(stamp);
        }
        Ok(stamp_of(stat.modified))
    }

    fn time(&mut self, path: &str) -> Result<u64, Status> {
        Ok(self.stat_of(path)?.modified)
    }

    fn metadata(&mut self, path: &str) -> Result<FileMeta, Status> {
        let stat = self.stat_of(path)?;
        let meta = FileMeta::default_for(kind(stat.kind));
        let mode = match stat.kind {
            NtfsKind::Directory => 0o555,
            NtfsKind::Symlink => 0o777,
            _ => 0o444,
        };
        Ok(FileMeta { mode, changed: stat.changed, accessed: stat.accessed, links: u32::from(stat.links.max(1)), ..meta })
    }

    fn set_mode(&mut self, path: &str, _mode: u16) -> Result<(), Status> {
        if self.writable() {
            return self.stat_of(path).map(|_| ());
        }
        Err(self.refuse_existing(path))
    }

    fn set_owner(&mut self, path: &str, _owner: u32, _group: u32) -> Result<(), Status> {
        if self.writable() {
            return self.stat_of(path).map(|_| ());
        }
        Err(self.refuse_existing(path))
    }

    /// The volume's own time stamps are not written here yet, so a time
    /// given is NotSupported (libc-conf-1): never a yes that changes
    /// nothing, which a program would read back as a lie. Nothing given:
    /// yes. Read-only: refused as every change is.
    fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status> {
        if self.writable() {
            self.stat_of(path)?;
            if accessed.is_none() && modified.is_none() {
                return Ok(());
            }
            return Err(Status::NotSupported);
        }
        Err(self.refuse_existing(path))
    }

    fn read_link(&mut self, path: &str) -> Result<Vec<u8>, Status> {
        let record = self.record(path)?;
        self.volume.read_link(record).map_err(|e| match e {
            Error::Unsupported(_) | Error::NotLink => Status::BadRequest,
            other => status(other),
        })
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
            let record = self.volume.lookup(&prefix).ok()?;
            match self.volume.stat(record).ok()?.kind {
                NtfsKind::Symlink => return self.volume.read_link(record).ok().map(|target| (prefix.len(), target)),
                NtfsKind::Directory => {}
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
        let result = self.file(name);
        if let Ok(record) = result {
            self.changed(record);
        }
        self.done(result.map(drop))
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        if !valid_path(path) {
            return Err(Status::BadName);
        }
        match self.stat_of(path) {
            Ok(_) => Err(Status::Exists),
            Err(Status::NotFound) if self.writable() => {
                let (parent, name) = self.parent_of(path)?;
                let result = self.volume.make_directory(parent, name).map(drop).map_err(status);
                self.done(result)
            }
            Err(Status::NotFound) => Err(Status::ReadOnly),
            Err(status) => Err(status),
        }
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        let record = self.record(name)?;
        if self.volume.stat(record).map_err(status)?.kind == NtfsKind::Symlink {
            return Err(Status::Link);
        }
        self.volume.read(record, offset, out).map_err(status)
    }

    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        if !self.writable() {
            return Err(self.refuse(name));
        }
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        let record = self.file(name)?;
        let stat = self.volume.stat(record).map_err(status)?;
        if stat.kind == NtfsKind::Directory {
            return Err(Status::IsDirectory);
        }
        let start = if offset == protocol::APPEND { stat.size } else { offset };
        // The file's size after, as every store answers.
        let result = self.volume.write(record, start, data).map_err(status).map(|()| stat.size.max(start + data.len() as u64));
        if result.is_ok() {
            self.changed(record);
        }
        self.done(result)
    }

    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        if !self.writable() {
            return Err(self.refuse(name));
        }
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        // Made if it is not there, as every store does.
        let record = self.file(name)?;
        let result = self.volume.truncate(record, length).map_err(status);
        if result.is_ok() {
            self.changed(record);
        }
        self.done(result)
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        if !self.writable() {
            return Err(self.refuse_existing(name));
        }
        let record = self.record(name)?;
        let (parent, leaf) = self.parent_of(name)?;
        let stat = self.volume.stat(record).map_err(status)?;
        let directory = stat.kind == NtfsKind::Directory;
        let result = if directory { self.volume.remove_directory(parent, leaf) } else { self.volume.remove(parent, leaf) }.map_err(status);
        if result.is_ok() {
            self.forget_name(record, stat.links);
        }
        self.done(result)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        if !valid_path(from) || !valid_path(to) {
            return Err(Status::BadName);
        }
        if !self.writable() {
            return Err(self.refuse_existing(from));
        }
        let result = self.rename_over(from, to);
        self.done(result)
    }

    fn hold(&mut self) {
        self.held = true;
    }

    fn commit_held(&mut self) -> Result<(), Status> {
        self.held = false;
        self.volume.flush().map_err(status)
    }
}

impl<D: Device> NtfsStore<D> {
    /// `from` given the name `to`, what is there first removed as POSIX
    /// says: a file over a file, a directory over an empty directory.
    /// One of record `record`'s names gone, of the `links` it had: its
    /// stamp forgotten with its last, moved on while others are left.
    fn forget_name(&mut self, record: u64, links: u16) {
        if links > 1 {
            self.changed(record);
        } else {
            self.stamps.remove(&record);
        }
    }

    fn rename_over(&mut self, from: &str, to: &str) -> Result<(), Status> {
        let moving = self.record(from)?;
        let moving_directory = self.volume.stat(moving).map_err(status)?.kind == NtfsKind::Directory;
        let (from_parent, from_name) = self.parent_of(from)?;
        let (to_parent, to_name) = self.parent_of(to)?;
        match self.record(to) {
            // The same file (its name in other letters, or another of its
            // names: then nothing changes, as POSIX has it).
            Ok(there) if there == moving => {}
            Ok(there) => {
                let there_stat = self.volume.stat(there).map_err(status)?;
                match (moving_directory, there_stat.kind == NtfsKind::Directory) {
                    (false, true) => return Err(Status::IsDirectory),
                    (true, false) => return Err(Status::NotDirectory),
                    (true, true) => self.volume.remove_directory(to_parent, to_name).map_err(status)?,
                    (false, false) => self.volume.remove(to_parent, to_name).map_err(status)?,
                }
                self.forget_name(there, there_stat.links);
            }
            Err(Status::NotFound) => {}
            Err(status) => return Err(status),
        }
        self.volume.rename(from_parent, from_name, to_parent, to_name).map_err(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{self, Request, MESSAGE_MAX};
    use crate::{serve, Access};
    use ntfs::MemDevice;
    use std::path::Path;
    use std::process::Command;

    fn tool(name: &str) -> Option<std::path::PathBuf> {
        ["/usr/sbin", "/sbin", "/usr/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.exists())
    }

    /// A volume mkntfs makes and ntfs-3g fills; None (and said) if they or
    /// FUSE are not here.
    fn volume() -> Option<NtfsStore<MemDevice>> {
        // Miri (bigendian-fileserver) cannot look at the host or start its tools.
        if cfg!(miri) {
            return None;
        }
        if ["mkntfs", "ntfs-3g", "fusermount"].iter().any(|t| tool(t).is_none()) || !Path::new("/dev/fuse").exists() {
            std::eprintln!("skipped: mkntfs, ntfs-3g or FUSE is not here (sudo apt install ntfs-3g fuse3): not tested");
            return None;
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(alloc::format!("target/ntfs-store-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        let m = dir.join("m");
        std::fs::create_dir_all(&m).unwrap();
        let image = dir.join("v.img");
        std::fs::File::create(&image).unwrap().set_len(8 << 20).unwrap();
        assert!(Command::new(tool("mkntfs").unwrap()).args(["-F", "-Q", "-q", "-L", "store"]).arg(&image).status().unwrap().success());
        assert!(Command::new(tool("ntfs-3g").unwrap()).arg(&image).arg(&m).status().unwrap().success());
        std::fs::create_dir_all(m.join("docs/deeper")).unwrap();
        std::fs::write(m.join("hello.txt"), b"hello from the host\n").unwrap();
        std::fs::write(m.join("docs/deeper/note"), b"a note\n").unwrap();
        std::fs::write(m.join("big"), alloc::vec![7u8; 50_000]).unwrap();
        std::os::unix::fs::symlink("hello.txt", m.join("link")).unwrap();
        std::os::unix::fs::symlink("docs/deeper", m.join("dirlink")).unwrap();
        std::fs::hard_link(m.join("hello.txt"), m.join("also hello")).unwrap();
        crate::long_names::unmount(&m);
        let bytes = std::fs::read(&image).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        Some(NtfsStore::mount(MemDevice(bytes), false).unwrap())
    }

    fn names(s: &mut NtfsStore<MemDevice>, directory: &str) -> Vec<(String, Kind, u64)> {
        let mut out = Vec::new();
        s.list(directory, 0, &mut |name, kind, size| {
            out.push((String::from(name), kind, size));
            true
        })
        .unwrap();
        out
    }

    fn contents(s: &mut NtfsStore<MemDevice>, path: &str) -> Vec<u8> {
        let mut out = alloc::vec![0u8; 200_000];
        let n = s.read(path, 0, &mut out).unwrap();
        out.truncate(n);
        out
    }

    #[test]
    fn files_are_written_made_cut_and_removed() {
        let Some(s) = volume() else { return };
        let mut s = NtfsStore::mount(s.into_device(), true).unwrap();
        assert_eq!(s.read_only_because(), None);
        assert!(!s.read_only());
        let stamp = s.stamp("hello.txt").unwrap();
        // In place, appended, past the end.
        assert_eq!(s.write("hello.txt", 0, b"HELLO"), Ok(20), "the size after, not the bytes written");
        assert_eq!(s.write("hello.txt", protocol::APPEND, b"more\n"), Ok(25), "the size after");
        assert_eq!(contents(&mut s, "hello.txt"), b"HELLO from the host\nmore\n");
        assert_eq!(contents(&mut s, "also hello"), b"HELLO from the host\nmore\n", "a hard link is the same file");
        assert!(s.stamp("hello.txt").unwrap() > stamp);
        // Made by a write, by touch; cut; grown.
        assert_eq!(s.write("docs/new file", 0, &[3u8; 9000]), Ok(9000));
        s.touch("docs/deeper/empty").unwrap();
        assert_eq!(s.stat("docs/deeper/empty"), Ok((Kind::File, 0)));
        s.truncate("big", 10).unwrap();
        assert_eq!(contents(&mut s, "big"), [7u8; 10]);
        s.truncate("big", 20).unwrap();
        assert_eq!(contents(&mut s, "big"), [&[7u8; 10][..], &[0u8; 10]].concat());
        // Removed; then gone.
        s.remove("docs/deeper/note").unwrap();
        assert_eq!(s.stat("docs/deeper/note"), Err(Status::NotFound));
        // Directories made and removed; renames (ntfs-3).
        s.make_directory("newdir").unwrap();
        s.write("newdir/in it", 0, b"x").unwrap();
        assert_eq!(s.remove("newdir"), Err(Status::NotEmpty));
        s.rename("newdir/in it", "moved out").unwrap();
        s.remove("newdir").unwrap();
        assert_eq!(s.stat("newdir"), Err(Status::NotFound));
        s.rename("big", "bigger").unwrap();
        assert_eq!(s.stat("big"), Err(Status::NotFound));
        s.rename("bigger", "BIG").unwrap();
        s.write("victim", 0, b"replaced").unwrap();
        s.rename("moved out", "victim").unwrap();
        assert_eq!(contents(&mut s, "victim"), b"x");
        assert_eq!(s.rename("docs", "victim"), Err(Status::NotDirectory));
        assert_eq!(s.rename("victim", "docs"), Err(Status::IsDirectory));
        assert_eq!(s.rename("docs", "docs/deeper/inside"), Err(Status::IntoItself));
        // Hard links (ntfs-4): renamed onto another of its own names,
        // nothing changes; one name removed, the file stays by the other.
        s.rename("hello.txt", "also hello").unwrap();
        assert_eq!(contents(&mut s, "hello.txt"), contents(&mut s, "also hello"));
        let before = s.stamp("hello.txt").unwrap();
        s.remove("also hello").unwrap();
        assert_eq!(s.stat("also hello"), Err(Status::NotFound));
        assert_eq!(contents(&mut s, "hello.txt"), b"HELLO from the host\nmore\n");
        assert!(s.stamp("hello.txt").unwrap() > before, "its stamp moves on");
        assert_eq!(s.make_directory("docs"), Err(Status::Exists));
        // Modes, owners and times: taken, kept nowhere.
        assert_eq!(s.set_mode("big", 0o600), Ok(()));
        assert_eq!(s.set_owner("big", 1, 1), Ok(()));
        assert_eq!(s.set_times("big", Some(1), None), Err(Status::NotSupported), "no time written: not a quiet yes");
        assert_eq!(s.set_times("big", None, None), Ok(()));
        assert_eq!(s.set_mode("nothing", 0o600), Err(Status::NotFound));
        // What is not a file, or not there, or not a name.
        assert_eq!(s.write("docs", 0, b"x"), Err(Status::IsDirectory));
        // Cutting a file that is not there makes it (the client's `write`
        // cuts first, then writes).
        assert_eq!(s.truncate("made by a cut", 0), Ok(()));
        assert_eq!(s.stat("made by a cut"), Ok((Kind::File, 0)));
        assert_eq!(s.truncate("no/such/dir", 0), Err(Status::NotFound));
        assert_eq!(s.remove("nothing"), Err(Status::NotFound));
        assert_eq!(s.rename("nothing", "x"), Err(Status::NotFound));
        assert_eq!(s.write("no/such/dir/file", 0, b"x"), Err(Status::NotFound));
        assert_eq!(s.touch("bad:name"), Err(Status::BadName));
        assert_eq!(s.write("", 0, b"x"), Err(Status::BadName));
        // touch of a file that is there: its stamp moves on, its bytes
        // stay.
        let before = s.stamp("big").unwrap();
        s.touch("big").unwrap();
        assert!(s.stamp("big").unwrap() > before);
        assert_eq!(contents(&mut s, "big").len(), 20);
        // A group: written as it goes, flushed at its end.
        s.hold();
        assert_eq!(s.write("held", 0, b"in a group"), Ok(10));
        s.commit_held().unwrap();
        assert_eq!(contents(&mut s, "held"), b"in a group");
        // Mounted again: all of it there.
        let mut again = NtfsStore::mount(s.into_device(), true).unwrap();
        assert_eq!(contents(&mut again, "docs/new file"), [3u8; 9000]);
        assert_eq!(contents(&mut again, "hello.txt"), b"HELLO from the host\nmore\n");
        assert_eq!(again.stat("docs/deeper/note"), Err(Status::NotFound));
    }

    #[test]
    fn files_links_and_hard_links_are_read() {
        let Some(mut s) = volume() else { return };
        assert_eq!(s.label(), "store");
        assert!(!s.dirty() && s.read_only());
        assert!(s.free_bytes() > 0 && s.free_bytes() < s.total_bytes());
        let root = names(&mut s, "");
        let listed: Vec<&str> = root.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(listed, ["also hello", "big", "dirlink", "docs", "hello.txt", "link"]);
        assert!(root.contains(&(String::from("link"), Kind::Symlink, 9)), "{root:?}");
        assert_eq!(s.stat("dirlink"), Ok((Kind::Symlink, 11)));
        let mut out = [0u8; 64];
        let n = s.read("hello.txt", 0, &mut out).unwrap();
        assert_eq!(&out[..n], b"hello from the host\n");
        let n = s.read("ALSO HELLO", 0, &mut out).unwrap();
        assert_eq!(&out[..n], b"hello from the host\n", "a hard link, in other letters");
        assert_eq!(s.metadata("hello.txt").unwrap().links, 2);
        assert_eq!(s.metadata("hello.txt").unwrap().mode, 0o444);
        assert_eq!(s.metadata("docs").unwrap().mode, 0o555);
        assert_eq!(s.read("big", 49_990, &mut out), Ok(10));
        assert_eq!(s.read_link("link"), Ok(b"hello.txt".to_vec()));
        assert_eq!(s.read("link", 0, &mut out), Err(Status::Link));
        assert_eq!(s.read_link("hello.txt"), Err(Status::BadRequest));
        assert_eq!(s.stat("dirlink/note"), Err(Status::NotDirectory));
        assert_eq!(s.find_link("dirlink/note", false), Some((7, b"docs/deeper".to_vec())));
        assert_eq!(s.find_link("hello.txt/x", true), None);
        assert!(s.time("hello.txt").unwrap() > 1_600_000_000 * 1_000_000_000);
        assert_eq!(s.stamp("docs"), Ok(0));
        assert_eq!(s.stat("missing"), Err(Status::NotFound));
        assert_eq!(s.read("docs", 0, &mut out), Err(Status::IsDirectory));
        assert_eq!(s.read("..", 0, &mut out), Err(Status::BadName));
    }

    #[test]
    fn every_change_is_refused_and_the_protocol_reads() {
        let Some(mut s) = volume() else { return };
        assert_eq!(s.write("hello.txt", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(s.write("new", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(s.write("docs", 0, b"x"), Err(Status::IsDirectory));
        assert_eq!(s.truncate("hello.txt", 0), Err(Status::ReadOnly));
        assert_eq!(s.make_directory("docs"), Err(Status::Exists));
        assert_eq!(s.make_directory("made"), Err(Status::ReadOnly));
        assert_eq!(s.remove("hello.txt"), Err(Status::ReadOnly));
        assert_eq!(s.remove("missing"), Err(Status::NotFound));
        assert_eq!(s.rename("hello.txt", "x"), Err(Status::ReadOnly));
        assert_eq!(s.touch("hello.txt"), Err(Status::ReadOnly));
        assert_eq!(s.set_mode("hello.txt", 0o600), Err(Status::ReadOnly));
        assert_eq!(s.set_owner("hello.txt", 1, 1), Err(Status::ReadOnly));
        assert_eq!(s.set_times("missing", None, None), Err(Status::NotFound));
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let request = Request { op: protocol::READ, name: "hello.txt", number: 0, data: &[] };
        let n = request.encode(&mut message).unwrap();
        let length = serve(&mut s, Access::ReadOnly, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok, "{:?}", &reply[..length]);
        assert_eq!(status(Error::Unsupported("an encrypted file")), Status::NotSupported);
        assert_eq!(status(Error::Hibernated), Status::DiskError);
    }
}
