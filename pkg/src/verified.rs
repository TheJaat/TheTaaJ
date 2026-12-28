//! Programs from packages already checked (spawn-fast-1): which sealed
//! images a spawner hashed and found to be the bytes their package
//! signed, so that the next start of the same program skips the read and
//! the hash.
//!
//! A start of a package's program (J99, j99-system-2) used to read the
//! whole file into a new object, seal it and hash it, every time - the
//! packages store keeps no images (fs answers its MAP NotPermitted) and
//! its stamps start again with the service, so images-1's cache, which
//! trusts only TaajFS's stamps, never kept one: 1.1 ms of bench-1's
//! 1.7 ms start, for a 470 KB program.
//!
//! **The key is the content.** An entry is a sealed object whose bytes
//! hashed to `digest` over `size` bytes when it was kept: sealed, they
//! can never change (J58), so the object is that digest's bytes for as
//! long as it lives. A start asks /system for the file's GRANTS first,
//! as it did after the read before - the SHA-256 the package signed for
//! it now - and is handed the object only if it is kept under that same
//! digest. So a start never runs bytes other than the ones the file's
//! package signs at that moment: a package replaced (`pkg add`, a new
//! set in use), a file renamed over or written, all show as another
//! digest, and the entry is let go (`lookup`'s `stale`). Two paths with
//! the same bytes are the same program; each is kept under its own path
//! all the same, so that a path whose digest moved lets its old object
//! go at once rather than when it is the least recently used.
//!
//! **And the priority it was made at**, as images-1's: the kernel gives
//! a program started from an object its maker's priority (MEMORY_CREATE's
//! `made_at`), so an entry is handed only to a start at that priority.
//!
//! **Bounded**: at most ENTRIES objects, each at most ENTRY_MAX bytes,
//! TOTAL in all - and at most an eighth of the room the spawner has under
//! its memory limit (`keep`'s `room`), as images-1 bounds its own, the
//! least recently started let go first.
//!
//! Pure: `H` is the caller's handle; whatever the table lets go of comes
//! back to the caller to close (`Lookup::Miss`, `keep`, `clear`), and it
//! never duplicates one - the caller hands out its own copies. Tested
//! here on the host; `taaj::images` holds one for each spawner.

use alloc::string::String;
use alloc::vec::Vec;

/// At most this many programs kept.
pub const ENTRIES: usize = 16;
/// No program bigger than this is kept (it is still started, read and
/// hashed as before).
pub const ENTRY_MAX: u64 = 8 << 20;
/// At most this many bytes kept in all.
pub const TOTAL: u64 = 16 << 20;

struct Entry<H> {
    path: String,
    digest: [u8; 32],
    size: u64,
    priority: u64,
    handle: H,
    /// When last handed out (the table's own count).
    used: u64,
}

/// What `lookup` found.
#[derive(Debug, PartialEq, Eq)]
pub enum Lookup<H> {
    /// The object kept for the path under that digest and priority: the
    /// table's own handle (the caller hands out a copy), and its size.
    Hit(H, u64),
    /// None: `stale`, the object kept for the path under another digest
    /// or priority, if there was one - taken out, the caller's to close.
    Miss { stale: Option<H> },
}

/// The checked images of one spawner.
pub struct Verified<H> {
    entries: Vec<Entry<H>>,
    bytes: u64,
    clock: u64,
    hits: u64,
}

impl<H: Copy> Default for Verified<H> {
    fn default() -> Verified<H> {
        Verified::new()
    }
}

impl<H: Copy> Verified<H> {
    pub const fn new() -> Verified<H> {
        Verified { entries: Vec::new(), bytes: 0, clock: 0, hits: 0 }
    }

    /// The object kept for `path` whose bytes hash to `digest`, made at
    /// `priority`. Nothing is kept for a priority not known (None).
    pub fn lookup(&mut self, path: &str, digest: &[u8; 32], priority: Option<u64>) -> Lookup<H> {
        let Some(at) = self.entries.iter().position(|entry| entry.path == path) else {
            return Lookup::Miss { stale: None };
        };
        let entry = &self.entries[at];
        if priority != Some(entry.priority) || entry.digest != *digest {
            return Lookup::Miss { stale: Some(self.take(at)) };
        }
        self.clock += 1;
        self.hits += 1;
        let entry = &mut self.entries[at];
        entry.used = self.clock;
        Lookup::Hit(entry.handle, entry.size)
    }

