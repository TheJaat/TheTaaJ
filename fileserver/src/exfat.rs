//! Files on an exFAT volume (TheTaaJ J119): a stick or an SD card of
//! more than 32 GiB, as they come - through the same protocol as every
//! other file service, on the fat crate's exFAT side (fat::ExFat).
//!
//! Written as FatStore writes FAT: names found without regard to case
//! (by the volume's own up-case table), a rename over something
//! replacing it as POSIX says (what was there removed first), and stamps
//! (protocol::STAT) that only grow - a file's time, which exFAT keeps to
//! the second, shifted up 16 bits, until it changes here; then one past
//! every stamp given.
//!
//! **The dirty flag.** The fat crate marks the volume dirty before its
//! first change and clean when it is flushed. The request loop holds a
//! group of requests and then commits it (`hold`, `commit_held`): the
//! commit is the flush, so between groups the volume on the disk is
//! clean. A change outside a group is flushed at once.
//!
//! **Read only**, when it is mounted so (`mount(device, false)`: the
//! disk is read-only), when the volume's dirty flag was set at the mount
//! (it was cut off, and only a checker can say it is whole), or when the
//! fat crate does not write it (TexFAT's two tables, a damaged main boot
//! region): `read_only_because` says which. Then the store says it is
//! read-only, so every channel to it is (an open to write is refused at
//! once, EROFS), and a change asked for all the same is refused with
//! ReadOnly - or with what another store would say first: NotFound,
//! Exists, IsDirectory. Files show as r--, directories as r-x.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use fat::{ExEntry, ExFat, Error, Sectors};

use crate::protocol::{self, FileMeta, Kind, Status};
use crate::{valid_directory, valid_path, Store};

pub struct ExFatStore<D: Sectors> {
    volume: ExFat<D>,
    /// Why nothing is written, if it is not.
    read_only_because: Option<&'static str>,
    /// Stamps given here, by path in small letters.
    stamps: BTreeMap<String, u64>,
    last_stamp: u64,
    clock: fn() -> u64,
    /// In a group the request loop commits at its end.
    held: bool,
}

fn status(error: Error) -> Status {
    match error {
        Error::NotFound => Status::NotFound,
        Error::Exists => Status::Exists,
        Error::NotDirectory => Status::NotDirectory,
        Error::IsDirectory => Status::IsDirectory,
        Error::NotEmpty => Status::NotEmpty,
        Error::Full => Status::Full,
        Error::TooBig => Status::TooBig,
        Error::Name => Status::BadName,
        Error::IntoItself => Status::IntoItself,
        Error::ReadOnly => Status::ReadOnly,
        Error::Device(_) | Error::Corrupt(_) | Error::NotFat(_) => Status::DiskError,
    }
}

fn kind(entry: &ExEntry) -> Kind {
    if entry.directory { Kind::Directory } else { Kind::File }
}

fn check(path: &str) -> Result<&str, Status> {
    if valid_path(path) { Ok(path) } else { Err(Status::BadName) }
}

/// The key a path's stamp is kept under: exFAT's names are one name in
/// any case.
fn key(path: &str) -> String {
    path.to_lowercase()
}

fn no_clock() -> u64 {
    0
}

impl<D: Sectors> ExFatStore<D> {
    /// Mounts the exFAT volume on `device` - written, if `write` and the
    /// volume may be (see `read_only_because`); the error says why not.
    pub fn mount(device: D, write: bool) -> Result<ExFatStore<D>, Error> {
        let volume = ExFat::mount(device)?;
        let read_only_because = if !write {
            Some("the disk is read-only")
        } else if volume.dirty() {
            Some("it was not put away cleanly (its dirty flag is set): fsck.exfat can check it")
        } else if !volume.writable() {
            Some("it has two tables (TexFAT), or its main boot region is damaged")
        } else {
            None
        };
        Ok(ExFatStore { volume, read_only_because, stamps: BTreeMap::new(), last_stamp: 0, clock: no_clock, held: false })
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

    pub fn label(&self) -> &str {
        self.volume.label()
    }

    /// Whether it was not put away cleanly when mounted: what it holds
    /// may be partly written.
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

    fn writable(&self) -> bool {
        self.read_only_because.is_none()
    }

    fn find(&mut self, path: &str) -> Result<ExEntry, Status> {
        if !valid_directory(path) {
            return Err(Status::BadName);
        }
        self.volume.find(path).map_err(status)
    }

    /// A change asked for at `path` of a read-only volume: refused,
    /// saying why as the other stores would.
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

    /// A new stamp for `path`: past every one given, and past the time.
    fn changed(&mut self, path: &str) {
        let now = ((self.clock)() / 1_000_000_000) << 16;
        self.last_stamp = (self.last_stamp + 1).max(now);
        self.stamps.insert(key(path), self.last_stamp);
    }

    /// A change made: on the disk, and the volume clean, unless the
    /// request loop commits a group later.
    fn done<T>(&mut self, result: Result<T, Status>) -> Result<T, Status> {
        if !self.held {
            self.volume.flush().map_err(status)?;
        }
        result
    }
}

impl<D: Sectors> Store for ExFatStore<D> {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        if !valid_directory(directory) {
            return Err(Status::BadName);
        }
        let mut entries: Vec<ExEntry> = self.volume.list(directory).map_err(status)?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        // A name of up to 255 UTF-16 units can be longer than 255 bytes
        // in UTF-8 (J118): no request can name it, and a listing's entry
        // could not hold it. Left out - before `from` counts.
        for entry in entries.iter().filter(|e| e.name.len() <= protocol::COMPONENT_MAX).skip(from) {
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
        !self.writable()
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        let entry = self.find(path)?;
        if entry.directory {
            return Ok(0);
        }
        Ok(match self.stamps.get(&key(path)) {
            Some(&stamp) => stamp,
            None => entry.modified << 16,
        })
    }

