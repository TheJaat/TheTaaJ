//! Live queries (J113): a query that stays open, and says when a file
//! starts or stops matching it.
//!
//! A client sends LIVE (`protocol::LIVE`) with a directory, a query (as
//! QUERY's) and a channel. The service runs the query once, from the
//! indexes (J112), and sends ENTERED for each file that matches, then
//! CURRENT: the client has the whole answer. From then on it is built on
//! change notification (J69): after each commit, if a change the
//! requests noted concerns the directory - a file in it made, changed
//! (its attributes too), removed or renamed, or the directory itself
//! moved - the query is run again, and only the differences are sent:
//! ENTERED for a file that matches now and did not, LEFT for one that
//! did and does not, or is gone. A rename is a LEFT of the old path and
//! an ENTERED of the new. If the query cannot be answered any more -
//! the directory gone, its index dropped - ENDED is sent and the live
//! query ends; closing the channel ends it too.
//!
//! The difference is worked out from the changes (J113's rest,
//! taajfs-attrs-2), not by running the whole query again: a file made,
//! changed or moved into the directory is asked about alone
//! (`Store::query_file`, which says what QUERY would say of it and of
//! each of its other names); a file or a tree removed or moved out
//! leaves with everything under it; a directory moved in is asked
//! about as a query of its own. A change after a busy commit costs the
//! files it touched, not every file the query finds - a query matching
//! ten thousand mails was read whole after each one that came.
//!
//! What cannot be worked out that way is asked again whole, as before,
//! and the answer is still exactly what a QUERY would say then: a roll
//! back or a directory changed behind the requests (Replaced,
//! Overflowed), the directory itself or one above it moved, and a store
//! that cannot say of one file (NotSupported: all but TaajFS).

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;

use crate::nodes::REMOVED;
use crate::protocol::{event, Kind, Status};
use crate::view::View;
use crate::watch::{Change, What};
use alloc::sync::Arc;

/// A hold's bytes for a live query begin with it when it has a view.
const VIEWED: u8 = 0xFF;
use crate::Store;

/// One live query: the directory, from the root; the query's text; and
/// the paths, from the directory, that match it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    pub dir: String,
    pub text: String,
    pub matches: BTreeSet<String>,
    /// Asked through a user's view (K108): it finds only what the view
    /// shows - not another's files under `home`, nor private ones.
    pub view: Option<Arc<View>>,
}

/// What the query `text` finds under `dir` now, as paths from it - not
/// the files that wait, removed but open, in REMOVED.
pub fn matches(store: &mut impl Store, dir: &str, text: &str, view: Option<&View>) -> Result<BTreeSet<String>, Status> {
    let found = store.query(dir, text)?;
    let hidden = |path: &String| crate::nodes::holds_removed(dir) && path.strip_prefix(REMOVED).is_some_and(|rest| rest.starts_with('/'));
    let seen = |path: &String| view.is_none_or(|view| view.visible(&if dir.is_empty() { path.clone() } else { alloc::format!("{dir}/{path}") }));
    Ok(found.into_iter().filter(|path| !hidden(path) && seen(path)).collect())
}

