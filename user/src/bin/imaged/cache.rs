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
//! says why a disk cache waits). And a cache only (K216 step 7): the
//! images of a library since upgraded are put out when their program
//! is next started (`stale`), and all of them when memory runs low
//! (`clear`) - each made again when next asked for.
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
    /// Put out because a library they hold was upgraded (`stale`), and
    /// because memory ran low (`clear`): for imaged's log too.
    pub stale: u64,
    pub dropped: u64,
}

impl<T> Cache<T> {
    /// A cache of at most `count` images and `bytes` bytes of them.
    pub fn new(count: usize, bytes: u64) -> Cache<T> {
        Cache { entries: Vec::new(), count, bytes, held: 0, clock: 0, hits: 0, misses: 0, evicted: 0, stale: 0, dropped: 0 }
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

    /// The images of `program` that can never be taken again: one of
    /// their libraries is not, now, what it was linked with - its
    /// package was upgraded or removed (K216 step 7). Put out of the
    /// cache and handed back, for the caller to close; asked after a
    /// `find` found nothing, so before the new image is linked. Without
    /// it a stale image stayed until the least recently used went, up
    /// to the cache's whole 32 MiB held by images nobody could take.
    /// Programs started from them keep their pages: the kernel holds
    /// those, not this handle. (A package rolled back makes the old one
    /// right again: it is linked again then, as any image not kept.)
    pub fn stale(&mut self, program: &Hash, mut library_hash: impl FnMut(&str) -> Option<Hash>) -> Vec<T> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < self.entries.len() {
            let entry = &self.entries[at];
            if entry.program == *program && !entry.libraries.iter().all(|(name, hash)| library_hash(name) == Some(*hash)) {
                let old = self.entries.swap_remove(at);
                self.held -= old.size;
                self.stale += 1;
                out.push(old.image);
            } else {
                at += 1;
            }
        }
        out
    }

    /// Every image put out and handed back (memory runs low, K216 step
    /// 7): they are a cache, made again when next asked for.
    pub fn clear(&mut self) -> Vec<T> {
        self.held = 0;
        self.dropped += self.entries.len() as u64;
        self.entries.drain(..).map(|entry| entry.image).collect()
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
    fn an_upgraded_library_puts_its_images_out() {
        let mut cache = Cache::new(8, 1 << 20);
        cache.insert(hash(1), libc(10), 100, "program 1, old libc");
        cache.insert(hash(2), libc(10), 100, "program 2, old libc");
        // libc.so upgraded (11): program 1 is started again, and not found.
        assert_eq!(cache.find(&hash(1), |_| Some(hash(11))), None);
        // Its image with the old libc goes; program 2's stays until it
        // is asked for - each start looks only at its own program's.
        assert_eq!(cache.stale(&hash(1), |_| Some(hash(11))), vec!["program 1, old libc"]);
        assert_eq!(cache.held(), (1, 100));
        assert_eq!(cache.stale, 1);
        // Made again with the new libc, it is kept and taken.
        assert!(cache.insert(hash(1), libc(11), 100, "program 1, new libc").is_empty());
        assert_eq!(cache.find(&hash(1), |_| Some(hash(11))), Some(&"program 1, new libc"));
        // libc.so removed: program 2's image is stale too.
        assert_eq!(cache.stale(&hash(2), |_| None), vec!["program 2, old libc"]);
        assert_eq!(cache.held(), (1, 100));
    }

    #[test]
    fn what_is_current_is_not_stale() {
        let mut cache = Cache::new(8, 1 << 20);
        let libraries = vec![("libdyn.so".to_string(), hash(20)), ("libc.so".to_string(), hash(10))];
        cache.insert(hash(1), libraries, 100, "both current");
        cache.insert(hash(1), libc(9), 100, "an older libc");
        let now = |name: &str| Some(if name == "libc.so" { hash(10) } else { hash(20) });
        // Only the image whose every library is current stays.
        assert_eq!(cache.stale(&hash(1), now), vec!["an older libc"]);
        assert_eq!(cache.find(&hash(1), now), Some(&"both current"));
        // Nothing of another program is looked at.
        assert!(cache.stale(&hash(3), |_| None).is_empty());
        assert_eq!(cache.held(), (1, 100));
    }

    #[test]
    fn clear_hands_back_every_image_and_the_cache_starts_again() {
        let mut cache = Cache::new(8, 1 << 20);
        cache.insert(hash(1), libc(10), 100, 1);
        cache.insert(hash(2), libc(10), 200, 2);
        let mut out = cache.clear();
        out.sort_unstable();
        assert_eq!(out, vec![1, 2]);
        assert_eq!(cache.held(), (0, 0));
        assert_eq!(cache.dropped, 2);
        assert_eq!(cache.find(&hash(1), |_| Some(hash(10))), None);
        // Rebuilt on demand: kept again as before, the bounds whole.
        assert!(cache.insert(hash(1), libc(10), 100, 3).is_empty());
        assert_eq!(cache.find(&hash(1), |_| Some(hash(10))), Some(&3));
        assert!(cache.clear().len() == 1 && cache.clear().is_empty());
        assert_eq!(cache.dropped, 3);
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