    fn time(&mut self, path: &str) -> Result<u64, Status> {
        let entry = self.find(path)?;
        Ok(entry.modified * 1_000_000_000)
    }

    /// Modes are not kept: a written volume's files are rw-, its
    /// directories rwx; a read-only one's r-- and r-x.
    fn metadata(&mut self, path: &str) -> Result<FileMeta, Status> {
        let entry = self.find(path)?;
        let meta = FileMeta::default_for(kind(&entry));
        if self.writable() {
            return Ok(meta);
        }
        Ok(FileMeta { mode: if entry.directory { 0o555 } else { 0o444 }, ..meta })
    }

    /// Not kept: on a written volume accepted and forgotten, as other
    /// stores without modes do; on a read-only one refused.
    fn set_mode(&mut self, path: &str, _mode: u16) -> Result<(), Status> {
        if self.writable() {
            return self.stat(path).map(|_| ());
        }
        Err(self.refuse_existing(path))
    }

    fn set_owner(&mut self, path: &str, _owner: u32, _group: u32) -> Result<(), Status> {
        if self.writable() {
            return self.stat(path).map(|_| ());
        }
        Err(self.refuse_existing(path))
    }

    /// The volume's own time stamps are not written here yet, so a time
    /// given is NotSupported (libc-conf-1): never a yes that changes
    /// nothing, which a program would read back as a lie. Nothing given:
    /// yes. Read-only: refused as every change is.
    fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status> {
        if self.writable() {
            self.stat(path)?;
            if accessed.is_none() && modified.is_none() {
                return Ok(());
            }
            return Err(Status::NotSupported);
        }
        Err(self.refuse_existing(path))
    }

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        if !self.writable() {
            return Err(self.refuse_existing(name));
        }
        let name = check(name)?;
        let result = self.volume.touch(name).map_err(status);
        if result.is_ok() {
            self.changed(name);
        }
        self.done(result)
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        if !valid_path(path) {
            return Err(Status::BadName);
        }
        if !self.writable() {
            return Err(match self.find(path) {
                Ok(_) => Status::Exists,
                Err(Status::NotFound) => Status::ReadOnly,
                Err(status) => status,
            });
        }
        let result = self.volume.make_directory(path).map_err(status);
        self.done(result)
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        let entry = self.find(check(name)?)?;
        self.volume.read_entry(&entry, offset, out).map_err(status)
    }

    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        if !self.writable() {
            return Err(self.refuse(name));
        }
        let name = check(name)?;
        let start = if offset == protocol::APPEND {
            match self.volume.find(name) {
                Ok(entry) if entry.directory => return Err(Status::IsDirectory),
                Ok(entry) => entry.size,
                Err(Error::NotFound) => 0,
                Err(error) => return Err(status(error)),
            }
        } else {
            offset
        };
        let result = self.volume.write(name, start, data).map_err(status);
        if result.is_ok() {
            self.changed(name);
        }
        self.done(result)
    }

    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        if !self.writable() {
            return Err(self.refuse(name));
        }
        let name = check(name)?;
        let result = self.volume.truncate(name, length).map_err(status);
        if result.is_ok() {
            self.changed(name);
        }
        self.done(result)
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        let name = check(name)?;
        if !self.writable() {
            return Err(self.refuse_existing(name));
        }
        let result = self.volume.remove(name).map_err(status);
        if result.is_ok() {
            self.stamps.remove(&key(name));
        }
        self.done(result)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        let (from, to) = (check(from)?, check(to)?);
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