    /// Keeps `handle`, a sealed object of `size` bytes just found to hash
    /// to `digest`, for `path`, made at `priority`, if it may be: known
    /// priority, at most ENTRY_MAX bytes and an eighth of `room` (what the
    /// spawner has left under its memory limit). Returns whether it was
    /// kept - if not, `handle` is still the caller's alone - and the
    /// handles let go to make room (an older object of `path`, the least
    /// recently started), the caller's to close.
    pub fn keep(&mut self, path: &str, digest: [u8; 32], size: u64, priority: Option<u64>, handle: H, room: u64) -> (bool, Vec<H>) {
        let mut gone = Vec::new();
        let Some(priority) = priority else { return (false, gone) };
        if size == 0 || size > ENTRY_MAX || size > room / 8 {
            return (false, gone);
        }
        if let Some(at) = self.entries.iter().position(|entry| entry.path == path) {
            gone.push(self.take(at));
        }
        let most = TOTAL.min(room / 8);
        while !self.entries.is_empty() && (self.entries.len() >= ENTRIES || self.bytes + size > most) {
            let oldest = self.entries.iter().enumerate().min_by_key(|(_, entry)| entry.used).map_or(0, |(at, _)| at);
            gone.push(self.take(oldest));
        }
        self.clock += 1;
        self.bytes += size;
        self.entries.push(Entry { path: String::from(path), digest, size, priority, handle, used: self.clock });
        (true, gone)
    }

    /// Lets everything go: the handles, the caller's to close.
    pub fn clear(&mut self) -> Vec<H> {
        self.bytes = 0;
        self.entries.drain(..).map(|entry| entry.handle).collect()
    }

    /// How many objects are kept, and their bytes.
    pub fn held(&self) -> (usize, u64) {
        (self.entries.len(), self.bytes)
    }

    /// How many starts were handed a kept object.
    pub fn hits(&self) -> u64 {
        self.hits
    }

