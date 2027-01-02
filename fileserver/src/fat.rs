//! Files on a FAT volume (TheTaaJ J68): a USB stick made elsewhere, an
//! SD card, the EFI system partition - through the same protocol as
//! every other file service.
//!
//! What FAT lacks, this adds as well as it can:
//!
//!   - **stamps** (protocol::STAT: a number that only grows when a file
//!     changes, which `make` compares). FAT keeps a time in steps of two
//!     seconds, and that is the stamp of a file not changed since this
//!     service started: its time, shifted up 16 bits. A change here
//!     gives the file a stamp past every other given, kept in memory.
//!   - **names**: FAT compares them without regard to case, so this does.
//!     A name FAT cannot have (`:`, `*`, `?`, a final dot...) is BadName.
//!   - **rename over something**: POSIX replaces what is there, as the
//!     other stores do. FAT cannot do it in one write: what was there is
//!     removed first, so a power cut between leaves the old name only.
//!
//! FAT is not copy-on-write: a cut in the middle of a change can leave
//! clusters lost, which fsck.fat mends (see the fat crate). Files are at
//! most 4 GiB - 1.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use fat::{Error, Sectors, Volume};

use crate::protocol::{self, Kind, Status};
use crate::{valid_directory, valid_path, Store};

pub struct FatStore<D: Sectors> {
    volume: Volume<D>,
    /// Stamps given here, by path in small letters.
    stamps: BTreeMap<String, u64>,
    last_stamp: u64,
    clock: fn() -> u64,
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

fn check(path: &str) -> Result<&str, Status> {
    if valid_path(path) { Ok(path) } else { Err(Status::BadName) }
}

fn check_directory(path: &str) -> Result<&str, Status> {
    if valid_directory(path) { Ok(path) } else { Err(Status::BadName) }
}

/// The key a path's stamp is kept under: FAT's names are one name in
/// any case - as Windows has it, past ASCII too (fat-case-1).
fn key(path: &str) -> String {
    fat::name::fold(path)
}

fn no_clock() -> u64 {
    0
}

impl<D: Sectors> FatStore<D> {
    /// Mounts the FAT volume on `device`; the error says why not.
    pub fn mount(device: D) -> Result<FatStore<D>, Error> {
        Ok(FatStore { volume: Volume::mount(device)?, stamps: BTreeMap::new(), last_stamp: 0, clock: no_clock })
    }

    /// Where the time comes from: nanoseconds since 1970.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = clock;
        self.volume.set_clock(clock);
    }

    pub fn kind(&self) -> fat::Kind {
        self.volume.kind()
    }

    pub fn free_bytes(&mut self) -> u64 {
        u64::from(self.volume.free_clusters().unwrap_or(0)) * u64::from(self.volume.cluster_bytes())
    }

    pub fn total_bytes(&self) -> u64 {
        u64::from(self.volume.clusters()) * u64::from(self.volume.cluster_bytes())
    }

    pub fn into_device(self) -> D {
        self.volume.into_device()
    }

    /// A new stamp for `path`: past every one given, and past the time.
    fn changed(&mut self, path: &str) {
        let now = ((self.clock)() / 1_000_000_000) << 16;
        self.last_stamp = (self.last_stamp + 1).max(now);
        self.stamps.insert(key(path), self.last_stamp);
    }
}

impl<D: Sectors> Store for FatStore<D> {
    /// The data clusters, and the table's count of the free ones (FSInfo's,
    /// if the volume keeps one). A long name is up to 255 characters.
    fn space(&mut self) -> Result<crate::protocol::Space, Status> {
        let free = u64::from(self.volume.free_clusters().map_err(status)?);
        Ok(crate::protocol::Space {
            block_size: self.volume.cluster_bytes(),
            blocks: u64::from(self.volume.clusters()),
            free,
            available: free,
            name_max: 255,
            flags: 0,
            volume_id: None,
        })
    }

