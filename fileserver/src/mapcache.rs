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

/// How much more than it held at the start the service may hold of
/// copies for MAP - its own, and those it gave out that someone still
/// has: every copy is counted against the service that made it while
/// it lives, wherever its handles went. So a program holding on to
/// copies cannot make the service take more than this; past it, MAP is
/// answered Busy, and the program reads the file itself, its own memory
/// counted against it as before.
pub const MAP_BUDGET: u64 = 32 << 20;
/// What the service keeps free below its limit for everything else it
/// does, whatever copies are out.
pub const MAP_HEADROOM: u64 = 16 << 20;
/// How much more programs' images may take (k212-images-2, K212):
/// asked for with protocol::MAP_PROGRAM, by spawners (taaj::images), and
/// held for as long as a program started from one runs (its pages are
/// the service's). A desktop's long-running programs, each its own file,
/// would otherwise fill MAP_BUDGET on their own, and every later start
/// would read its file itself. Only images may use this room; they may
/// use MAP_BUDGET too, as before. mmaps get no room of their own: the
/// service cannot tell which of its copies someone still holds (the
/// kernel tells no object's holders), so it cannot say how much of its
/// count is images. Not memory taken from the machine either: a spawner
/// refused reads the file into memory of its own, as much again for
/// every spawner; shared, it is one copy.
pub const PROGRAM_BUDGET: u64 = 32 << 20;

/// The ceilings a service's own count may reach by making a copy (the
/// service's `Maps`): for any MAP, and for a program's image - for a
/// service holding `used` bytes at its start, under a limit of `limit`.
pub fn ceilings(used: u64, limit: u64) -> (u64, u64) {
    let top = limit.saturating_sub(MAP_HEADROOM);
    let ceiling = used.saturating_add(MAP_BUDGET).min(top);
    (ceiling, ceiling.saturating_add(PROGRAM_BUDGET).min(top))
}

/// One MAP of a whole file asked for in pieces (`pieces`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    /// Where in the file, and how many bytes to ask for.
    pub offset: u64,
    pub length: u64,
    /// How many of them the file has, if it is still `size` bytes.
    pub file_bytes: u64,
}

