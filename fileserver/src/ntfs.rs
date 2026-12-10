//! Files on an NTFS volume, read only (TheTaaJ J119): Windows' disks
//! and the sticks and external disks people carry from it, through the
//! same protocol as every other file service, on the `ntfs` crate.
//!
//! Nothing here changes: the store says it is read-only, so every
//! channel to it is (an open to write is refused at once, EROFS), and a
//! change asked for all the same is refused with ReadOnly - or with what
//! another store would say first: NotFound, Exists, IsDirectory.
//!
//! Names are found as Windows finds them: as written, or else in other
//! letters (by the volume's $UpCase). A file's hard links are its names;
//! links with a plain relative target (Windows' symbolic links, ntfs-3g's
//! own) are followed by the file service (`find_link`, J77). Another
//! reparse point (a junction, an absolute link) and an encrypted file are
//! listed as files, and opening one is NotSupported. NTFS keeps no POSIX
//! owners or modes: files show as r--, directories as r-x. A file's stamp
//! is its time changed, to 2^-16 of a second.

use alloc::string::String;
use alloc::vec::Vec;

use ntfs::{Device, Error, Kind as NtfsKind, Ntfs};

use crate::protocol::{self, FileMeta, Kind, Status};
use crate::{valid_directory, valid_path, Store};

pub struct NtfsStore<D: Device> {
    volume: Ntfs<D>,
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
    /// Mounts the NTFS volume on `device`; the error says why not (a
    /// hibernated Windows, a log not clean, damage).
    pub fn mount(device: D) -> Result<NtfsStore<D>, Error> {
        Ok(NtfsStore { volume: Ntfs::mount(device)? })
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
        true
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        let stat = self.stat_of(path)?;
        if stat.kind == NtfsKind::Directory {
            return Ok(0);
        }
        let ns = stat.modified;
        Ok(((ns / 1_000_000_000) << 16) | ((ns % 1_000_000_000) >> 14))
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
        Err(self.refuse_existing(path))
    }

    fn set_owner(&mut self, path: &str, _owner: u32, _group: u32) -> Result<(), Status> {
        Err(self.refuse_existing(path))
    }

    fn set_times(&mut self, path: &str, _accessed: Option<u64>, _modified: Option<u64>) -> Result<(), Status> {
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
        Err(self.refuse_existing(name))
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        if !valid_path(path) {
            return Err(Status::BadName);
        }
        Err(match self.stat_of(path) {
            Ok(_) => Status::Exists,
            Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        })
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

    fn write(&mut self, name: &str, _offset: u64, _data: &[u8]) -> Result<u64, Status> {
        Err(self.refuse(name))
    }

    fn truncate(&mut self, name: &str, _length: u64) -> Result<(), Status> {
        Err(self.refuse(name))
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        Err(self.refuse_existing(name))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        if !valid_path(from) || !valid_path(to) {
            return Err(Status::BadName);
        }
        Err(self.refuse_existing(from))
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
        if ["mkntfs", "ntfs-3g", "fusermount"].iter().any(|t| tool(t).is_none()) || !Path::new("/dev/fuse").exists() {
            std::eprintln!("mkntfs, ntfs-3g or FUSE is not here: not tested");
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
        assert!(Command::new(tool("fusermount").unwrap()).arg("-u").arg(&m).status().unwrap().success());
        let bytes = std::fs::read(&image).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        Some(NtfsStore::mount(MemDevice(bytes)).unwrap())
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
