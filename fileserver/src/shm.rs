//! /shm (J59): shared memory objects by name, POSIX's shm_open,
//! ftruncate on one, and shm_unlink - the file protocol's SHM_OPEN,
//! SHM_SIZE and SHM_UNLINK.
//!
//! Kept in the file service's memory only, never on a disk: a name is
//! gone when the service is (and a restarted one starts with none - the
//! objects themselves stay for whoever holds them). Everyone who opens
//! a name gets the same object, so what one writes the others see.
//!
//! Permission is the channel's, as for files (`Access`): creating,
//! sizing, removing and asking to write need a channel that may change
//! files (ReadOnly otherwise). The mode a creator gives is kept and
//! said, as a file's is.
//!
//! The objects are the caller's to make and hand out (memory objects,
//! in the service): here they are numbers - a handle, never 0.
//!
//! Each name made gets an id, never given twice while the service runs:
//! SHM_OPEN answers it (as the Described's stamp), and SHM_SIZE must
//! bring it. A program that opened a name before it was sized sizes
//! that object, or none: if the name was removed and made again
//! meanwhile, it is another object (NotFound), as POSIX has it - a
//! descriptor stays with the object it opened (the review of
//! shm-idl-1).

use alloc::string::String;
use alloc::vec::Vec;

use crate::protocol::{shm_name_ok, SHM_CREATE, SHM_EXCLUSIVE, SHM_SIZE_MAX, SHM_WRITE};
use crate::{Access, Status};

/// Most names at once.
pub const NAMES_MAX: usize = 256;

/// The bytes of all named objects together, by default: 64 MiB.
pub const TOTAL_DEFAULT: u64 = 64 << 20;

struct Entry {
    name: String,
    /// Which object of that name: never given twice.
    id: u64,
    mode: u32,
    size: u64,
    /// The object, once sized: the service's handle to it.
    object: u64,
}

/// What SHM_OPEN answers: the object's size (0 until sized), its mode,
/// its id, and its object if it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opened {
    pub size: u64,
    pub mode: u32,
    pub id: u64,
    pub object: Option<u64>,
}

/// The names in /shm.
pub struct Shared {
    entries: Vec<Entry>,
    /// The bytes all named objects may hold together, counted in whole
    /// pages (`page`): what the objects take.
    limit: u64,
    used: u64,
    page: u64,
    /// The next name's id.
    next: u64,
}

/// `size` in whole pages of `page` bytes (a power of two); None past u64.
fn pages(size: u64, page: u64) -> Option<u64> {
    size.checked_add(page - 1).map(|end| end & !(page - 1))
}