impl<D: Sectors> ExFatStore<D> {
    /// A rename, replacing what is at `to` as POSIX's does: a file by a
    /// file, an empty directory by a directory - unless it is `from`
    /// itself in other letters. (Removed first: a cut between leaves the
    /// old name only.) The stamps go with what moved.
    fn rename_over(&mut self, from: &str, to: &str) -> Result<(), Status> {
        let moving = self.volume.find(from).map_err(status)?;
        if key(from) != key(to) {
            match self.volume.find(to) {
                Ok(there) => {
                    if there.directory && !moving.directory {
                        return Err(Status::IsDirectory);
                    }
                    if !there.directory && moving.directory {
                        return Err(Status::NotDirectory);
                    }
                    let inside = alloc::format!("{}/", key(from));
                    if moving.directory && key(to).starts_with(&inside) {
                        return Err(Status::IntoItself);
                    }
                    self.volume.remove(to).map_err(status)?;
                }
                Err(Error::NotFound) => {}
                Err(error) => return Err(status(error)),
            }
        }
        self.volume.rename(from, to).map_err(status)?;
        let old = key(from);
        let inside = alloc::format!("{old}/");
        let moved: Vec<(String, u64)> =
            self.stamps.iter().filter(|(path, _)| **path == old || path.starts_with(&inside)).map(|(path, &stamp)| (path.clone(), stamp)).collect();
        for (path, stamp) in moved {
            self.stamps.remove(&path);
            let mut new = key(to);
            new.push_str(&path[old.len()..]);
            self.stamps.insert(new, stamp);
        }
        Ok(())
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
        ExFatStore::mount(disk, false).unwrap()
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
        assert_eq!(status(Error::Full), Status::Full);
        assert_eq!(status(Error::ReadOnly), Status::ReadOnly);
        assert!(ExFatStore::mount(MemDisk::new(64), true).is_err());
    }

    fn clock() -> u64 {
        1_765_000_000 * 1_000_000_000
    }

    /// The same volume, mounted to be written.
    fn written() -> ExFatStore<MemDisk> {
        let mut s = ExFatStore::mount(store().into_device(), true).unwrap();
        s.set_clock(clock);
        assert_eq!(s.read_only_because(), None);
        s
    }

    fn volume_flags(s: ExFatStore<MemDisk>) -> (u16, ExFatStore<MemDisk>) {
        let disk = s.into_device();
        let flags = u16::from_le_bytes([disk.bytes[106], disk.bytes[107]]);
        let mut s = ExFatStore::mount(disk, true).unwrap();
        s.set_clock(clock);
        (flags, s)
    }

    #[test]
    fn files_are_written_as_on_any_store() {
        let mut s = written();
        assert!(!s.read_only());
        assert_eq!(s.write("notes", 0, b"hello\n"), Ok(6));
        assert_eq!(s.write("notes", APPEND, b"world\n"), Ok(12));
        assert_eq!(s.write("Notes", APPEND, b"!"), Ok(13), "the same file in other letters");
        assert_eq!(contents(&mut s, "NOTES"), b"hello\nworld\n!");
        s.make_directory("made").unwrap();
        assert_eq!(s.make_directory("made"), Err(Status::Exists));
        s.write("made/b", 0, b"b").unwrap();
        assert_eq!(s.write("made/bad:name", 0, b"x"), Err(Status::BadName));
        assert_eq!(s.write("made", 0, b"x"), Err(Status::IsDirectory));
        assert_eq!(s.write("made", APPEND, b"x"), Err(Status::IsDirectory));
        assert_eq!(s.remove("made"), Err(Status::NotEmpty));
        s.truncate("notes", 2).unwrap();
        assert_eq!(contents(&mut s, "notes"), b"he");
        s.touch("notes").unwrap();
        assert_eq!(s.touch("missing"), Err(Status::NotFound));
        assert_eq!(s.metadata("notes").unwrap().mode, 0o644);
        s.set_mode("notes", 0o600).unwrap();
        assert_eq!(s.set_mode("missing", 0o600), Err(Status::NotFound));
        s.set_owner("notes", 1, 1).unwrap();
        assert_eq!(s.set_times("notes", None, Some(1)), Err(Status::NotSupported), "no time written: not a quiet yes");
        s.set_times("notes", None, None).unwrap();
        s.remove("made/b").unwrap();
        s.remove("made").unwrap();
        // Read back from the disk, mounted again.
        let mut s = ExFatStore::mount(s.into_device(), false).unwrap();
        assert_eq!(contents(&mut s, "notes"), b"he");
        assert_eq!(s.stat("made"), Err(Status::NotFound));
        assert_eq!(contents(&mut s, "hello.txt"), b"hello from the host\n", "what was there is still");
    }

