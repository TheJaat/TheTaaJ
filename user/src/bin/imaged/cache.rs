//! The images imaged has made, kept for the next start of the same
//! program (K216, shlib-2; docs/shared-libraries.md §3d).
//!
//! An image is kept under what it was made of, never under a path or a
//! time:
//!   - the program's hash: SHA-256 of imaged's linker version and the
//!     program's bytes, so an imaged that links differently never serves
//!     an image the last one made;
//!   - every library it was linked with, by name and SHA-256, in the
//!     order they were linked.
//! A later start finds the images of its program's hash, and takes one
//! whose every library still has the same hash in /system/lib. A package
//! updated, removed or added that changes any library the image holds
//! changes its hash, and the image is not taken: it is never stale. The
//! names a program needs, and their order, follow from the program's
//! bytes and its libraries' - so the same hashes mean the same link.
//!
//! Bounded: at most `count` images and `bytes` bytes of them; past
//! either, the least recently used go first. In memory only: what is
//! lost when imaged ends is made again on the next start (the journal
//! says why a disk cache waits).
//!
//! No system calls here: what an image is (`T`, a handle in imaged) is
//! the caller's, and so is closing it when it is put out - `insert`
//! hands back what it pushed out. Tested on the host (`make libc-test`).

// Its own crate when tested on the host (rustc --test cache.rs); a
// module of imaged's, which has alloc, on TheTaaJ.
extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// A SHA-256.
pub type Hash = [u8; 32];

struct Entry<T> {
    program: Hash,
    /// Each library linked, by name, with its hash; in link order.
    libraries: Vec<(String, Hash)>,
    size: u64,
    /// When it was last made or taken, on the cache's own clock.
    used: u64,
    image: T,
}

pub struct Cache<T> {
    entries: Vec<Entry<T>>,
    count: usize,
    bytes: u64,
    held: u64,
    clock: u64,
    /// Taken, made, and pushed out: for imaged's log.
    pub hits: u64,
    pub misses: u64,
    pub evicted: u64,
}

impl<T> Cache<T> {
    /// A cache of at most `count` images and `bytes` bytes of them.
    pub fn new(count: usize, bytes: u64) -> Cache<T> {
        Cache { entries: Vec::new(), count, bytes, held: 0, clock: 0, hits: 0, misses: 0, evicted: 0 }
    }

    /// How many images, and how many bytes of them, are kept.
    pub fn held(&self) -> (usize, u64) {
        (self.entries.len(), self.held)
    }

