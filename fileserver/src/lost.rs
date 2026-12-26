//! A disk that cannot be used now (disk-gone-1): every request is
//! answered with DiskError, and nothing is made up.
//!
//! The file service once went on with files in memory whenever it could
//! not read its disk. Right for a machine that has none; after a disk
//! failed under a running one it hid every file there was, and said
//! "written" to files that were gone at the next start.

use crate::{protocol, Kind, Status, Store};

/// `back` says whether the disk can be used again: asked after each
/// group of requests, and by the watchdog's at least every few seconds.
/// Then the service ends (`Store::over`), and the next one mounts it.
pub struct LostStore<F: FnMut() -> bool> {
    back: F,
    /// What every request is answered: DiskError, or Locked while an
    /// encrypted system disk waits for a log-in (K109).
    refused: Status,
}

impl<F: FnMut() -> bool> LostStore<F> {
    pub fn new(back: F) -> LostStore<F> {
        LostStore { back, refused: Status::DiskError }
    }

    /// The disk is there and locked (K109): every request is answered
    /// Locked until it is unlocked - `back` then says so, and the service
    /// goes on with the disk.
    pub fn locked(back: F) -> LostStore<F> {
        LostStore { back, refused: Status::Locked }
    }
}

impl<F: FnMut() -> bool> Store for LostStore<F> {
    /// K108's views: it stands for the system disk (TaajFS) while that is gone: a held view lives through it.
    fn exact_names(&self) -> bool {
        true
    }

    fn list(&mut self, _: &str, _: usize, _: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        Err(self.refused)
    }
    fn stat(&mut self, _: &str) -> Result<(Kind, u64), Status> {
        Err(self.refused)
    }
    fn stamp(&mut self, _: &str) -> Result<u64, Status> {
        Err(self.refused)
    }
    fn time(&mut self, _: &str) -> Result<u64, Status> {
        Err(self.refused)
    }
    fn touch(&mut self, _: &str) -> Result<(), Status> {
        Err(self.refused)
    }
    fn make_directory(&mut self, _: &str) -> Result<(), Status> {
        Err(self.refused)
    }
    fn link(&mut self, _: &str, _: &str) -> Result<(), Status> {
        Err(self.refused)
    }
    fn symlink(&mut self, _: &str, _: &[u8]) -> Result<(), Status> {
        Err(self.refused)
    }
    fn make_socket(&mut self, _: &str, _: u16) -> Result<(), Status> {
        Err(self.refused)
    }
    fn read_link(&mut self, _: &str) -> Result<alloc::vec::Vec<u8>, Status> {
        Err(self.refused)
    }
    fn read(&mut self, _: &str, _: u64, _: &mut [u8]) -> Result<usize, Status> {
        Err(self.refused)
    }
    fn write(&mut self, _: &str, _: u64, _: &[u8]) -> Result<u64, Status> {
        Err(self.refused)
    }
    fn truncate(&mut self, _: &str, _: u64) -> Result<(), Status> {
        Err(self.refused)
    }
    fn remove(&mut self, _: &str) -> Result<(), Status> {
        Err(self.refused)
    }
    fn rename(&mut self, _: &str, _: &str) -> Result<(), Status> {
        Err(self.refused)
    }
    fn sync(&mut self) -> Result<(), Status> {
        Err(self.refused)
    }
    fn holds_changes(&self) -> bool {
        false
    }
    fn indexes(&mut self) -> Result<alloc::vec::Vec<(alloc::string::String, u32)>, Status> {
        Err(self.refused)
    }
    fn space(&mut self) -> Result<protocol::Space, Status> {
        Err(self.refused)
    }
    fn over(&mut self) -> bool {
        (self.back)()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::Nodes;
    use crate::RamStore;

    #[test]
    fn nothing_is_read_written_or_made_up() {
        let mut lost = LostStore::new(|| false);
        assert_eq!(lost.stat("a"), Err(Status::DiskError));
        assert_eq!(lost.list("", 0, &mut |_, _, _| panic!("a name")), Err(Status::DiskError));
        assert_eq!(lost.read("a", 0, &mut [0; 4]), Err(Status::DiskError));
        assert_eq!(lost.write("a", 0, b"x"), Err(Status::DiskError));
        assert_eq!(lost.write_whole("a", b"x"), Err(Status::DiskError));
        assert_eq!(lost.make_directory("d"), Err(Status::DiskError));
        assert_eq!(lost.symlink("l", b"a"), Err(Status::DiskError));
        assert_eq!(lost.link("a", "b"), Err(Status::DiskError));
        assert_eq!(lost.rename("a", "b"), Err(Status::DiskError));
        assert_eq!(lost.remove("a"), Err(Status::DiskError));
        assert!(lost.metadata("a").is_err() && lost.attributes("a").is_err() && lost.space().is_err());
        assert!(!lost.holds_changes());
    }

    /// A locked system disk (K109): every request answered Locked, and
    /// over once unlocked.
    #[test]
    fn a_locked_disk_answers_locked_until_it_is_unlocked() {
        let mut unlocked = false;
        let mut locked = LostStore::locked(|| {
            let was = unlocked;
            unlocked = true;
            was
        });
        assert_eq!(locked.stat("etc/users"), Err(Status::Locked));
        assert_eq!(locked.read("a", 0, &mut [0; 4]), Err(Status::Locked));
        assert_eq!(locked.write("a", 0, b"x"), Err(Status::Locked));
        assert_eq!(locked.list("", 0, &mut |_, _, _| panic!("a name")), Err(Status::Locked));
        assert!(!locked.holds_changes());
        assert_eq!([locked.over(), locked.over()], [false, true]);
    }

    #[test]
    fn it_is_over_once_the_disk_is_back() {
        let mut asked = 0;
        let mut lost = LostStore::new(|| {
            asked += 1;
            asked == 3
        });
        assert_eq!([lost.over(), lost.over(), lost.over()], [false, false, true]);
        assert!(!RamStore::new().over());
    }

    /// An open file outlives the disk's absence: taken back with no disk
    /// to look at, described the same, and good once it is there again.
    /// One whose file is really gone is still let go.
    #[test]
    fn open_files_are_kept_while_the_disk_is_gone() {
        let mut files = RamStore::new();
        files.write("log", 0, b"line").unwrap();
        let described = [&[Kind::File as u8, 0, 1, 0][..], b"log"].concat();
        let mut lost = LostStore::new(|| false);
        let mut without = Nodes::new(&mut lost);
        let node = without.restore(&mut lost, &described).expect("kept");
        let again = without.describe(node).expect("described");
        // The same, and now with its client (unix-named-2's second review:
        // a record from before kept none; it was given the first).
        assert_eq!(again, [&[Kind::File as u8, 0, 1, 4][..], &2u64.to_le_bytes(), b"log"].concat());
        assert!(Nodes::new(&mut files).restore(&mut files, &again).is_some());
        files.remove("log").unwrap();
        assert!(Nodes::new(&mut files).restore(&mut files, &again).is_none());
    }
}
