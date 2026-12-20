//! The sealed copies of files a service keeps for MAP (J79): which
//! bytes of which file each is, and when one must go.
//!
//! A MAP answer is a sealed memory object: the bytes of a file as they
//! were when it was made, never to change. Everyone who asks for the
//! same bytes of the same file, unchanged since, is given the same
//! object - its pages mapped by all of them, read-only or copy-on-write,
//! in memory once. This is the bookkeeping of that, apart from the
//! objects themselves (`H`, a handle on the machine; anything in a
//! test), so that it can be tested on the host.
//!
//! When a copy goes stale. The service tells the cache of every change
//! it makes - the same list a watch is told from (`watch::Change`) -
//! and every copy of a path changed, removed or renamed, or under a
//! directory removed or renamed, goes at once: a later MAP makes a new
//! one. What was given out stays what it was; a copy is never changed,
//! only forgotten. A path names one file only while that file has one
//! name, so a file with two (J109) - written through the other - is
//! not kept (`cacheable`). The change stamp and the size are part of
//! the key besides, should a change ever come that no list tells.
//!
//! The cache is bounded (CACHE_MAX bytes, ENTRIES_MAX copies); the
//! least recently given goes first. A copy that goes is only no longer
//! given out: whoever has it keeps it, and the memory goes with the last
//! of them.

use alloc::string::String;
use alloc::vec::Vec;

use crate::watch::{Change, What};

/// Most bytes of copies kept at once.
pub const CACHE_MAX: u64 = 16 << 20;
/// Most copies kept at once.
pub const ENTRIES_MAX: usize = 64;

/// Which bytes of which file a copy is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// The file's path from the service's root.
    pub path: String,
    /// Its change stamp and size when the copy was made.
    pub stamp: u64,
    pub size: u64,
    /// From where in it, and how many bytes the object has.
    pub offset: u64,
    pub length: u64,
}

struct Entry<H> {
    key: Key,
    /// How many of the object's bytes are the file's.
    file_bytes: u64,
    handle: H,
    /// When it was last given out, by the cache's clock.
    used: u64,
}

pub struct MapCache<H> {
    entries: Vec<Entry<H>>,
    bytes: u64,
    clock: u64,
}

impl<H: Copy> Default for MapCache<H> {
    fn default() -> Self {
        MapCache::new()
    }
}

/// Whether the file at `path`, with `links` names, may be kept: one
/// name, and not a removed file still open (whose place in REMOVED a
/// later one may have once this one is closed, with no change told).
pub fn cacheable(path: &str, links: u32) -> bool {
    links <= 1 && !crate::nodes::in_removed(path)
}

/// Whether `path` is `place` or something in it.
fn under(path: &str, place: &str) -> bool {
    place.is_empty() || path == place || (path.len() > place.len() && path.starts_with(place) && path.as_bytes()[place.len()] == b'/')
}