/// How a client asks for the whole of a file of `size` bytes, and one
/// byte more, in MAPs of at most `most` bytes each (a multiple of
/// protocol::MAP_ALIGN; k212-images-2, a program's image past one MAP):
/// the pieces in order, each at a multiple of `most`. The one byte more
/// is how a file grown since its size was learned shows: the last piece
/// then answers more of the file's bytes than its `file_bytes`. None past
/// `pieces_max` pieces, for a `most` of 0, or for a size that overflows.
/// The last piece may be that one byte alone (`file_bytes` 0), when the
/// size is a multiple of `most`.
pub fn pieces(size: u64, most: u64, pieces_max: u64) -> Option<impl Iterator<Item = Piece>> {
    let asked = size.checked_add(1)?;
    if most == 0 || asked.div_ceil(most) > pieces_max {
        return None;
    }
    Some((0..asked.div_ceil(most)).map(move |at| {
        let offset = at * most;
        let length = most.min(asked - offset);
        Piece { offset, length, file_bytes: length.min(size - offset) }
    }))
}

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
    /// The bytes it counts against CACHE_MAX: its length, but none for
    /// a paged object (`insert_paged`).
    counted: u64,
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
        let counted = key.length;
        self.keep(key, file_bytes, handle, counted)
    }

    /// `insert`, for a paged object (protocol::MAP_PAGED, J29 part 2):
    /// counted as no bytes - its pages are read as they are touched, and
    /// given back by the kernel when memory is short (they are clean),
    /// not the service's memory - but one of ENTRIES_MAX.
    #[must_use]
    pub fn insert_paged(&mut self, key: Key, file_bytes: u64, handle: H) -> Vec<H> {
        self.keep(key, file_bytes, handle, 0)
    }

    fn keep(&mut self, key: Key, file_bytes: u64, handle: H, counted: u64) -> Vec<H> {
        if counted > CACHE_MAX || self.entries.iter().any(|entry| entry.key == key) {
            return alloc::vec![handle];
        }
        let mut gone = Vec::new();
        while !self.entries.is_empty() && (self.entries.len() >= ENTRIES_MAX || self.bytes + counted > CACHE_MAX) {
            let oldest = self.entries.iter().enumerate().min_by_key(|(_, entry)| entry.used).map_or(0, |(index, _)| index);
            gone.push(self.remove(oldest));
        }
        self.clock += 1;
        self.bytes += counted;
        self.entries.push(Entry { key, file_bytes, handle, used: self.clock, counted });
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
        self.bytes -= entry.counted;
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

/// DROP_CACHE (fs-cache-2) around its serving, the same wherever the
/// request came from - a channel (serve.rs `serve_request`) or a ring
/// (`serve_ring_request`; followups-1: only the channel's let the copies
/// go, though a ring refuses DROP_CACHE today, `rings::takes`). The
/// store lets its block cache go; once it has allowed it, the copies
/// kept for MAP go too - a copy nobody else holds goes back to the
/// machine - and the answer says what the service gave back in all, as
/// its own count of memory fell.
#[derive(Debug, PartialEq, Eq)]
pub struct Dropping {
    /// The service's count of memory before (`begin`'s `used`).
    before: u64,
}

impl Dropping {
    /// Begun if `message` is a DROP_CACHE: the service's count of memory
    /// now (`used`). None for any other request (`used` not called). Its
    /// op read without the flag bits (protocol::HERE), as the request
    /// is dispatched (serve.rs takes the mark off first, `take_here`):
    /// a DROP_CACHE marked to be answered in place is still one.
    pub fn begin(message: &[u8], used: impl FnOnce() -> u64) -> Option<Dropping> {
        let op = message.first().map(|&op| op & !crate::protocol::HERE);
        (op == Some(crate::protocol::DROP_CACHE)).then(|| Dropping { before: used() })
    }

    /// The request served (the answer's first `length` bytes in
    /// `reply`): if it was allowed (Ok), every copy in `cache` handed to
    /// `let_go`, and the answer's number made the memory given back in
    /// all - the count before less the count after (`used`, read once
    /// the copies are let go). The answer's length: 9 then; `length`
    /// unchanged for a refusal, the copies kept.
    pub fn finish<H: Copy>(self, cache: &mut MapCache<H>, let_go: impl FnOnce(Vec<H>), used: impl FnOnce() -> u64, reply: &mut [u8], length: usize) -> usize {
        if reply.len() < 9 || reply[0] != crate::protocol::Status::Ok as u8 {
            return length;
        }
        let_go(cache.clear());
        let given = self.before.saturating_sub(used());
        reply[1..9].copy_from_slice(&given.to_le_bytes());
        9
    }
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
    fn a_paged_object_counts_no_bytes_but_is_one_of_the_entries() {
        let mut cache = MapCache::new();
        assert!(cache.insert(key("small", CACHE_MAX), 1, 1u32).is_empty());
        assert!(cache.insert_paged(key("big", 64 * CACHE_MAX), 1, 2).is_empty(), "far past CACHE_MAX: kept");
        assert_eq!((cache.len(), cache.bytes()), (2, CACHE_MAX));
        assert_eq!(cache.find(&key("big", 64 * CACHE_MAX)), Some((2, 1)));
        assert_eq!(cache.insert_paged(key("big", 64 * CACHE_MAX), 1, 3), [3], "kept already");
        assert_eq!(cache.forget(&[Change::new(What::Changed, "big")]), [2]);
        assert_eq!((cache.len(), cache.bytes()), (1, CACHE_MAX), "nothing taken off the copies' count");
        let mut many = MapCache::new();
        for n in 0..ENTRIES_MAX as u32 + 2 {
            let gone = many.insert_paged(key(&alloc::format!("p{n}"), 1 << 30), 1, n);
            assert_eq!(gone.len(), usize::from(n >= ENTRIES_MAX as u32));
        }
        assert_eq!((many.len(), many.bytes()), (ENTRIES_MAX, 0));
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

    #[test]
    fn a_program_has_room_of_its_own_and_both_stay_under_the_headroom() {
        const M: u64 = 1 << 20;
        // No limit: the budgets from what the service held at its start.
        assert_eq!(ceilings(10 * M, u64::MAX), (10 * M + MAP_BUDGET, 10 * M + MAP_BUDGET + PROGRAM_BUDGET));
        // A limit: both under it less the headroom, the program's no lower.
        let limit = 10 * M + MAP_BUDGET + MAP_HEADROOM + 8 * M;
        assert_eq!(ceilings(10 * M, limit), (10 * M + MAP_BUDGET, 10 * M + MAP_BUDGET + 8 * M));
        assert_eq!(ceilings(10 * M, 20 * M), (4 * M, 4 * M), "both cut to the limit less the headroom");
        assert_eq!(ceilings(10 * M, 8 * M), (0, 0), "a limit under the headroom: no room at all");
        // Nothing overflows.
        assert_eq!(ceilings(u64::MAX - M, u64::MAX), (u64::MAX - MAP_HEADROOM, u64::MAX - MAP_HEADROOM));
    }

    /// DROP_CACHE (fs-cache-2, followups-1): allowed, every copy let go
    /// and the bytes given back answered; refused, every copy kept and
    /// the answer as served; any other request not begun at all.
    #[test]
    fn a_drop_cache_lets_every_copy_go_once_allowed() {
        use crate::protocol::{self, Request, Status, MESSAGE_MAX};
        let mut message = alloc::boxed::Box::new([0u8; MESSAGE_MAX]);
        let n = Request::new(protocol::DROP_CACHE, "", 0).encode(&mut *message).unwrap();
        let mut cache = MapCache::new();
        for (n, path) in ["a", "b", "d/c"].iter().enumerate() {
            assert!(cache.insert(key(path, 4096), 1, n as u32 + 1).is_empty());
        }
        // Refused (a channel that may not change files): kept.
        let dropping = Dropping::begin(&message[..n], || 1000).unwrap();
        let mut reply = [0u8; 16];
        reply[0] = Status::ReadOnly as u8;
        let length = dropping.finish(&mut cache, |_| panic!("let go though refused"), || panic!("counted though refused"), &mut reply, 1);
        assert_eq!((length, cache.len()), (1, 3));
        // Allowed: the store's own bytes in the answer replaced by the
        // service's count's fall, read after the copies are let go.
        let dropping = Dropping::begin(&message[..n], || 10_000).unwrap();
        reply[0] = Status::Ok as u8;
        reply[1..9].copy_from_slice(&7u64.to_le_bytes());
        let order = core::cell::RefCell::new(Vec::new());
        let length = dropping.finish(
            &mut cache,
            |mut handles| {
                handles.sort_unstable();
                order.borrow_mut().push(handles);
            },
            || {
                order.borrow_mut().push(Vec::new());
                4000
            },
            &mut reply,
            9,
        );
        assert_eq!(order.into_inner(), [alloc::vec![1, 2, 3], Vec::new()], "every copy let go, and only then counted");
        assert_eq!((length, cache.len(), cache.bytes()), (9, 0, 0));
        assert_eq!(u64::from_le_bytes(reply[1..9].try_into().unwrap()), 6000);
        // A count that rose meanwhile gives 0, not a wrapped number.
        // (The answer is 9 bytes, whatever length the store's had.)
        let dropping = Dropping::begin(&message[..n], || 10).unwrap();
        assert_eq!(dropping.finish(&mut cache, |_| {}, || 20, &mut reply, 1), 9);
        assert_eq!(u64::from_le_bytes(reply[1..9].try_into().unwrap()), 0);
        // With the flag bit (protocol::HERE): still a DROP_CACHE, begun,
        // and its copies let go.
        let n = Request::new(protocol::DROP_CACHE, "", 0).encode(&mut *message).unwrap();
        protocol::mark_here(&mut message[..n]);
        assert_eq!(message[0], protocol::DROP_CACHE | protocol::HERE);
        assert!(cache.insert(key("e", 4096), 1, 9).is_empty());
        let dropping = Dropping::begin(&message[..n], || 50).expect("a DROP_CACHE marked HERE is one");
        let mut gone = Vec::new();
        assert_eq!(dropping.finish(&mut cache, |handles| gone = handles, || 20, &mut reply, 9), 9);
        assert_eq!((gone, cache.len()), (alloc::vec![9], 0));
        assert_eq!(u64::from_le_bytes(reply[1..9].try_into().unwrap()), 30);
        // Not a DROP_CACHE: nothing begun, nothing counted - nor with the
        // flag bit.
        let n = Request::new(protocol::STAT, "", 0).encode(&mut *message).unwrap();
        protocol::mark_here(&mut message[..n]);
        assert_eq!(Dropping::begin(&message[..n], || panic!("counted for a STAT marked HERE")), None);
        assert_eq!(Dropping::begin(&message[..n], || panic!("counted for a STAT")), None);
        assert_eq!(Dropping::begin(&[], || panic!("counted for nothing")), None);
    }

    #[test]
    fn a_whole_file_and_one_byte_more_in_pieces() {
        let all = |size, most, max| pieces(size, most, max).map(|pieces| pieces.collect::<Vec<_>>());
        let piece = |offset, length, file_bytes| Piece { offset, length, file_bytes };
        assert_eq!(all(0, 4096, 4), Some(vec![piece(0, 1, 0)]), "an empty file: the one byte alone");
        assert_eq!(all(100, 4096, 4), Some(vec![piece(0, 101, 100)]));
        assert_eq!(all(4095, 4096, 1), Some(vec![piece(0, 4096, 4095)]), "the one byte more fits in one");
        assert_eq!(all(4096, 4096, 1), None, "a whole piece and the one byte: two");
        assert_eq!(all(4096, 4096, 2), Some(vec![piece(0, 4096, 4096), piece(4096, 1, 0)]));
        assert_eq!(all(10000, 4096, 3), Some(vec![piece(0, 4096, 4096), piece(4096, 4096, 4096), piece(8192, 1809, 1808)]));
        assert_eq!(all(10000, 4096, 2), None, "past the most pieces");
        assert_eq!(all(10, 0, 4), None);
        assert_eq!(all(u64::MAX, 4096, u64::MAX), None, "the byte more overflows");
        // Every byte of the file in exactly one piece, the pieces in order.
        for size in [1, 4095, 4096, 4097, 3 * 4096 - 1, 3 * 4096, 3 * 4096 + 1] {
            let list = all(size, 4096, 8).unwrap();
            assert_eq!(list.iter().map(|piece| piece.file_bytes).sum::<u64>(), size);
            assert_eq!(list.iter().map(|piece| piece.length).sum::<u64>(), size + 1);
            assert!(list.windows(2).all(|pair| pair[0].offset + pair[0].length == pair[1].offset && pair[0].length == 4096));
        }
    }
}