impl Shared {
    /// /shm with room for `limit` bytes, on a machine of `page`-byte
    /// pages (a power of two; 4096 if not).
    pub const fn new(limit: u64, page: u64) -> Shared {
        let page = if page.is_power_of_two() { page } else { 4096 };
        Shared { entries: Vec::new(), limit, used: 0, page, next: 1 }
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.name == name)
    }

    /// SHM_OPEN: `name`, with `flags` (SHM_CREATE, SHM_EXCLUSIVE,
    /// SHM_WRITE) and, when made, `mode` (its permission bits).
    pub fn open(&mut self, access: Access, name: &str, flags: u64, mode: u32) -> Result<Opened, Status> {
        if flags & !(SHM_CREATE | SHM_EXCLUSIVE | SHM_WRITE) != 0 || (flags & SHM_EXCLUSIVE != 0 && flags & SHM_CREATE == 0) {
            return Err(Status::BadRequest);
        }
        if !shm_name_ok(name) {
            return Err(Status::BadName);
        }
        if (flags & (SHM_CREATE | SHM_WRITE) != 0) && access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        let at = match self.at(name) {
            Some(_) if flags & SHM_EXCLUSIVE != 0 => return Err(Status::Exists),
            Some(at) => at,
            None if flags & SHM_CREATE == 0 => return Err(Status::NotFound),
            None if self.entries.len() == NAMES_MAX => return Err(Status::Full),
            None => {
                let id = self.next;
                self.next += 1;
                self.entries.push(Entry { name: String::from(name), id, mode: mode & 0o7777, size: 0, object: 0 });
                self.entries.len() - 1
            }
        };
        let entry = &self.entries[at];
        Ok(Opened { size: entry.size, mode: entry.mode, id: entry.id, object: (entry.object != 0).then_some(entry.object) })
    }

    /// SHM_SIZE: `name`'s size set to `size`, its object made then by
    /// `make` (zero-filled, `size` bytes: a handle, or why not). Set
    /// once: the same size again is the object it has; another size,
    /// NotSupported - it may be mapped by others. `id` is the one its
    /// SHM_OPEN answered: NotFound if the name is now another object's.
    pub fn size(&mut self, access: Access, name: &str, id: u64, size: u64, make: impl FnOnce(u64) -> Result<u64, Status>) -> Result<u64, Status> {
        if access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        let at = self.at(name).ok_or(Status::NotFound)?;
        let entry = &self.entries[at];
        if entry.id != id {
            return Err(Status::NotFound);
        }
        if entry.object != 0 {
            return if entry.size == size { Ok(entry.object) } else { Err(Status::NotSupported) };
        }
        if size == 0 {
            return Err(Status::BadRequest);
        }
        if size > SHM_SIZE_MAX {
            return Err(Status::TooBig);
        }
        let taken = pages(size, self.page).ok_or(Status::TooBig)?;
        if self.used.saturating_add(taken) > self.limit {
            return Err(Status::Full);
        }
        let object = make(size)?;
        if object == 0 {
            return Err(Status::Full);
        }
        self.used += taken;
        let entry = &mut self.entries[at];
        entry.size = size;
        entry.object = object;
        Ok(object)
    }

    /// SHM_UNLINK: `name` gone - its object, if it had one, the caller's
    /// to close: whoever else holds it keeps it.
    pub fn unlink(&mut self, access: Access, name: &str) -> Result<Option<u64>, Status> {
        if access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        let at = self.at(name).ok_or(Status::NotFound)?;
        let entry = self.entries.swap_remove(at);
        self.used -= pages(entry.size, self.page).unwrap_or(0);
        Ok((entry.object != 0).then_some(entry.object))
    }

    /// How many names, and their bytes.
    pub fn held(&self) -> (usize, u64) {
        (self.entries.len(), self.used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RW: Access = Access::ReadWrite;
    const RO: Access = Access::ReadOnly;
    const NEW: u64 = SHM_CREATE | SHM_WRITE;
    const PAGE: u64 = 4096;

    #[test]
    fn a_name_made_sized_and_opened_again_is_the_same_object() {
        let mut shm = Shared::new(TOTAL_DEFAULT, PAGE);
        let made = shm.open(RW, "sem.a", NEW | SHM_EXCLUSIVE, 0o600).unwrap();
        assert_eq!(made, Opened { size: 0, mode: 0o600, id: 1, object: None }, "no object until sized");
        assert_eq!(shm.size(RW, "sem.a", 1, 12, |size| { assert_eq!(size, 12); Ok(77) }), Ok(77));
        assert_eq!(shm.open(RW, "sem.a", SHM_WRITE, 0).unwrap(), Opened { size: 12, mode: 0o600, id: 1, object: Some(77) });
        assert_eq!(shm.open(RO, "sem.a", 0, 0).unwrap().object, Some(77), "read through a read-only channel");
        assert_eq!(shm.size(RW, "sem.a", 1, 12, |_| panic!("made twice")), Ok(77), "the same size again");
        assert_eq!(shm.size(RW, "sem.a", 1, 13, |_| panic!("made twice")), Err(Status::NotSupported));
        assert_eq!(shm.held(), (1, 4096), "a page: what the object takes");
    }

    #[test]
    fn exclusive_create_and_missing_names_are_said() {
        let mut shm = Shared::new(TOTAL_DEFAULT, PAGE);
        assert_eq!(shm.open(RW, "x", SHM_WRITE, 0), Err(Status::NotFound));
        shm.open(RW, "x", NEW, 0o644).unwrap();
        assert_eq!(shm.open(RW, "x", NEW | SHM_EXCLUSIVE, 0o644), Err(Status::Exists), "lost the race");
        assert_eq!(shm.open(RW, "x", NEW, 0o600).unwrap().mode, 0o644, "an open with CREATE of a name there changes nothing");
        assert_eq!(shm.open(RW, "y", SHM_EXCLUSIVE, 0), Err(Status::BadRequest), "EXCLUSIVE without CREATE");
        assert_eq!(shm.open(RW, "y", 8, 0), Err(Status::BadRequest), "an unknown flag");
    }

    #[test]
    fn a_read_only_channel_makes_sizes_writes_and_removes_nothing() {
        let mut shm = Shared::new(TOTAL_DEFAULT, PAGE);
        assert_eq!(shm.open(RO, "x", SHM_CREATE, 0o600), Err(Status::ReadOnly));
        assert_eq!(shm.open(RO, "x", SHM_WRITE, 0), Err(Status::ReadOnly));
        shm.open(RW, "x", NEW, 0o600).unwrap();
        assert_eq!(shm.size(RO, "x", 1, 4096, |_| Ok(1)), Err(Status::ReadOnly));
        assert_eq!(shm.unlink(RO, "x"), Err(Status::ReadOnly));
        assert_eq!(shm.held(), (1, 0));
    }

    #[test]
    fn unlink_frees_the_name_and_gives_back_the_object() {
        let mut shm = Shared::new(TOTAL_DEFAULT, PAGE);
        shm.open(RW, "x", NEW, 0o600).unwrap();
        shm.size(RW, "x", 1, 8192, |_| Ok(5)).unwrap();
        assert_eq!(shm.unlink(RW, "x"), Ok(Some(5)), "the service's handle, to close");
        assert_eq!(shm.held(), (0, 0));
        assert_eq!(shm.open(RW, "x", SHM_WRITE, 0), Err(Status::NotFound));
        assert_eq!(shm.open(RW, "x", NEW | SHM_EXCLUSIVE, 0o600).unwrap().object, None, "a new object, not the old");
        assert_eq!(shm.unlink(RW, "x"), Ok(None), "unsized: nothing to close");
        assert_eq!(shm.unlink(RW, "x"), Err(Status::NotFound));
    }

    #[test]
    fn names_sizes_and_the_limit_are_kept() {
        let mut shm = Shared::new(16384, PAGE);
        for bad in ["", "a/b", ".", ".."] {
            assert_eq!(shm.open(RW, bad, NEW, 0o600), Err(Status::BadName), "{bad:?}");
        }
        shm.open(RW, "a", NEW, 0o600).unwrap();
        assert_eq!(shm.size(RW, "a", 1, 0, |_| Ok(1)), Err(Status::BadRequest), "no empty object");
        assert_eq!(shm.size(RW, "a", 1, SHM_SIZE_MAX + 1, |_| Ok(1)), Err(Status::TooBig));
        assert_eq!(shm.size(RW, "a", 1, 16385, |_| Ok(1)), Err(Status::Full), "past the limit");
        assert_eq!(shm.size(RW, "a", 1, 8192, |_| Err(Status::Full)), Err(Status::Full), "no memory: nothing kept");
        assert_eq!(shm.held(), (1, 0));
        assert_eq!(shm.size(RW, "a", 1, 8192, |_| Ok(3)), Ok(3));
        assert_eq!(shm.size(RW, "missing", 1, 8192, |_| Ok(4)), Err(Status::NotFound));
        assert_eq!(shm.open(RW, "a", NEW, 0o600).unwrap().mode, 0o600);
        let mut many = Shared::new(TOTAL_DEFAULT, PAGE);
        for n in 0..NAMES_MAX {
            many.open(RW, &alloc::format!("n{n}"), NEW, 0o600).unwrap();
        }
        assert_eq!(many.open(RW, "one-more", NEW, 0o600), Err(Status::Full));
        assert!(many.open(RW, "n0", SHM_WRITE, 0).is_ok(), "an existing name still opens");
    }

    #[test]
    fn a_mode_keeps_only_permission_bits() {
        let mut shm = Shared::new(TOTAL_DEFAULT, PAGE);
        assert_eq!(shm.open(RW, "x", NEW, 0o100600).unwrap().mode, 0o600);
    }

    #[test]
    fn a_name_removed_and_made_again_is_another_object_and_the_old_id_sizes_nothing() {
        // A opened "x" before it was sized; B removed it; C made it again.
        // A's ftruncate must not size C's object (the review of shm-idl-1).
        let mut shm = Shared::new(TOTAL_DEFAULT, PAGE);
        let a = shm.open(RW, "x", NEW, 0o600).unwrap();
        assert_eq!(shm.unlink(RW, "x"), Ok(None));
        let c = shm.open(RW, "x", NEW, 0o600).unwrap();
        assert_ne!(a.id, c.id, "never the same id twice");
        assert_eq!(shm.size(RW, "x", a.id, 4096, |_| panic!("made for the wrong object")), Err(Status::NotFound));
        assert_eq!(shm.size(RW, "x", c.id, 4096, |_| Ok(9)), Ok(9));
        assert_eq!(shm.open(RW, "x", SHM_WRITE, 0).unwrap().id, c.id);
        assert_eq!(shm.size(RW, "x", a.id, 4096, |_| panic!("made twice")), Err(Status::NotFound), "sized or not, the old id is no one's");
    }

    #[test]
    fn the_limit_counts_whole_pages() {
        // 256 one-byte objects take 256 pages, not 256 bytes.
        let mut shm = Shared::new(3 * 16384, 16384);
        for (n, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
            let id = shm.open(RW, name, NEW, 0o600).unwrap().id;
            let sized = shm.size(RW, name, id, 1, |_| Ok(10 + n as u64));
            if n < 3 {
                assert_eq!(sized, Ok(10 + n as u64));
            } else {
                assert_eq!(sized, Err(Status::Full), "a fourth 16 KiB page is past the limit");
            }
        }
        assert_eq!(shm.held(), (4, 3 * 16384));
        assert_eq!(shm.unlink(RW, "a"), Ok(Some(10)));
        assert_eq!(shm.held(), (3, 2 * 16384), "its page given back");
        assert_eq!(Shared::new(1, 3000).page, 4096, "a page size that is no power of two: 4096");
        assert_eq!(pages(u64::MAX, 4096), None);
    }
}