    #[test]
    fn renames_replace_as_posix_says_and_stamps_only_grow() {
        let mut s = written();
        s.write("a", 0, b"A").unwrap();
        let first = s.stamp("a").unwrap();
        s.write("b", 0, b"B").unwrap();
        assert!(s.stamp("b").unwrap() > first, "a later change, a later stamp - within the same second");
        s.rename("a", "b").unwrap();
        assert_eq!(contents(&mut s, "b"), b"A");
        assert_eq!(s.stat("a"), Err(Status::NotFound));
        assert!(s.stamp("b").unwrap() >= first);
        s.make_directory("d").unwrap();
        s.make_directory("e").unwrap();
        assert_eq!(s.rename("b", "d"), Err(Status::IsDirectory));
        assert_eq!(s.rename("d", "b"), Err(Status::NotDirectory));
        s.write("e/x", 0, b"x").unwrap();
        assert_eq!(s.rename("d", "e"), Err(Status::NotEmpty));
        s.remove("e/x").unwrap();
        s.rename("d", "e").unwrap();
        assert_eq!(s.rename("e", "e/inner"), Err(Status::IntoItself));
        s.write("e/f", 0, b"f").unwrap();
        let stamp = s.stamp("e/f").unwrap();
        s.rename("e", "dir/moved").unwrap();
        assert_eq!(s.stamp("dir/moved/f"), Ok(stamp), "the stamps went with the directory");
        s.rename("b", "B").unwrap();
        assert_eq!(listing(&mut s, "", 0).iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["B", "Big.txt", "dir", "empty", "hello.txt"]);
        assert_eq!(s.rename("missing", "x"), Err(Status::NotFound));
        assert_eq!(s.rename("B", ".."), Err(Status::BadName));
    }

    #[test]
    fn the_volume_is_clean_between_groups_and_after_each_change_outside_one() {
        let mut s = written();
        // Outside a group: flushed, and clean, after each change.
        s.write("a", 0, b"a").unwrap();
        let (flags, mut s) = volume_flags(s);
        assert_eq!(flags & 2, 0, "clean after a change outside a group");
        // In a group: dirty until it is committed.
        s.hold();
        s.write("b", 0, b"b").unwrap();
        s.write("c", 0, b"c").unwrap();
        let disk = s.into_device();
        assert_eq!(disk.bytes[106] & 2, 2, "dirty within a group");
        // A volume left dirty is mounted read-only, and says why.
        let mut s = ExFatStore::mount(disk, true).unwrap();
        assert!(s.dirty() && s.read_only());
        assert!(s.read_only_because().unwrap().contains("dirty flag"));
        assert_eq!(s.write("d", 0, b"d"), Err(Status::ReadOnly));
        assert_eq!(contents(&mut s, "c"), b"c", "what the group wrote is there all the same");
        // Committed, clean.
        let mut s = written();
        s.hold();
        s.write("b", 0, b"b").unwrap();
        s.commit_held().unwrap();
        let (flags, _) = volume_flags(s);
        assert_eq!(flags & 2, 0);
    }

    #[test]
    fn a_full_volume_and_a_read_only_disk() {
        let mut s = written();
        let room = s.free_bytes() as usize;
        assert_eq!(s.write("big", 0, &alloc::vec![1u8; room + 1024]), Err(Status::Full));
        assert_eq!(s.stat("big"), Err(Status::NotFound), "a refused write makes nothing");
        assert_eq!(s.write("huge", u64::MAX - 1, b"xy"), Err(Status::TooBig));
        let s = ExFatStore::mount(s.into_device(), false).unwrap();
        assert_eq!(s.read_only_because(), Some("the disk is read-only"));
    }

    #[test]
    fn the_protocol_writes_over_exfat() {
        let mut s = written();
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let request = Request { op: protocol::WRITE, name: "Long Name.txt", number: 0, data: b"through serve" };
        let n = request.encode(&mut message).unwrap();
        let length = serve(&mut s, Access::ReadWrite, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok, "{:?}", &reply[..length]);
        assert_eq!(contents(&mut s, "long name.TXT"), b"through serve");
        // A read-only channel is still refused.
        serve(&mut s, Access::ReadOnly, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::ReadOnly);
    }
}