    /// Nothing is held for a commit: each change is on the device when
    /// its request returns (no journal, no cache of this store's to put
    /// there later - `hold` and `commit_held` are the defaults). So the
    /// request loop answers each request at once instead of gathering
    /// the ones waiting into a group: a long copy through it - `kernels
    /// try`'s 17.6 MB to the EFI system partition, 1 MiB a request, 8 in
    /// flight - made groups of 8 MiB whose answers, init's watchdog ping
    /// among them, waited for all of it; at load 11 that passed the 4 s
    /// efi is given (round2-fixes-1, stack-night-2's ab64). Now a ping
    /// waits for one request at most.
    fn holds_changes(&self) -> bool {
        false
    }

    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        let mut entries = self.volume.list(check_directory(directory)?).map_err(status)?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        // A name of up to 255 UTF-16 units can be longer than 255 bytes
        // in UTF-8 (J118): no request can name it, and a listing's entry
        // could not hold it. Left out - before `from` counts.
        for entry in entries.iter().filter(|e| e.name.len() <= protocol::COMPONENT_MAX).skip(from) {
            let kind = if entry.directory { Kind::Directory } else { Kind::File };
            if !each(&entry.name, kind, u64::from(entry.size)) {
                break;
            }
        }
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        let entry = self.volume.find(check_directory(path)?).map_err(status)?;
        Ok(if entry.directory { (Kind::Directory, 0) } else { (Kind::File, u64::from(entry.size)) })
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        let entry = self.volume.find(check_directory(path)?).map_err(status)?;
        if entry.directory {
            return Ok(0);
        }
        Ok(match self.stamps.get(&key(path)) {
            Some(&stamp) => stamp,
            None => entry.modified() << 16,
        })
    }

    fn time(&mut self, path: &str) -> Result<u64, Status> {
        let entry = self.volume.find(check_directory(path)?).map_err(status)?;
        Ok(if path.is_empty() { 0 } else { entry.modified() * 1_000_000_000 })
    }

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        self.volume.touch(check(name)?).map_err(status)?;
        self.changed(name);
        Ok(())
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        self.volume.make_directory(check(path)?).map_err(status)
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.volume.read(check(name)?, offset, out).map_err(status)
    }

    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        let name = check(name)?;
        let start = if offset == protocol::APPEND {
            match self.volume.find(name) {
                Ok(entry) if entry.directory => return Err(Status::IsDirectory),
                Ok(entry) => u64::from(entry.size),
                Err(Error::NotFound) => 0,
                Err(error) => return Err(status(error)),
            }
        } else {
            offset
        };
        let size = self.volume.write(name, start, data).map_err(status)?;
        self.changed(name);
        Ok(u64::from(size))
    }

    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        let name = check(name)?;
        self.volume.truncate(name, length).map_err(status)?;
        self.changed(name);
        Ok(())
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        let name = check(name)?;
        self.volume.remove(name).map_err(status)?;
        self.stamps.remove(&key(name));
        Ok(())
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        let (from, to) = (check(from)?, check(to)?);
        let moving = self.volume.find(from).map_err(status)?;
        // What is there already is replaced, as POSIX's rename does: a
        // file by a file, an empty directory by a directory - unless it
        // is `from` itself, in other letters.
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
        // The stamps go with what moved: it and all under it.
        let old = key(from);
        let inside = alloc::format!("{old}/");
        let moved: Vec<(String, u64)> = self
            .stamps
            .iter()
            .filter(|(path, _)| **path == old || path.starts_with(&inside))
            .map(|(path, &stamp)| (path.clone(), stamp))
            .collect();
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
    use crate::protocol::{Request, APPEND, MESSAGE_MAX, WRITE};
    use crate::{serve, Access};
    use fat::{format, Kind as FatKind, MemDisk};

    fn clock() -> u64 {
        1_709_210_096 * 1_000_000_000
    }

    fn fresh(kind: FatKind, sectors: u64) -> FatStore<MemDisk> {
        let mut disk = MemDisk::new(sectors);
        format(&mut disk, Some(kind), 1, "").unwrap();
        let mut store = FatStore::mount(disk).unwrap();
        store.set_clock(clock);
        store
    }

    fn all() -> [FatStore<MemDisk>; 3] {
        [fresh(FatKind::Fat12, 4000), fresh(FatKind::Fat16, 40_000), fresh(FatKind::Fat32, 140_000)]
    }

    fn contents(store: &mut FatStore<MemDisk>, name: &str) -> Vec<u8> {
        let mut data = alloc::vec![0u8; store.size(name).unwrap() as usize];
        let n = store.read(name, 0, &mut data).unwrap();
        data.truncate(n);
        data
    }

    fn names(store: &mut FatStore<MemDisk>, directory: &str) -> Vec<String> {
        let mut out = Vec::new();
        store
            .list(directory, 0, &mut |name, _, _| {
                out.push(String::from(name));
                true
            })
            .unwrap();
        out
    }

    /// SPACE (K227) on each kind of FAT: its clusters, and fewer free
    /// once a file has some.
    #[test]
    fn a_fat_volume_says_its_space() {
        for mut s in all() {
            let before = s.space().unwrap();
            assert!(before.block_size >= 512 && before.blocks > 0 && before.free > 0 && before.free <= before.blocks, "{before:?}");
            assert_eq!((before.available, before.name_max, before.flags), (before.free, 255, 0));
            let data = alloc::vec![1u8; 3 * before.block_size as usize];
            s.write("three", 0, &data).unwrap();
            assert_eq!(s.space().unwrap().free, before.free - 3, "three clusters taken");
        }
    }

    /// What `holds_changes` says (round2-fixes-1): nothing waits for a
    /// commit - a write is on the device when it returns, read back by a
    /// volume mounted again from the device with no commit between.
    #[test]
    fn a_change_is_on_the_device_when_its_write_returns() {
        for mut s in all() {
            assert!(!s.holds_changes());
            s.hold();
            s.make_directory("EFI").unwrap();
            let data: Vec<u8> = (0..70_000u32).map(|n| (n % 251) as u8).collect();
            assert_eq!(s.write("EFI/kernel.new", 0, &data), Ok(data.len() as u64));
            let mut again = FatStore::mount(s.into_device()).unwrap();
            assert_eq!(contents(&mut again, "EFI/kernel.new"), data);
        }
    }

    #[test]
    fn files_as_on_any_store() {
        for mut s in all() {
            assert_eq!(s.write("notes", 0, b"hello\n"), Ok(6));
            assert_eq!(s.write("notes", APPEND, b"world\n"), Ok(12));
            assert_eq!(s.write("Notes", APPEND, b"!"), Ok(13), "the same file in other letters");
            assert_eq!(contents(&mut s, "NOTES"), b"hello\nworld\n!");
            s.make_directory("dir").unwrap();
            s.write("dir/b", 0, b"b").unwrap();
            s.write("dir/A", 0, b"a").unwrap();
            assert_eq!(names(&mut s, "dir"), ["A", "b"]);
            assert_eq!(names(&mut s, ""), ["dir", "notes"]);
            assert_eq!(s.stat(""), Ok((Kind::Directory, 0)));
            assert_eq!(s.stat("dir/b"), Ok((Kind::File, 1)));
            assert_eq!(s.write("dir/bad:name", 0, b"x"), Err(Status::BadName));
            assert_eq!(s.write("dir", 0, b"x"), Err(Status::IsDirectory));
            assert_eq!(s.remove("dir"), Err(Status::NotEmpty));
            s.truncate("notes", 2).unwrap();
            assert_eq!(contents(&mut s, "notes"), b"he");
            let s = FatStore::mount(s.into_device()).unwrap();
            drop(s);
        }
    }

    /// FAT keeps no times the service writes (libc-conf-1): a time given
    /// is NotSupported, never a quiet yes; none given is yes.
    #[test]
    fn times_given_are_not_supported() {
        for mut s in all() {
            s.write("t", 0, b"x").unwrap();
            assert_eq!(s.set_times("t", Some(1), None), Err(Status::NotSupported));
            assert_eq!(s.set_times("t", None, Some(1)), Err(Status::NotSupported));
            assert_eq!(s.set_times("t", None, None), Ok(()));
            assert_eq!(s.set_times("missing", Some(1), None), Err(Status::NotFound));
        }
    }

    #[test]
    fn stamps_only_grow() {
        let mut s = fresh(FatKind::Fat16, 40_000);
        s.write("a", 0, b"1").unwrap();
        let first = s.stamp("a").unwrap();
        s.write("b", 0, b"1").unwrap();
        let second = s.stamp("b").unwrap();
        assert!(second > first, "a later change, a later stamp - within FAT's two seconds");
        s.write("a", 0, b"2").unwrap();
        assert!(s.stamp("a").unwrap() > second);
        s.rename("a", "c").unwrap();
        assert!(s.stamp("c").unwrap() > second, "the stamp went with the file");
        assert_eq!(s.stamp(""), Ok(0));
        // Mounted again: the stamp is the time FAT kept.
        let mut s = FatStore::mount(s.into_device()).unwrap();
        assert_eq!(s.stamp("c").unwrap(), 1_709_210_096 / 2 * 2 << 16);
        assert_eq!(s.time("c").unwrap(), 1_709_210_096 / 2 * 2 * 1_000_000_000);
    }

    #[test]
    fn renames_replace_as_posix_says() {
        for mut s in all() {
            s.write("a", 0, b"A").unwrap();
            s.write("b", 0, b"B").unwrap();
            s.rename("a", "b").unwrap();
            assert_eq!(contents(&mut s, "b"), b"A");
            assert_eq!(s.stat("a"), Err(Status::NotFound));
            s.make_directory("d").unwrap();
            s.make_directory("e").unwrap();
            assert_eq!(s.rename("b", "d"), Err(Status::IsDirectory));
            assert_eq!(s.rename("d", "b"), Err(Status::NotDirectory));
            s.write("e/x", 0, b"x").unwrap();
            assert_eq!(s.rename("d", "e"), Err(Status::NotEmpty));
            s.remove("e/x").unwrap();
            s.rename("d", "e").unwrap();
            assert_eq!(names(&mut s, ""), ["b", "e"]);
            assert_eq!(s.rename("e", "e/inner"), Err(Status::IntoItself));
            s.rename("b", "B").unwrap();
            assert_eq!(names(&mut s, ""), ["B", "e"]);
        }
    }

    #[test]
    fn the_rest_of_the_store() {
        let mut s = fresh(FatKind::Fat16, 40_000);
        assert_eq!(s.kind(), FatKind::Fat16);
        let total = s.total_bytes();
        let free = s.free_bytes();
        assert!(total > 0 && free <= total);
        // Listing from an offset, and stopping early.
        for name in ["a", "b", "c"] {
            s.write(name, 0, b"x").unwrap();
        }
        let mut seen = Vec::new();
        s.list("", 1, &mut |name, _, _| {
            seen.push(String::from(name));
            false
        })
        .unwrap();
        assert_eq!(seen, ["b"]);
        assert_eq!(s.list("nothing", 0, &mut |_, _, _| true), Err(Status::NotFound));
        assert_eq!(s.list("bad:name", 0, &mut |_, _, _| true), Err(Status::NotFound));
        assert_eq!(s.list("..", 0, &mut |_, _, _| true), Err(Status::BadName));
        // Touch, time, and what is not there.
        s.touch("a").unwrap();
        assert!(s.stamp("a").unwrap() > 0);
        assert_eq!(s.touch("missing"), Err(Status::NotFound));
        assert_eq!(s.time(""), Ok(0));
        assert_eq!(s.time("a"), Ok(1_709_210_096 / 2 * 2 * 1_000_000_000));
        assert_eq!(s.stat("missing"), Err(Status::NotFound));
        assert_eq!(s.read("missing", 0, &mut [0; 4]), Err(Status::NotFound));
        assert_eq!(s.read("..", 0, &mut [0; 4]), Err(Status::BadName));
        // Appending to a directory, or to nothing yet.
        s.make_directory("d").unwrap();
        assert_eq!(s.make_directory("d"), Err(Status::Exists));
        assert_eq!(s.write("d", APPEND, b"x"), Err(Status::IsDirectory));
        assert_eq!(s.write("new", APPEND, b"xy"), Ok(2));
        assert_eq!(s.write("a/b", 0, b"x"), Err(Status::NotDirectory));
        assert_eq!(s.truncate("missing/x", 1), Err(Status::NotFound));
        // A directory moved takes the stamps of what is in it.
        s.write("d/inner", 0, b"i").unwrap();
        let stamp = s.stamp("d/inner").unwrap();
        s.rename("d", "e").unwrap();
        assert_eq!(s.stamp("e/inner"), Ok(stamp));
        assert_eq!(s.rename("missing", "x"), Err(Status::NotFound));
        s.remove("e/inner").unwrap();
        assert_eq!(s.remove("e/inner"), Err(Status::NotFound));
        // Full: no cluster left.
        let mut tiny = fresh(FatKind::Fat12, 200);
        let room = tiny.free_bytes() as usize;
        assert_eq!(tiny.write("big", 0, &alloc::vec![1u8; room + 4096]), Err(Status::Full));
        assert_eq!(tiny.write("huge", u64::from(u32::MAX), b"x"), Err(Status::TooBig));
    }

    #[test]
    fn names_are_one_name_in_any_case_past_ascii_too() {
        let mut s = fresh(FatKind::Fat16, 40_000);
        s.write("Ä.TXT", 0, b"umlaut").unwrap();
        assert_eq!(s.write("ä.txt", APPEND, b"!"), Ok(7), "the same file");
        assert_eq!(names(&mut s, ""), ["Ä.TXT"]);
        assert_eq!(s.make_directory("ä.TxT"), Err(Status::Exists));
        let stamp = s.stamp("Ä.TXT").unwrap();
        // Its case changed: the same file, its stamp with it.
        s.rename("Ä.TXT", "ä.txt").unwrap();
        assert_eq!(names(&mut s, ""), ["ä.txt"]);
        assert_eq!(s.stamp("Ä.txt"), Ok(stamp));
        assert_eq!(contents(&mut s, "Ä.TXT"), b"umlaut!");
        s.write("Привет", 0, b"x").unwrap();
        assert_eq!(s.write("ПРИВЕТ", APPEND, b"y"), Ok(2));
        assert_eq!(names(&mut s, ""), ["ä.txt", "Привет"]);
    }

    #[test]
    fn the_protocol_works_over_fat() {
        let mut s = fresh(FatKind::Fat32, 140_000);
        let mut message = [0u8; MESSAGE_MAX];
        let mut reply = [0u8; MESSAGE_MAX];
        let request = Request { op: WRITE, name: "Long Name.txt", number: 0, data: b"through serve" };
        let n = request.encode(&mut message).unwrap();
        let length = serve(&mut s, Access::ReadWrite, &message[..n], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok, "{:?}", &reply[..length]);
        assert_eq!(contents(&mut s, "long name.TXT"), b"through serve");
    }
}