/// Whether `path` is `dir` or under it ("" is the root, over all).
fn under(dir: &str, path: &str) -> bool {
    dir.is_empty() || path == dir || path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

/// `path` and every match under it out of `now`.
fn leave(now: &mut BTreeSet<String>, path: &str) {
    now.retain(|found| !under(path, found));
}

/// An event's bytes: its code, then the path.
pub fn message(code: u8, path: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(1 + path.len());
    bytes.push(code);
    bytes.extend_from_slice(path.as_bytes());
    bytes
}

impl Live {
    /// A live query on `dir`, its first answer found: or why not.
    pub fn new(store: &mut impl Store, dir: &str, text: &str, view: Option<Arc<View>>) -> Result<Live, Status> {
        let matches = matches(store, dir, text, view.as_deref())?;
        Ok(Live { dir: String::from(dir), text: String::from(text), matches, view })
    }

    /// What it sends first: ENTERED for each match, then CURRENT.
    pub fn first(&self) -> Vec<Vec<u8>> {
        let mut events: Vec<Vec<u8>> = self.matches.iter().map(|path| message(event::ENTERED, path)).collect();
        events.push(alloc::vec![event::CURRENT]);
        events
    }

    /// Whether `change` could change what it finds: something under its
    /// directory, or the directory - or one above it - itself.
    pub fn concerns(&self, change: &Change) -> bool {
        let touches = |path: &str| under(&self.dir, path) || under(path, &self.dir);
        touches(&change.path) || change.to.as_deref().is_some_and(touches)
    }

    /// After `changes`: the events to send, if any concern it - the
    /// answer worked out from them (`worked_out`), or the query run
    /// again whole where they cannot say - and the answer kept. Err if
    /// it cannot be run any more: it has ended.
    pub fn update(&mut self, store: &mut impl Store, changes: &[Change]) -> Result<Vec<Vec<u8>>, Status> {
        if !changes.iter().any(|change| self.concerns(change)) {
            return Ok(Vec::new());
        }
        let mut now = self.matches.clone();
        for change in changes.iter().filter(|change| self.concerns(change)) {
            if !self.worked_out(store, change, &mut now)? {
                now = matches(store, &self.dir, &self.text, self.view.as_deref())?;
                break;
            }
        }
        let mut events: Vec<Vec<u8>> = self.matches.difference(&now).map(|path| message(event::LEFT, path)).collect();
        events.extend(now.difference(&self.matches).map(|path| message(event::ENTERED, path)));
        self.matches = now;
        Ok(events)
    }

    /// `change` applied to `now`, the answer so far: false if it cannot
    /// be worked out from the change alone (then the query is run again
    /// whole). Each file it touches is asked about as QUERY would answer
    /// for it, so the answer stays what a QUERY would say.
    fn worked_out(&self, store: &mut impl Store, change: &Change, now: &mut BTreeSet<String>) -> Result<bool, Status> {
        // The directory itself, or one above it: moved, made again,
        // removed - asked whole (which ends it if it is gone).
        let at_or_above = |path: &str| under(path, &self.dir);
        if at_or_above(&change.path) || change.to.as_deref().is_some_and(at_or_above) {
            return Ok(false);
        }
        let from = self.inside(&change.path);
        match change.what {
            What::Made | What::Changed => match from {
                Some(path) => self.ask_file(store, path, now),
                None => Ok(true),
            },
            What::Removed => {
                if let Some(path) = from {
                    leave(now, path);
                }
                Ok(true)
            }
            What::Renamed => {
                if let Some(path) = from {
                    leave(now, path);
                }
                let Some(to) = change.to.as_deref() else { return Ok(false) };
                match self.inside(to) {
                    Some(path) => self.ask_file(store, path, now),
                    None => Ok(true),
                }
            }
            What::Replaced | What::Overflowed => Ok(false),
        }
    }

    /// `path`, from the root, as a path from the directory: None if it
    /// is not under it.
    fn inside<'a>(&self, path: &'a str) -> Option<&'a str> {
        if self.dir.is_empty() {
            return Some(path).filter(|p| !p.is_empty());
        }
        path.strip_prefix(self.dir.as_str())?.strip_prefix('/').filter(|p| !p.is_empty())
    }

    /// The file at `path` (from the directory), asked about alone: it and
    /// its other names under the directory in the answer or not, as
    /// QUERY finds them. Not a file - a directory moved in: the query
    /// asked of that directory, its answer in place of what was under
    /// it. False if the store cannot say of one file.
    fn ask_file(&self, store: &mut impl Store, path: &str, now: &mut BTreeSet<String>) -> Result<bool, Status> {
        let names = match store.query_file(&self.dir, path, &self.text) {
            Err(Status::NotSupported) => return Ok(false),
            names => names?,
        };
        let Some(names) = names else {
            // No file: gone again, or a directory - a tree moved in.
            leave(now, path);
            let whole = self.whole(path);
            if matches!(store.stat(&whole), Ok((Kind::Directory, _))) {
                for found in matches(store, &whole, &self.text, self.view.as_deref())? {
                    now.insert(alloc::format!("{path}/{found}"));
                }
            }
            return Ok(true);
        };
        for (name, found) in names {
            if found && self.shown(&name) {
                now.insert(name);
            } else {
                now.remove(&name);
            }
        }
        Ok(true)
    }

    /// `path` from the directory, as a path from the root.
    fn whole(&self, path: &str) -> String {
        if self.dir.is_empty() { String::from(path) } else { alloc::format!("{}/{path}", self.dir) }
    }

    /// Whether a match at `path` (from the directory) is one the client
    /// may see: `matches`'s two rules - not a file that waits in
    /// REMOVED, and what the view shows.
    fn shown(&self, path: &str) -> bool {
        let hidden = crate::nodes::holds_removed(&self.dir) && path.strip_prefix(REMOVED).is_some_and(|rest| rest.starts_with('/'));
        !hidden && self.view.as_deref().is_none_or(|view| view.visible(&self.whole(path)))
    }

    /// How a hold keeps it (K146): the directory, a 0 byte, the query -
    /// after VIEWED, the view's home and a 0 byte, if it has a view
    /// (K108; no path starts with that byte, which is not UTF-8).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.dir.len() + 1 + self.text.len());
        if let Some(view) = &self.view {
            bytes.push(VIEWED);
            bytes.extend_from_slice(view.describe().as_bytes());
            bytes.push(0);
        }
        bytes.extend_from_slice(self.dir.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(self.text.as_bytes());
        bytes
    }

    /// The view's home, directory and query a hold kept.
    pub fn parts(bytes: &[u8]) -> Option<(Option<&str>, &str, &str)> {
        let (home, bytes) = match bytes.split_first() {
            Some((&VIEWED, rest)) => {
                let at = rest.iter().position(|&b| b == 0)?;
                (Some(core::str::from_utf8(&rest[..at]).ok()?), &rest[at + 1..])
            }
            _ => (None, bytes),
        };
        let at = bytes.iter().position(|&b| b == 0)?;
        Some((home, core::str::from_utf8(&bytes[..at]).ok()?, core::str::from_utf8(&bytes[at + 1..]).ok()?))
    }

    /// A live query a hold kept, asked again (K146): None if the bytes
    /// are not one.
    pub fn restore(store: &mut impl Store, bytes: &[u8]) -> Option<Result<Live, Status>> {
        let (home, dir, text) = Live::parts(bytes)?;
        // A view's home that is no home: the record is dropped, never
        // asked again as a query that sees more (TheJat-WSL, mail 164).
        let view = match home {
            Some(home) => Some(View::restore(store, home)?),
            None => None,
        };
        Some(Live::new(store, dir, text, view))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::DiskStore;
    use crate::watch::What;
    use alloc::vec;
    use taajfs::format::attribute_type::INT32;
    use taajfs::format::Attribute;
    use taajfs::{format_volume, MemDevice};

    fn store() -> DiskStore<MemDevice> {
        let mut device = MemDevice::new(1024);
        format_volume(&mut device, 1024).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        store.make_directory("d").unwrap();
        store.make_directory("other").unwrap();
        for (path, rating) in [("d/a", 5), ("d/b", 1), ("other/c", 5)] {
            store.write(path, 0, b"x").unwrap();
            store.set_attribute(path, Attribute::new("rating", INT32, &i32::to_le_bytes(rating))).unwrap();
        }
        store.make_index("rating", INT32).unwrap();
        store
    }

    fn rate(store: &mut impl Store, path: &str, rating: i32) -> Change {
        store.set_attribute(path, Attribute::new("rating", INT32, &rating.to_le_bytes())).unwrap();
        Change::new(What::Changed, path)
    }

    fn said(events: &[Vec<u8>]) -> Vec<(u8, String)> {
        events.iter().map(|e| (e[0], String::from_utf8_lossy(&e[1..]).into_owned())).collect()
    }

    #[test]
    fn a_live_query_says_what_starts_and_stops_matching() {
        let mut store = store();
        let mut live = Live::new(&mut store, "d", "rating > 3", None).unwrap();
        assert_eq!(said(&live.first()), [(event::ENTERED, "a".into()), (event::CURRENT, String::new())]);
        // A value into range, and one out of it.
        let changes = [rate(&mut store, "d/b", 9), rate(&mut store, "d/a", 0)];
        assert_eq!(said(&live.update(&mut store, &changes).unwrap()), [(event::LEFT, "a".into()), (event::ENTERED, "b".into())]);
        // Outside the directory: not even asked again.
        let changes = [rate(&mut store, "other/c", 7)];
        assert!(!live.concerns(&changes[0]));
        assert!(live.update(&mut store, &changes).unwrap().is_empty());
        // A rename in it; a move out of it; one into it.
        store.rename("d/b", "d/b2").unwrap();
        let changes = [Change::renamed("d/b", "d/b2")];
        assert_eq!(said(&live.update(&mut store, &changes).unwrap()), [(event::LEFT, "b".into()), (event::ENTERED, "b2".into())]);
        store.rename("d/b2", "other/b2").unwrap();
        store.rename("other/c", "d/c").unwrap();
        let changes = [Change::renamed("d/b2", "other/b2"), Change::renamed("other/c", "d/c")];
        assert_eq!(said(&live.update(&mut store, &changes).unwrap()), [(event::LEFT, "b2".into()), (event::ENTERED, "c".into())]);
        // Removed.
        store.remove("d/c").unwrap();
        assert_eq!(said(&live.update(&mut store, &[Change::new(What::Removed, "d/c")]).unwrap()), [(event::LEFT, "c".into())]);
        // A change that changes nothing it finds: asked, nothing said.
        let changes = [rate(&mut store, "d/a", 1)];
        assert!(live.update(&mut store, &changes).unwrap().is_empty());
    }

    #[test]
    fn a_live_query_whose_directory_moves_or_whose_index_goes_ends() {
        let mut store = store();
        let mut live = Live::new(&mut store, "d", "rating > 3", None).unwrap();
        store.rename("d", "e").unwrap();
        assert_eq!(live.update(&mut store, &[Change::renamed("d", "e")]), Err(Status::NotFound));
        let mut live = Live::new(&mut store, "", "rating > 3", None).unwrap();
        assert_eq!(live.matches.iter().cloned().collect::<Vec<_>>(), vec![String::from("e/a"), String::from("other/c")]);
        store.remove_index("rating").unwrap();
        let changes = [rate(&mut store, "e/a", 8)];
        assert_eq!(live.update(&mut store, &changes), Err(Status::NotIndexed));
        assert_eq!(Live::new(&mut store, "", "rating >", None).map(|_| ()), Err(Status::BadQuery));
    }

    /// A roll back (j114-rest-1) changes what a query finds behind the
    /// requests: Replaced, from the root, concerns every live query, and
    /// each runs again - only the differences sent.
    #[test]
    fn a_roll_back_runs_every_live_query_again() {
        let mut store = store();
        let mut live = Live::new(&mut store, "d", "rating > 3", None).unwrap();
        let mut elsewhere = Live::new(&mut store, "other", "rating > 3", None).unwrap();
        store.snapshot_take("s").unwrap();
        rate(&mut store, "d/a", 0);
        rate(&mut store, "d/b", 9);
        let changes = [Change::new(What::Changed, "d/a"), Change::new(What::Changed, "d/b")];
        assert_eq!(said(&live.update(&mut store, &changes).unwrap()), [(event::LEFT, "a".into()), (event::ENTERED, "b".into())]);
        store.roll_back("s", None).unwrap();
        let replaced = [Change::new(What::Replaced, "")];
        assert!(live.concerns(&replaced[0]) && elsewhere.concerns(&replaced[0]));
        assert_eq!(said(&live.update(&mut store, &replaced).unwrap()), [(event::LEFT, "b".into()), (event::ENTERED, "a".into())]);
        assert!(elsewhere.update(&mut store, &replaced).unwrap().is_empty(), "asked again, nothing changed");
    }

    /// A store that counts the whole queries asked of it, and passes
    /// everything to the disk store under it.
    struct Counting {
        store: DiskStore<MemDevice>,
        queries: usize,
        files: usize,
    }

    impl Store for Counting {
        fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
            self.store.list(directory, from, each)
        }
        fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
            self.store.stat(path)
        }
        fn stamp(&mut self, path: &str) -> Result<u64, Status> {
            self.store.stamp(path)
        }
        fn touch(&mut self, name: &str) -> Result<(), Status> {
            self.store.touch(name)
        }
        fn make_directory(&mut self, path: &str) -> Result<(), Status> {
            self.store.make_directory(path)
        }
        fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
            self.store.read(name, offset, out)
        }
        fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
            self.store.write(name, offset, data)
        }
        fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
            self.store.truncate(name, length)
        }
        fn remove(&mut self, name: &str) -> Result<(), Status> {
            self.store.remove(name)
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
            self.store.rename(from, to)
        }
        fn link(&mut self, from: &str, to: &str) -> Result<(), Status> {
            self.store.link(from, to)
        }
        fn set_attribute(&mut self, path: &str, attribute: Attribute) -> Result<(), Status> {
            self.store.set_attribute(path, attribute)
        }
        fn query(&mut self, path: &str, text: &str) -> Result<Vec<String>, Status> {
            self.queries += 1;
            self.store.query(path, text)
        }
        fn query_file(&mut self, dir: &str, path: &str, text: &str) -> Result<Option<Vec<(String, bool)>>, Status> {
            self.files += 1;
            self.store.query_file(dir, path, text)
        }
    }

    #[test]
    fn a_live_querys_difference_is_worked_out_from_the_changes_without_asking_again_whole() {
        let mut store = Counting { store: store(), queries: 0, files: 0 };
        let mut live = Live::new(&mut store, "d", "rating > 3", None).unwrap();
        assert_eq!(store.queries, 1);
        // Values in and out of range, a file made, renamed in it, moved
        // in and out, removed: each file asked about alone.
        let changes = [rate(&mut store, "d/b", 9), rate(&mut store, "d/a", 0)];
        assert_eq!(said(&live.update(&mut store, &changes).unwrap()), [(event::LEFT, "a".into()), (event::ENTERED, "b".into())]);
        store.write("d/new", 0, b"n").unwrap();
        let changes = [Change::new(What::Made, "d/new"), rate(&mut store, "d/new", 4)];
        assert_eq!(said(&live.update(&mut store, &changes).unwrap()), [(event::ENTERED, "new".into())]);
        store.rename("d/b", "d/b2").unwrap();
        store.rename("other/c", "d/c").unwrap();
        store.rename("d/new", "other/new").unwrap();
        let changes = [Change::renamed("d/b", "d/b2"), Change::renamed("other/c", "d/c"), Change::renamed("d/new", "other/new")];
        assert_eq!(said(&live.update(&mut store, &changes).unwrap()), [(event::LEFT, "b".into()), (event::LEFT, "new".into()), (event::ENTERED, "b2".into()), (event::ENTERED, "c".into())]);
        store.remove("d/c").unwrap();
        assert_eq!(said(&live.update(&mut store, &[Change::new(What::Removed, "d/c")]).unwrap()), [(event::LEFT, "c".into())]);
        assert_eq!(store.queries, 1, "never asked again whole");
        assert_eq!(store.files, 6);
        // A hard link (J109): a file found by each of its names - a
        // change through one tells of the other too.
        store.link("d/b2", "d/twin").unwrap();
        assert_eq!(said(&live.update(&mut store, &[Change::new(What::Made, "d/twin")]).unwrap()), [(event::ENTERED, "twin".into())]);
        let changes = [rate(&mut store, "d/twin", 1)];
        assert_eq!(said(&live.update(&mut store, &changes).unwrap()), [(event::LEFT, "b2".into()), (event::LEFT, "twin".into())]);
        // A directory moved in: asked about as a query of its own; and
        // out again, everything under it leaving with it.
        store.make_directory("other/sub").unwrap();
        store.rename("other/new", "other/sub/deep").unwrap();
        store.rename("other/sub", "d/sub").unwrap();
        let queries = store.queries;
        assert_eq!(said(&live.update(&mut store, &[Change::renamed("other/sub", "d/sub")]).unwrap()), [(event::ENTERED, "sub/deep".into())]);
        assert_eq!(store.queries, queries + 1, "a query of the directory moved in");
        store.rename("d/sub", "gone").unwrap();
        assert_eq!(said(&live.update(&mut store, &[Change::renamed("d/sub", "gone")]).unwrap()), [(event::LEFT, "sub/deep".into())]);
        assert_eq!(store.queries, queries + 1);
        assert_eq!(live.matches, matches(&mut store, "d", "rating > 3", None).unwrap());
    }

    /// Many changes of every kind, at random (a fixed seed): after each,
    /// what the live query worked out from them is what QUERY says then
    /// - on a directory, and on the root (with hard links).
    #[test]
    fn a_live_querys_answer_worked_out_is_always_what_a_query_says() {
        for dir in ["d", ""] {
            let mut store = store();
            store.make_directory("d/sub").unwrap();
            let mut live = Live::new(&mut store, dir, "rating > 3 && rating < 9", None).unwrap();
            let places = ["d/a", "d/b", "d/x", "d/sub/y", "d/sub/z", "other/c", "other/w", "d/sub2/v"];
            let mut seed = 0x2545_F491u32;
            let mut next = |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as usize % n
            };
            let (mut applied, mut told_any) = (0, 0);
            for step in 0..600 {
                let path = places[next(places.len())];
                let other = places[next(places.len())];
                let change = match next(7) {
                    0 | 1 => match store.set_attribute(path, Attribute::new("rating", INT32, &(next(12) as i32).to_le_bytes())) {
                        Ok(()) => Change::new(What::Changed, path),
                        Err(_) => continue,
                    },
                    2 => match store.write(path, 0, b"made") {
                        Ok(_) => Change::new(What::Made, path),
                        Err(_) => continue,
                    },
                    3 => match store.remove(path) {
                        Ok(()) => Change::new(What::Removed, path),
                        Err(_) => continue,
                    },
                    4 => match store.rename(path, other) {
                        Ok(()) => Change::renamed(path, other),
                        Err(_) => continue,
                    },
                    // (Hard links on the root's query only: a change
                    // through a name outside the directory does not
                    // concern a query on it, so a name inside of the same
                    // file is not asked about again - Not done.)
                    5 if dir.is_empty() => match store.link(path, other) {
                        Ok(()) => Change::new(What::Made, other),
                        Err(_) => continue,
                    },
                    5 => continue,
                    // A directory moved out, in, made, or removed.
                    _ => match next(4) {
                        0 => match store.rename("d/sub", "other/sub") {
                            Ok(()) => Change::renamed("d/sub", "other/sub"),
                            Err(_) => continue,
                        },
                        1 => match store.rename("other/sub", "d/sub") {
                            Ok(()) => Change::renamed("other/sub", "d/sub"),
                            Err(_) => continue,
                        },
                        2 => match store.make_directory("d/sub2") {
                            Ok(()) => Change::new(What::Made, "d/sub2"),
                            Err(_) => continue,
                        },
                        _ => match store.remove("d/sub2") {
                            Ok(()) => Change::new(What::Removed, "d/sub2"),
                            Err(_) => continue,
                        },
                    },
                };
                let before = live.matches.clone();
                let events = live.update(&mut store, core::slice::from_ref(&change)).unwrap();
                let whole = matches(&mut store, dir, "rating > 3 && rating < 9", None).unwrap();
                assert_eq!(live.matches, whole, "{dir:?}, step {step}: {change:?}");
                let left: Vec<String> = before.difference(&whole).cloned().collect();
                let entered: Vec<String> = whole.difference(&before).cloned().collect();
                applied += 1;
                told_any += usize::from(!events.is_empty());
                let told = said(&events);
                assert_eq!(told.iter().filter(|e| e.0 == event::LEFT).map(|e| e.1.clone()).collect::<Vec<_>>(), left);
                assert_eq!(told.iter().filter(|e| e.0 == event::ENTERED).map(|e| e.1.clone()).collect::<Vec<_>>(), entered);
            }
            assert!(applied >= 150 && told_any >= 30, "{dir:?}: {applied} changes made, {told_any} told");
        }
    }

    #[test]
    fn what_a_hold_keeps_is_read_back() {
        let live = Live { dir: "a/b".into(), text: "x == \"y\"".into(), matches: BTreeSet::new(), view: None };
        assert_eq!(Live::parts(&live.to_bytes()), Some((None, "a/b", "x == \"y\"")));
        assert_eq!(Live::parts(b"no zero"), None);
    }
}