    fn take(&mut self, at: usize) -> H {
        let entry = self.entries.swap_remove(at);
        self.bytes -= entry.size;
        entry.handle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [u8; 32] = [1; 32];
    const B: [u8; 32] = [2; 32];
    const ROOM: u64 = 1 << 40;

    fn kept(table: &mut Verified<u32>, path: &str, digest: [u8; 32], size: u64, handle: u32) -> Vec<u32> {
        let (yes, gone) = table.keep(path, digest, size, Some(5), handle, ROOM);
        assert!(yes);
        gone
    }

    #[test]
    fn a_kept_program_is_handed_out_again_only_under_its_digest_and_priority() {
        let mut table = Verified::new();
        assert_eq!(table.lookup("system/bin/a", &A, Some(5)), Lookup::Miss { stale: None });
        assert!(kept(&mut table, "system/bin/a", A, 4096, 7).is_empty());
        assert_eq!(table.lookup("system/bin/a", &A, Some(5)), Lookup::Hit(7, 4096));
        assert_eq!(table.lookup("system/bin/a", &A, Some(5)), Lookup::Hit(7, 4096));
        assert_eq!(table.hits(), 2);
        // Another path with the same bytes: not this entry.
        assert_eq!(table.lookup("system/bin/b", &A, Some(5)), Lookup::Miss { stale: None });
        assert_eq!(table.held(), (1, 4096));
    }

    #[test]
    fn a_file_changed_replaced_or_renamed_over_lets_its_old_object_go() {
        // Whatever changed the bytes at the path - written in place, a new
        // package in use, another file renamed over it - /system says
        // another digest for it, and the old object comes back to close.
        let mut table = Verified::new();
        kept(&mut table, "system/bin/a", A, 4096, 7);
        assert_eq!(table.lookup("system/bin/a", &B, Some(5)), Lookup::Miss { stale: Some(7) });
        assert_eq!(table.held(), (0, 0));
        // And it is not found again under the old digest either.
        assert_eq!(table.lookup("system/bin/a", &A, Some(5)), Lookup::Miss { stale: None });
        assert_eq!(table.hits(), 0);
    }

    #[test]
    fn another_priority_is_a_miss_and_an_unknown_one_is_never_kept() {
        let mut table = Verified::new();
        kept(&mut table, "system/bin/a", A, 4096, 7);
        assert_eq!(table.lookup("system/bin/a", &A, Some(6)), Lookup::Miss { stale: Some(7) });
        kept(&mut table, "system/bin/a", A, 4096, 8);
        assert_eq!(table.lookup("system/bin/a", &A, None), Lookup::Miss { stale: Some(8) });
        assert_eq!(table.keep("system/bin/a", A, 4096, None, 9, ROOM), (false, Vec::new()));
        assert_eq!(table.held(), (0, 0));
    }

    #[test]
    fn keeping_a_path_again_hands_back_its_older_object() {
        let mut table = Verified::new();
        kept(&mut table, "system/bin/a", A, 4096, 7);
        assert_eq!(kept(&mut table, "system/bin/a", B, 8192, 8), [7]);
        assert_eq!(table.held(), (1, 8192));
        assert_eq!(table.lookup("system/bin/a", &B, Some(5)), Lookup::Hit(8, 8192));
    }

    #[test]
    fn too_big_empty_or_over_an_eighth_of_the_room_is_not_kept() {
        let mut table: Verified<u32> = Verified::new();
        assert_eq!(table.keep("p", A, ENTRY_MAX + 1, Some(5), 1, ROOM), (false, Vec::new()));
        assert_eq!(table.keep("p", A, 0, Some(5), 1, ROOM), (false, Vec::new()));
        assert_eq!(table.keep("p", A, 4097, Some(5), 1, 4096 * 8), (false, Vec::new()));
        assert_eq!(table.keep("p", A, ENTRY_MAX, Some(5), 1, ROOM), (true, Vec::new()));
        assert_eq!(table.keep("q", A, 4096, Some(5), 2, 4096 * 8), (true, alloc::vec![1]));
        assert_eq!(table.held(), (1, 4096));
    }

    #[test]
    fn the_least_recently_started_goes_first_within_the_bounds() {
        let mut table = Verified::new();
        for n in 0..ENTRIES as u32 {
            assert!(kept(&mut table, &alloc::format!("p{n}"), A, 4096, n).is_empty());
        }
        // p0 started again: p1 is now the oldest.
        assert_eq!(table.lookup("p0", &A, Some(5)), Lookup::Hit(0, 4096));
        assert_eq!(kept(&mut table, "new", A, 4096, 100), [1]);
        assert_eq!(table.held(), (ENTRIES, ENTRIES as u64 * 4096));
        // By bytes: two of ENTRY_MAX fill TOTAL; the oldest small one goes.
        let mut table = Verified::new();
        kept(&mut table, "a", A, 4096, 1);
        kept(&mut table, "b", A, ENTRY_MAX, 2);
        let gone = kept(&mut table, "c", A, ENTRY_MAX, 3);
        assert_eq!(gone, [1]);
        assert_eq!(table.held(), (2, TOTAL));
        // And the room's eighth bounds the total as well as each.
        let mut table = Verified::new();
        assert!(table.keep("a", A, 4096, Some(5), 1, 8 * 8192).0);
        let (yes, gone) = table.keep("b", A, 8192, Some(5), 2, 8 * 8192);
        assert!(yes);
        assert_eq!(gone, [1]);
    }

    #[test]
    fn clear_hands_back_every_handle() {
        let mut table = Verified::new();
        kept(&mut table, "a", A, 4096, 1);
        kept(&mut table, "b", B, 4096, 2);
        let mut gone = table.clear();
        gone.sort();
        assert_eq!(gone, [1, 2]);
        assert_eq!(table.held(), (0, 0));
        assert_eq!(table.lookup("a", &A, Some(5)), Lookup::Miss { stale: None });
        assert_eq!(Verified::<u32>::default().held(), (0, 0));
    }
}
