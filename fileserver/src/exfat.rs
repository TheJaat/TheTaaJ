//! Files on an exFAT volume, read only (TheTaaJ J119): a stick or an SD
//! card of more than 32 GiB, as they come - through the same protocol as
//! every other file service, on the fat crate's reader (fat::ExFat).
//!
//! Nothing here changes: the store says it is read-only, so every
//! channel to it is (an open to write is refused at once, EROFS), and a
//! change asked for all the same is refused with ReadOnly - or with what
//! another store would say first: NotFound, Exists, IsDirectory.
//!
//! As on FAT, names are found without regard to case (by the volume's
//! own up-case table), and a file's stamp is its time - exFAT keeps it
//! to the second - shifted up 16 bits: nothing changes it while this
//! service runs.

use alloc::vec::Vec;

use fat::{ExEntry, ExFat, Error, Sectors};

use crate::protocol::{FileMeta, Kind, Status};
use crate::{valid_directory, valid_path, Store};

pub struct ExFatStore<D: Sectors> {
    volume: ExFat<D>,
}

fn status(error: Error) -> Status {
    match error {
        Error::NotFound => Status::NotFound,
        Error::NotDirectory => Status::NotDirectory,
        Error::IsDirectory => Status::IsDirectory,
        Error::Name => Status::BadName,
        // (What only a writer meets.)
        Error::Exists | Error::NotEmpty | Error::Full | Error::TooBig | Error::IntoItself => Status::ReadOnly,
        Error::Device(_) | Error::Corrupt(_) | Error::NotFat(_) => Status::DiskError,
    }
}

fn kind(entry: &ExEntry) -> Kind {
    if entry.directory { Kind::Directory } else { Kind::File }
}

impl<D: Sectors> ExFatStore<D> {
    /// Mounts the exFAT volume on `device`; the error says why not.
    pub fn mount(device: D) -> Result<ExFatStore<D>, Error> {
        Ok(ExFatStore { volume: ExFat::mount(device)? })
    }

    pub fn label(&self) -> &str {
        self.volume.label()
    }

    /// Whether it was not put away cleanly: what it holds may be partly
    /// written.
    pub fn dirty(&self) -> bool {
        self.volume.dirty()
    }

    pub fn free_bytes(&mut self) -> u64 {
        u64::from(self.volume.free_clusters().unwrap_or(0)) * self.volume.cluster_bytes()
    }

    pub fn total_bytes(&self) -> u64 {
        u64::from(self.volume.clusters()) * self.volume.cluster_bytes()
    }

    pub fn into_device(self) -> D {
        self.volume.into_device()
    }

    fn find(&mut self, path: &str) -> Result<ExEntry, Status> {
        if !valid_directory(path) {
            return Err(Status::BadName);
        }
        self.volume.find(path).map_err(status)
    }

    /// A change asked for at `path`: refused, saying why as the other
    /// stores would.
    fn refuse(&mut self, path: &str) -> Status {
        if !valid_path(path) {
            return Status::BadName;
        }
        match self.find(path) {
            Ok(entry) if entry.directory => Status::IsDirectory,
            Ok(_) | Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        }
    }

    /// `path` must name something; if it does, it cannot be changed.
    fn refuse_existing(&mut self, path: &str) -> Status {
        match self.find(path) {
            Ok(_) => Status::ReadOnly,
            Err(status) => status,
        }
    }
}