    /// The image of `program` whose every library has, now, the hash it
    /// was linked with: `library_hash(name)` says what the library of
    /// that name is now (None: not there, or not readable - then not
    /// this image). None if there is no such image.
    pub fn find(&mut self, program: &Hash, mut library_hash: impl FnMut(&str) -> Option<Hash>) -> Option<&T> {
        self.clock += 1;
        let now = self.clock;
        let found = self
            .entries
            .iter()
            .position(|entry| entry.program == *program && entry.libraries.iter().all(|(name, hash)| library_hash(name) == Some(*hash)));
        match found {
            Some(at) => {
                self.hits += 1;
                self.entries[at].used = now;
                Some(&self.entries[at].image)
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    /// Keeps `image` (`size` bytes) of `program` linked with
    /// `libraries`. What it replaces - the same program and libraries -
    /// and what it pushes out, least recently used first, until the
    /// bounds hold, is handed back for the caller to close. An image
    /// bigger than the whole cache is not kept: it is handed back too.
    pub fn insert(&mut self, program: Hash, libraries: Vec<(String, Hash)>, size: u64, image: T) -> Vec<T> {
        let mut out = Vec::new();
        if size > self.bytes || self.count == 0 {
            out.push(image);
            return out;
        }
        if let Some(at) = self.entries.iter().position(|entry| entry.program == program && entry.libraries == libraries) {
            let old = self.entries.swap_remove(at);
            self.held -= old.size;
            out.push(old.image);
        }
        while self.entries.len() >= self.count || self.held + size > self.bytes {
            let Some((at, _)) = self.entries.iter().enumerate().min_by_key(|(_, entry)| entry.used) else { break };
            let old = self.entries.swap_remove(at);
            self.held -= old.size;
            self.evicted += 1;
            out.push(old.image);
        }
        self.clock += 1;
        self.held += size;
        self.entries.push(Entry { program, libraries, size, used: self.clock, image });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;
    use alloc::vec;

    fn hash(n: u8) -> Hash {
        [n; 32]
    }

    fn libc(n: u8) -> Vec<(String, Hash)> {
        vec![("libc.so".to_string(), hash(n))]
    }

    #[test]
    fn an_image_is_taken_only_while_every_library_is_what_it_was() {
        let mut cache = Cache::new(8, 1 << 20);
        assert!(cache.insert(hash(1), libc(10), 100, "image").is_empty());
        // The same program, libc.so the same: taken.
        assert_eq!(cache.find(&hash(1), |_| Some(hash(10))), Some(&"image"));
        // libc.so updated: not taken - never a stale image.
        assert_eq!(cache.find(&hash(1), |_| Some(hash(11))), None);
        // libc.so gone: not taken.
        assert_eq!(cache.find(&hash(1), |_| None), None);
        // Another program (or another imaged's version): not taken.
        assert_eq!(cache.find(&hash(2), |_| Some(hash(10))), None);
        assert_eq!((cache.hits, cache.misses), (1, 3));
    }

    #[test]
    fn every_library_is_asked_about() {
        let mut cache = Cache::new(8, 1 << 20);
        let libraries = vec![("libdyn.so".to_string(), hash(20)), ("libc.so".to_string(), hash(10))];
        cache.insert(hash(1), libraries, 100, 7);
        let now = |name: &str| Some(if name == "libc.so" { hash(10) } else { hash(20) });
        assert_eq!(cache.find(&hash(1), now), Some(&7));
        // Only the second library changed: not taken.
        assert_eq!(cache.find(&hash(1), |name: &str| Some(if name == "libc.so" { hash(12) } else { hash(20) })), None);
    }

    #[test]
    fn two_images_of_one_program_are_kept_apart_by_their_libraries() {
        let mut cache = Cache::new(8, 1 << 20);
        cache.insert(hash(1), libc(10), 100, "old libc");
        cache.insert(hash(1), libc(11), 100, "new libc");
        assert_eq!(cache.find(&hash(1), |_| Some(hash(11))), Some(&"new libc"));
        assert_eq!(cache.find(&hash(1), |_| Some(hash(10))), Some(&"old libc"));
        // The same one again replaces it, and the old is handed back.
        assert_eq!(cache.insert(hash(1), libc(10), 100, "old libc again"), vec!["old libc"]);
        assert_eq!(cache.held(), (2, 200));
    }

    #[test]
    fn the_least_recently_used_goes_first_by_count() {
        let mut cache = Cache::new(2, 1 << 20);
        cache.insert(hash(1), libc(10), 10, 1);
        cache.insert(hash(2), libc(10), 10, 2);
        // 1 used again: 2 is now the oldest.
        assert!(cache.find(&hash(1), |_| Some(hash(10))).is_some());
        assert_eq!(cache.insert(hash(3), libc(10), 10, 3), vec![2]);
        assert!(cache.find(&hash(2), |_| Some(hash(10))).is_none());
        assert!(cache.find(&hash(1), |_| Some(hash(10))).is_some());
        assert!(cache.find(&hash(3), |_| Some(hash(10))).is_some());
        assert_eq!(cache.evicted, 1);
    }

    #[test]
    fn the_least_recently_used_go_until_the_bytes_fit() {
        let mut cache = Cache::new(8, 100);
        cache.insert(hash(1), libc(10), 40, 1);
        cache.insert(hash(2), libc(10), 40, 2);
        cache.insert(hash(3), libc(10), 20, 3);
        // 70 more: 1 and 2 must go (40 + 40), 3 stays.
        let mut out = cache.insert(hash(4), libc(10), 70, 4);
        out.sort_unstable();
        assert_eq!(out, vec![1, 2]);
        assert_eq!(cache.held(), (2, 90));
        // Bigger than the whole cache: not kept, handed back.
        assert_eq!(cache.insert(hash(5), libc(10), 101, 5), vec![5]);
        assert_eq!(cache.held(), (2, 90));
    }
}