impl<H: Copy> MapCache<H> {
    pub const fn new() -> MapCache<H> {
        MapCache { entries: Vec::new(), bytes: 0, clock: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The bytes of the copies kept.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The copy of exactly these bytes, if one is kept: its object, and
    /// how many of its bytes are the file's.
    pub fn find(&mut self, key: &Key) -> Option<(H, u64)> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.entries.iter_mut().find(|entry| entry.key == *key)?;
        entry.used = clock;
        Some((entry.handle, entry.file_bytes))
    }

    /// Keeps `handle`, a copy of `key`'s bytes - `file_bytes` of them the
    /// file's. Returns the objects no longer kept, for the caller to let
    /// go: the least recently given, to make room; `handle` itself if it
    /// could never fit, or if a copy of the same bytes is kept already.
    #[must_use]
    pub fn insert(&mut self, key: Key, file_bytes: u64, handle: H) -> Vec<H> {
        if key.length > CACHE_MAX || self.entries.iter().any(|entry| entry.key == key) {
            return alloc::vec![handle];
        }
        let mut gone = Vec::new();
        while !self.entries.is_empty() && (self.entries.len() >= ENTRIES_MAX || self.bytes + key.length > CACHE_MAX) {
            let oldest = self.entries.iter().enumerate().min_by_key(|(_, entry)| entry.used).map_or(0, |(index, _)| index);
            gone.push(self.remove(oldest));
        }
        self.clock += 1;
        self.bytes += key.length;
        self.entries.push(Entry { key, file_bytes, handle, used: self.clock });
        gone
    }

    /// Forgets every copy the changes make stale. Returns their objects,
    /// for the caller to let go.
    #[must_use]
    pub fn forget(&mut self, changes: &[Change]) -> Vec<H> {
        let mut gone = Vec::new();
        if self.entries.is_empty() {
            return gone;
        }
        let mut index = 0;
        while index < self.entries.len() {
            let path = &self.entries[index].key.path;
            if changes.iter().any(|change| stales(change, path)) {
                gone.push(self.remove(index));
            } else {
                index += 1;
            }
        }
        gone
    }

    /// Forgets them all. Returns their objects.
    #[must_use]
    pub fn clear(&mut self) -> Vec<H> {
        self.bytes = 0;
        self.entries.drain(..).map(|entry| entry.handle).collect()
    }

    fn remove(&mut self, index: usize) -> H {
        let entry = self.entries.swap_remove(index);
        self.bytes -= entry.key.length;
        entry.handle
    }
}

/// Whether `change` makes a copy of the file at `path` stale: a change to
/// that path, or to a directory it is in (a removal, a rename) - and for
/// a rename, to where it went as well, which it replaced.
fn stales(change: &Change, path: &str) -> bool {
    let at = |place: &str| match change.what {
        // Only the file itself: something made in a directory changes
        // nothing under it already there.
        What::Made | What::Changed => path == place,
        What::Removed | What::Renamed | What::Replaced => under(path, place),
        // Nothing of its own: what changed is told beside it.
        What::Overflowed => false,
    };
    at(&change.path) || change.to.as_deref().is_some_and(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::REMOVED;

    fn key(path: &str, length: u64) -> Key {
        Key { path: String::from(path), stamp: 7, size: 100, offset: 0, length }
    }

    #[test]
    fn the_same_bytes_of_the_same_file_are_found_and_nothing_else() {
        let mut cache = MapCache::new();
        assert!(cache.insert(key("a", 4096), 100, 1u32).is_empty());
        assert_eq!(cache.find(&key("a", 4096)), Some((1, 100)));
        assert_eq!(cache.find(&key("a", 8192)), None, "another length");
        assert_eq!(cache.find(&Key { offset: 4096, ..key("a", 4096) }), None, "another offset");
        assert_eq!(cache.find(&Key { stamp: 8, ..key("a", 4096) }), None, "changed since");
        assert_eq!(cache.find(&Key { size: 101, ..key("a", 4096) }), None, "another size");
        assert_eq!(cache.find(&key("b", 4096)), None, "another file");
        assert_eq!(cache.insert(key("a", 4096), 100, 2), [2], "kept already: the new one is not");
        assert_eq!((cache.len(), cache.bytes()), (1, 4096));
    }

    #[test]
    fn a_change_to_the_file_or_a_directory_it_is_in_forgets_it() {
        let mut cache = MapCache::new();
        for (n, path) in ["a", "d/b", "d/e/c", "dd/x", "f"].iter().enumerate() {
            assert!(cache.insert(key(path, 4096), 1, n as u32).is_empty());
        }
        assert!(cache.forget(&[Change::new(What::Made, "d/new")]).is_empty(), "something new beside them");
        assert!(cache.forget(&[Change::new(What::Made, "d")]).is_empty());
        assert!(cache.forget(&[Change::new(What::Changed, "d")]).is_empty(), "a directory's time: not its files");
        assert_eq!(cache.forget(&[Change::new(What::Changed, "a")]), [0]);
        assert_eq!(cache.forget(&[Change::new(What::Removed, "d/e")]), [2], "under a directory removed");
        assert_eq!(cache.forget(&[Change::renamed("d", "g")]), [1], "under a directory renamed - not dd's");
        assert_eq!(cache.forget(&[Change::renamed("q", "f")]), [4], "replaced by a rename");
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.find(&key("dd/x", 4096)), Some((3, 1)));
        // Replaced (j114-rest-1): everything under it - the root's, all.
        assert!(cache.forget(&[Change::new(What::Replaced, "d")]).is_empty(), "not dd's");
        assert_eq!(cache.forget(&[Change::new(What::Replaced, "")]), [3]);
        assert_eq!(cache.insert(key("dd/x", 4096), 100, 3u32), Vec::<u32>::new());
        assert_eq!(cache.clear(), [3]);
        assert_eq!((cache.len(), cache.bytes()), (0, 0));
    }

    #[test]
    fn the_least_recently_given_goes_first_when_full() {
        let mut cache = MapCache::new();
        let big = CACHE_MAX / 4;
        for n in 0..4u32 {
            assert!(cache.insert(key(&alloc::format!("f{n}"), big), 1, n).is_empty());
        }
        assert_eq!(cache.bytes(), CACHE_MAX);
        assert!(cache.find(&key("f0", big)).is_some());
        assert_eq!(cache.insert(key("f4", big), 1, 4), [1], "f1 was given longest ago");
        assert_eq!(cache.insert(key("f5", 2 * big), 1, 5), [2, 3]);
        assert_eq!(cache.bytes(), CACHE_MAX);
        assert_eq!(cache.insert(key("huge", CACHE_MAX + 1), 1, 6), [6], "never fits");
        let mut many = MapCache::new();
        for n in 0..ENTRIES_MAX as u32 + 3 {
            let gone = many.insert(key(&alloc::format!("s{n}"), 4096), 1, n);
            assert_eq!(gone.len(), usize::from(n >= ENTRIES_MAX as u32));
        }
        assert_eq!(many.len(), ENTRIES_MAX);
    }

    #[test]
    fn what_may_be_kept() {
        assert!(cacheable("a/b", 1));
        assert!(cacheable("a/b", 0), "a store that counts no names");
        assert!(!cacheable("a/b", 2), "a second name could change it unseen");
        assert!(!cacheable(REMOVED, 1));
        assert!(!cacheable(&alloc::format!("{REMOVED}/3"), 1), "a removed file still open");
        assert!(cacheable(&alloc::format!("{REMOVED}x/3"), 1));
        assert!(!cacheable(&alloc::format!(".clones/c/{REMOVED}/3"), 1), "a clone's (j114-rest-1)");
        assert!(cacheable(&alloc::format!("d/{REMOVED}/3"), 1), "a REMOVED only at a tree's root");
        assert!(under("a/b", "") && under("a/b", "a") && under("a/b", "a/b") && !under("ab", "a") && !under("a", "a/b"));
    }
}