impl<D: Sectors> Store for ExFatStore<D> {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        if !valid_directory(directory) {
            return Err(Status::BadName);
        }
        let mut entries: Vec<ExEntry> = self.volume.list(directory).map_err(status)?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in entries.iter().skip(from) {
            let size = if entry.directory { 0 } else { entry.size };
            if !each(&entry.name, kind(entry), size) {
                break;
            }
        }
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        let entry = self.find(path)?;
        Ok(if entry.directory { (Kind::Directory, 0) } else { (Kind::File, entry.size) })
    }

    fn read_only(&self) -> bool {
        true
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        let entry = self.find(path)?;
        Ok(if entry.directory { 0 } else { entry.modified << 16 })
    }

    fn time(&mut self, path: &str) -> Result<u64, Status> {
        let entry = self.find(path)?;
        Ok(entry.modified * 1_000_000_000)
    }

    /// Nothing here can be written: files r--, directories r-x.
    fn metadata(&mut self, path: &str) -> Result<FileMeta, Status> {
        let entry = self.find(path)?;
        let mode = if entry.directory { 0o555 } else { 0o444 };
        Ok(FileMeta { mode, ..FileMeta::default_for(kind(&entry)) })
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

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        Err(self.refuse_existing(name))
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        if !valid_path(path) {
            return Err(Status::BadName);
        }
        Err(match self.find(path) {
            Ok(_) => Status::Exists,
            Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        })
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        if !valid_path(name) {
            return Err(Status::BadName);
        }
        let entry = self.find(name)?;
        self.volume.read_entry(&entry, offset, out).map_err(status)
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
    use crate::protocol::{self, Request, APPEND, MESSAGE_MAX};
    use crate::{serve, Access};
    use alloc::string::String;
    use fat::exfat::make::{dir, file, Builder, Layout, STAMP_UNIX};
    use fat::MemDisk;

    fn lines() -> Vec<u8> {
        (0..3000).flat_map(|n| alloc::format!("line {n:04}\n").into_bytes()).collect()
    }

    /// A volume of 512-byte sectors and 1 KiB clusters, so the big
    /// files span many - one with its clusters apart.
    fn store() -> ExFatStore<MemDisk> {
        let root = [
            file("hello.txt", b"hello from the host\n".to_vec(), Layout::Contiguous),
            file("Big.txt", lines(), Layout::Fragmented),
            file("empty", Vec::new(), Layout::Chained),
            dir("dir", alloc::vec![file("note.txt", b"a note\n".to_vec(), Layout::Chained), dir("inner", Vec::new())]),
        ];
        let mut builder = Builder::new(9, 1, 400);
        builder.label = "TAAJ";
        let image = builder.image(&root);
        let mut disk = MemDisk::new(image.len() as u64 / 512);
        disk.bytes.copy_from_slice(&image);
        ExFatStore::mount(disk).unwrap()
    }

    fn contents(s: &mut ExFatStore<MemDisk>, name: &str) -> Vec<u8> {
        let mut data = alloc::vec![0u8; s.size(name).unwrap() as usize];
        let n = s.read(name, 0, &mut data).unwrap();
        data.truncate(n);
        data
    }

    fn listing(s: &mut ExFatStore<MemDisk>, directory: &str, from: usize) -> Vec<(String, Kind, u64)> {
        let mut out = Vec::new();
        s.list(directory, from, &mut |name, kind, size| {
            out.push((String::from(name), kind, size));
            true
        })
        .unwrap();
        out
    }

    #[test]
    fn files_are_listed_and_read() {
        let mut s = store();
        assert_eq!(s.label(), "TAAJ");
        assert!(!s.dirty());
        assert_eq!(
            listing(&mut s, "", 0),
            [
                (String::from("Big.txt"), Kind::File, 30000),
                (String::from("dir"), Kind::Directory, 0),
                (String::from("empty"), Kind::File, 0),
                (String::from("hello.txt"), Kind::File, 20),
            ]
        );
        assert_eq!(listing(&mut s, "dir", 1), [(String::from("note.txt"), Kind::File, 7)]);
        assert_eq!(contents(&mut s, "hello.txt"), b"hello from the host\n");
        assert_eq!(contents(&mut s, "big.TXT"), lines(), "names in any case");
        assert_eq!(contents(&mut s, "dir/NOTE.txt"), b"a note\n");
        assert_eq!(contents(&mut s, "empty"), b"");
        // From the middle, across clusters, and past the end.
        let mut out = [0u8; 20];
        assert_eq!(s.read("Big.txt", 1018, &mut out), Ok(20));
        assert_eq!(&out, &lines()[1018..1038]);
        assert_eq!(s.read("Big.txt", 29_990, &mut out), Ok(10));
        assert_eq!(s.read("Big.txt", 40_000, &mut out), Ok(0));
        // Stopping early, and what is not there.
        let mut seen = 0;
        s.list("", 0, &mut |_, _, _| {
            seen += 1;
            false
        })
        .unwrap();
        assert_eq!(seen, 1);
        assert_eq!(s.list("nothing", 0, &mut |_, _, _| true), Err(Status::NotFound));
        assert_eq!(s.list("hello.txt", 0, &mut |_, _, _| true), Err(Status::NotDirectory));
        assert_eq!(s.list("..", 0, &mut |_, _, _| true), Err(Status::BadName));
        assert_eq!(s.read("dir", 0, &mut out), Err(Status::IsDirectory));
        assert_eq!(s.read("missing", 0, &mut out), Err(Status::NotFound));
        assert_eq!(s.read("..", 0, &mut out), Err(Status::BadName));
        assert_eq!(s.read("hello.txt/x", 0, &mut out), Err(Status::NotDirectory));
    }

    #[test]
    fn stat_stamps_times_and_modes() {
        let mut s = store();
        assert_eq!(s.stat(""), Ok((Kind::Directory, 0)));
        assert_eq!(s.stat("dir/inner"), Ok((Kind::Directory, 0)));
        assert_eq!(s.stat("hello.txt"), Ok((Kind::File, 20)));
        assert_eq!(s.stamp("hello.txt"), Ok(STAMP_UNIX << 16));
        assert_eq!(s.stamp("dir"), Ok(0));
        assert_eq!(s.time("hello.txt"), Ok(STAMP_UNIX * 1_000_000_000));
        assert_eq!(s.metadata("hello.txt").unwrap().mode, 0o444);
        assert_eq!(s.metadata("dir").unwrap().mode, 0o555);
        assert_eq!(s.metadata("missing"), Err(Status::NotFound));
        assert!(s.read_only());
        let total = s.total_bytes();
        assert_eq!(total, 400 * 1024);
        assert!(s.free_bytes() < total && s.free_bytes() > 0);
        let _ = s.into_device();
    }

    #[test]
    fn every_change_is_refused_as_a_read_only_volume_would() {
        let mut s = store();
        assert_eq!(s.write("hello.txt", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(s.write("new.txt", APPEND, b"x"), Err(Status::ReadOnly));
        assert_eq!(s.write("dir", 0, b"x"), Err(Status::IsDirectory));
        assert_eq!(s.write("missing/x", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(s.write("hello.txt/x", 0, b"x"), Err(Status::NotDirectory));
        assert_eq!(s.write("..", 0, b"x"), Err(Status::BadName));
        assert_eq!(s.truncate("hello.txt", 0), Err(Status::ReadOnly));
        assert_eq!(s.truncate("dir", 0), Err(Status::IsDirectory));
        assert_eq!(s.make_directory("made"), Err(Status::ReadOnly));
        assert_eq!(s.make_directory("dir"), Err(Status::Exists));
        assert_eq!(s.make_directory(""), Err(Status::BadName));
        assert_eq!(s.remove("hello.txt"), Err(Status::ReadOnly));
        assert_eq!(s.remove("missing"), Err(Status::NotFound));
        assert_eq!(s.remove(""), Err(Status::BadName));
        assert_eq!(s.rename("hello.txt", "moved"), Err(Status::ReadOnly));
        assert_eq!(s.rename("missing", "moved"), Err(Status::NotFound));
        assert_eq!(s.rename("hello.txt", ".."), Err(Status::BadName));
        assert_eq!(s.touch("hello.txt"), Err(Status::ReadOnly));
        assert_eq!(s.touch("missing"), Err(Status::NotFound));
        assert_eq!(s.set_mode("hello.txt", 0o600), Err(Status::ReadOnly));
        assert_eq!(s.set_owner("hello.txt", 1, 1), Err(Status::ReadOnly));
        assert_eq!(s.set_times("hello.txt", None, Some(1)), Err(Status::ReadOnly));
        assert_eq!(s.set_mode("missing", 0o600), Err(Status::NotFound));
        // And nothing was written: the volume is as it was made.
        let before = store().into_device().bytes;
        assert_eq!(s.into_device().bytes, before);
    }

    #[test]
    fn the_protocol_works_over_exfat() {
        let mut s = store();
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let request = Request { op: protocol::READ, name: "HELLO.TXT", number: 0, data: &[] };
        let n = request.encode(&mut message).unwrap();
        let length = serve(&mut s, Access::ReadOnly, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok, "{:?}", &reply[..length]);
        assert!(reply[..length].windows(19).any(|w| w == b"hello from the host"));
        let request = Request { op: protocol::WRITE, name: "hello.txt", number: 0, data: b"x" };
        let n = request.encode(&mut message).unwrap();
        serve(&mut s, Access::ReadWrite, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::ReadOnly);
    }

    #[test]
    fn a_damaged_volume_is_a_disk_error() {
        assert_eq!(status(Error::Corrupt("x")), Status::DiskError);
        assert_eq!(status(Error::NotFat("x")), Status::DiskError);
        assert_eq!(status(Error::Full), Status::ReadOnly);
        assert!(ExFatStore::mount(MemDisk::new(64)).is_err());
    }
}
