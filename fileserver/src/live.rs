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
//! an ENTERED of the new - or, for a query asked with LIVE_MOVES
//! (live-links-1), one MOVED of a match that still matches
//! (`moves_told`). A file changed through a hard link's name outside
//! the directory is told through its names in it (`with_other_names`,
//! live-links-1). If the query cannot be answered any more -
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
/// ... and, before that, with this when it was asked with LIVE_MOVES
/// (live-links-1). Neither starts a path (they are not UTF-8), and a
/// hold kept before has neither: its query tells no moves, as before.
const MOVING: u8 = 0xFE;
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
    /// Asked with LIVE_MOVES (live-links-1): a match renamed in the
    /// directory, and matching after, is told as MOVED - not as a LEFT
    /// and an ENTERED, which a client cannot tell from one file going
    /// and another coming.
    pub moves: bool,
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

/// The changes a commit made, for live queries, with one more for
/// each other name of a file changed through one of its names (J109's
/// hard links, live-links-1): a Changed of `other/c` changes what a
/// query on `d` finds at `d/a` when the two are one file, and without
/// it that query never heard (`concerns` sees only `other/c`). Asking
/// the whole query again had the same gap: it was never asked.
///
/// What it costs: nothing while every live query already sees the
/// change - none at all, or one on the root, or one whose directory
/// holds the name changed. Otherwise one `Store::other_names` for each
/// file changed: a file with one name is known by its entry (no names
/// map read, `Volume::other_names`), once per commit, not per query. A
/// name added only where some query sees it and did not see the change;
/// a store that cannot say (a disk error) has every live query asked
/// again whole (`Replaced`), not left wrong.
pub fn with_other_names<'a>(store: &mut impl Store, changes: &[Change], lives: impl Iterator<Item = &'a Live> + Clone) -> Vec<Change> {
    let mut told = changes.to_vec();
    for change in changes.iter().filter(|change| change.what == What::Changed) {
        if lives.clone().all(|live| live.concerns(change)) {
            continue;
        }
        let Ok(names) = store.other_names(&change.path) else {
            told.push(Change::new(What::Replaced, ""));
            continue;
        };
        for name in names {
            let other = Change::new(What::Changed, &name);
            if !told.contains(&other) && lives.clone().any(|live| live.concerns(&other) && !live.concerns(change)) {
                told.push(other);
            }
        }
    }
    told
}

/// One change, as the paths in the directory it named: `from` its
/// path, `to` a rename's new one - each None if outside.
struct Step {
    what: What,
    from: Option<String>,
    to: Option<String>,
}

/// Where the match at `path` (before `steps`) is after them: carried by
/// each rename of it or of a directory above it; None if it went - out
/// of the directory, removed, or something renamed over it.
fn follow(steps: &[Step], path: &str) -> Option<String> {
    let mut path = String::from(path);
    for step in steps {
        let from = step.from.as_deref().filter(|from| under(from, &path));
        match (step.what, from) {
            (What::Removed, Some(_)) => return None,
            (What::Renamed, Some(from)) => path = alloc::format!("{}{}", step.to.as_deref()?, &path[from.len()..]),
            (What::Renamed, None) if step.to.as_deref().is_some_and(|to| under(to, &path)) => return None,
            _ => {}
        }
    }
    Some(path)
}

/// The events from `before` to `now` for a query that tells moves,
/// each match followed through `steps` (`follow`):
/// - at the same path and matching: nothing;
/// - at another path that matches: MOVED;
/// - else LEFT - gone, out of the directory, no longer matching, or
///   something renamed over it (even if what came matches: that one's
///   own MOVED or ENTERED says so).
///
/// What matches now and no match came to is ENTERED. LEFTs go first and
/// ENTEREDs last; a MOVED goes after the MOVED of the file that was at
/// its new path (a chain, `a` to `b` as `b` goes to `c`), so applied in
/// order each event finds the client's answer as it says: a LEFT's or a
/// MOVED's old path in it, an ENTERED's or a MOVED's new path not. A
/// ring of moves (two files swapped through a third name) has no such
/// order: its files are told as LEFT and ENTERED.
fn moves_told(before: &BTreeSet<String>, now: &BTreeSet<String>, steps: &[Step]) -> Vec<Vec<u8>> {
    let mut left: Vec<&String> = Vec::new();
    let mut moving: alloc::collections::BTreeMap<&String, &String> = alloc::collections::BTreeMap::new();
    let mut came: BTreeSet<&String> = BTreeSet::new();
    for path in before {
        match follow(steps, path).and_then(|to| now.get(&to)) {
            Some(to) if to == path => {
                came.insert(to);
            }
            Some(to) => {
                moving.insert(path, to);
                came.insert(to);
            }
            None => left.push(path),
        }
    }
    // The moves in an order each finds its new path free: one whose new
    // path is still another's old waits for that one.
    let mut moved: Vec<(&String, &String)> = Vec::new();
    loop {
        let ready: Vec<&String> = moving.iter().filter(|(_, to)| !moving.contains_key(*to)).map(|(from, _)| *from).collect();
        if ready.is_empty() {
            break;
        }
        for from in ready {
            let to = moving.remove(from).expect("found above");
            moved.push((from, to));
        }
    }
    // A ring: LEFT and ENTERED.
    for (from, to) in moving {
        left.push(from);
        came.remove(to);
    }
    left.sort();
    let mut events: Vec<Vec<u8>> = left.iter().map(|path| message(event::LEFT, path)).collect();
    for (from, to) in moved {
        let mut bytes = message(event::MOVED, from);
        bytes.push(0);
        bytes.extend_from_slice(to.as_bytes());
        events.push(bytes);
    }
    events.extend(now.iter().filter(|path| !came.contains(path)).map(|path| message(event::ENTERED, path)));
    events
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
        Ok(Live { dir: String::from(dir), text: String::from(text), matches, view, moves: false })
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
        // What each change did to names in the directory, for MOVED.
        let mut steps: Vec<Step> = Vec::new();
        let mut whole = false;
        for change in changes.iter().filter(|change| self.concerns(change)) {
            if !self.worked_out(store, change, &mut now)? {
                now = matches(store, &self.dir, &self.text, self.view.as_deref())?;
                whole = true;
                break;
            }
            if self.moves {
                steps.push(Step { what: change.what, from: self.inside(&change.path).map(String::from), to: change.to.as_deref().and_then(|to| self.inside(to)).map(String::from) });
            }
        }
        let events = if self.moves && !whole && steps.iter().any(|step| step.what == What::Renamed) {
            moves_told(&self.matches, &now, &steps)
        } else {
            let mut events: Vec<Vec<u8>> = self.matches.difference(&now).map(|path| message(event::LEFT, path)).collect();
            events.extend(now.difference(&self.matches).map(|path| message(event::ENTERED, path)));
            events
        };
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
        let mut bytes = Vec::with_capacity(self.dir.len() + 2 + self.text.len());
        if self.moves {
            bytes.push(MOVING);
        }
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

    /// Whether it tells moves, and the view's home, directory and query
    /// a hold kept.
    #[allow(clippy::type_complexity)]
    pub fn parts(bytes: &[u8]) -> Option<(bool, Option<&str>, &str, &str)> {
        let (moves, bytes) = match bytes.split_first() {
            Some((&MOVING, rest)) => (true, rest),
            _ => (false, bytes),
        };
        let (home, bytes) = match bytes.split_first() {
            Some((&VIEWED, rest)) => {
                let at = rest.iter().position(|&b| b == 0)?;
                (Some(core::str::from_utf8(&rest[..at]).ok()?), &rest[at + 1..])
            }
            _ => (None, bytes),
        };
        let at = bytes.iter().position(|&b| b == 0)?;
        Some((moves, home, core::str::from_utf8(&bytes[..at]).ok()?, core::str::from_utf8(&bytes[at + 1..]).ok()?))
    }

    /// A live query a hold kept, asked again (K146): None if the bytes
    /// are not one.
    pub fn restore(store: &mut impl Store, bytes: &[u8]) -> Option<Result<Live, Status>> {
        let (moves, home, dir, text) = Live::parts(bytes)?;
        // A view's home that is no home: the record is dropped, never
        // asked again as a query that sees more (TheJat-WSL, mail 164).
        let view = match home {
            Some(home) => Some(View::restore(store, home)?),
            None => None,
        };
        Some(Live::new(store, dir, text, view).map(|live| Live { moves, ..live }))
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
        names: usize,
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
        fn other_names(&mut self, path: &str) -> Result<Vec<String>, Status> {
            self.names += 1;
            self.store.other_names(path)
        }
        fn remove_attribute(&mut self, path: &str, name: &str) -> Result<(), Status> {
            self.store.remove_attribute(path, name)
        }
    }

    /// A file changed through a name outside a live query's directory
    /// (live-links-1): told through its name inside, whether a value
    /// takes it into the answer or out, or its attribute goes - and
    /// asked once for all the queries, not at all where every one sees
    /// the change, nor for a file with one name beyond one look.
    #[test]
    fn a_change_through_a_hard_links_name_outside_the_directory_is_told() {
        let mut store = Counting { store: store(), queries: 0, files: 0, names: 0 };
        store.link("other/c", "d/twin").unwrap();
        let mut live = Live::new(&mut store, "d", "rating > 3", None).unwrap();
        let mut root = Live::new(&mut store, "", "rating > 3", None).unwrap();
        assert_eq!(live.matches.iter().cloned().collect::<Vec<_>>(), ["a", "twin"]);
        let tell = |store: &mut Counting, live: &mut Live, root: &mut Live, changes: &[Change]| {
            let told = with_other_names(store, changes, [&*live, &*root].into_iter());
            root.update(store, &told).unwrap();
            said(&live.update(store, &told).unwrap())
        };
        // Out of range, and back, through the name outside.
        let changes = [rate(&mut store, "other/c", 1)];
        assert_eq!(tell(&mut store, &mut live, &mut root, &changes), [(event::LEFT, "twin".into())]);
        let changes = [rate(&mut store, "other/c", 7)];
        assert_eq!(tell(&mut store, &mut live, &mut root, &changes), [(event::ENTERED, "twin".into())]);
        assert_eq!(store.names, 2, "one look for each change, for both queries");
        // Its attribute taken away: in no index, found by no query.
        store.remove_attribute("other/c", "rating").unwrap();
        let changes = [Change::new(What::Changed, "other/c")];
        assert_eq!(tell(&mut store, &mut live, &mut root, &changes), [(event::LEFT, "twin".into())]);
        // A change every query sees: no look at all.
        let looks = store.names;
        let changes = [rate(&mut store, "d/a", 0)];
        assert_eq!(tell(&mut store, &mut live, &mut root, &changes), [(event::LEFT, "a".into())]);
        assert_eq!(store.names, looks);
        // A file with one name outside: a look, nothing told.
        store.write("other/lone", 0, b"x").unwrap();
        let changes = [rate(&mut store, "other/lone", 5)];
        assert!(tell(&mut store, &mut live, &mut root, &changes).is_empty());
        assert_eq!(store.names, looks + 1);
        assert_eq!(live.matches, matches(&mut store, "d", "rating > 3", None).unwrap());
        assert_eq!(root.matches, matches(&mut store, "", "rating > 3", None).unwrap());
        // No query that does not see a change: nothing looked at.
        let changes = [rate(&mut store, "other/c", 9)];
        assert_eq!(with_other_names(&mut store, &changes, core::iter::once(&root)), changes);
        assert_eq!(store.names, looks + 1);
    }

    #[test]
    fn a_live_querys_difference_is_worked_out_from_the_changes_without_asking_again_whole() {
        let mut store = Counting { store: store(), queries: 0, files: 0, names: 0 };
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
        for (dir, moves) in [("d", false), ("", false), ("d", true), ("", true)] {
            let mut store = store();
            store.make_directory("d/sub").unwrap();
            let mut live = Live { moves, ..Live::new(&mut store, dir, "rating > 3 && rating < 9", None).unwrap() };
            let mut moved_any = 0;
            let places = ["d/a", "d/b", "d/x", "d/sub/y", "d/sub/z", "other/c", "other/w", "d/sub2/v"];
            let mut seed = 0x2545_F491u32;
            let mut next = |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as usize % n
            };
            let (mut applied, mut told_any, mut through) = (0, 0, 0);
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
                    // Hard links, on both queries (live-links-1): a
                    // change through a name outside `d` is told through
                    // the file's names inside it (`with_other_names`).
                    5 => match store.link(path, other) {
                        Ok(()) => Change::new(What::Made, other),
                        Err(_) => continue,
                    },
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
                let told = with_other_names(&mut store, core::slice::from_ref(&change), core::iter::once(&live));
                through += usize::from(told.len() > 1);
                let events = live.update(&mut store, &told).unwrap();
                let whole = matches(&mut store, dir, "rating > 3 && rating < 9", None).unwrap();
                assert_eq!(live.matches, whole, "{dir:?}, step {step}: {change:?}");
                let left: Vec<String> = before.difference(&whole).cloned().collect();
                let entered: Vec<String> = whole.difference(&before).cloned().collect();
                applied += 1;
                told_any += usize::from(!events.is_empty());
                let told = said(&events);
                if !moves {
                    assert_eq!(told.iter().filter(|e| e.0 == event::LEFT).map(|e| e.1.clone()).collect::<Vec<_>>(), left);
                    assert_eq!(told.iter().filter(|e| e.0 == event::ENTERED).map(|e| e.1.clone()).collect::<Vec<_>>(), entered);
                    continue;
                }
                // Told moves: each event, applied in order, finds the
                // answer as it says, and they come to what QUERY says.
                let mut answer = before.clone();
                for (code, path) in &told {
                    let fits = match *code {
                        event::LEFT => answer.remove(path),
                        event::ENTERED => answer.insert(path.clone()),
                        event::MOVED => {
                            let (from, to) = path.split_once('\0').unwrap();
                            moved_any += 1;
                            answer.remove(from) && answer.insert(String::from(to))
                        }
                        _ => false,
                    };
                    assert!(fits, "{dir:?}, step {step}: {change:?}: {told:?} from {before:?}");
                }
                assert_eq!(answer, whole, "{dir:?}, step {step}: {change:?}: {told:?}");
                // One rename of a file that matches before and after is
                // one MOVED.
                if let (What::Renamed, Some(from), Some(to)) = (change.what, live.inside(&change.path), change.to.as_deref().and_then(|to| live.inside(to))) {
                    if before.contains(from) && whole.contains(to) && !before.contains(to) {
                        assert_eq!(told, [(event::MOVED, alloc::format!("{from}\0{to}"))], "{dir:?}, step {step}");
                    }
                }
            }
            if moves {
                assert!(moved_any >= 5, "{dir:?}: {moved_any} moves told");
            }
            assert!(applied >= 150 && told_any >= 30, "{dir:?}: {applied} changes made, {told_any} told");
            // On `d`, changes made through a name outside it were told
            // through names inside; the root sees every name itself.
            assert!(if dir.is_empty() { through == 0 } else { through >= 5 }, "{dir:?}: {through} told through other names");
        }
    }

    /// Asked with LIVE_MOVES (live-links-1): a match renamed in the
    /// directory is one MOVED - itself, or with a directory above it -
    /// and what moves in or out, or stops matching on the way, is as
    /// before; a rename over another match tells that one LEFT first;
    /// without the flag, LEFT and ENTERED as before.
    #[test]
    fn a_live_query_asked_for_moves_tells_a_rename_as_a_move() {
        let mut store = store();
        store.make_directory("d/sub").unwrap();
        for (path, rating) in [("d/sub/x", 6), ("d/sub/y", 7), ("d/b", 4)] {
            store.write(path, 0, b"x").unwrap();
            rate(&mut store, path, rating);
        }
        let mut live = Live { moves: true, ..Live::new(&mut store, "d", "rating > 3", None).unwrap() };
        let mut plain = Live::new(&mut store, "d", "rating > 3", None).unwrap();
        let moved = |from: &str, to: &str| (event::MOVED, alloc::format!("{from}\0{to}"));
        let mut tell = |store: &mut DiskStore<MemDevice>, changes: &[Change]| (said(&live.update(store, changes).unwrap()), said(&plain.update(store, changes).unwrap()));
        // A file renamed in it.
        store.rename("d/a", "d/a2").unwrap();
        let (told, before) = tell(&mut store, &[Change::renamed("d/a", "d/a2")]);
        assert_eq!(told, [moved("a", "a2")]);
        assert_eq!(before, [(event::LEFT, "a".into()), (event::ENTERED, "a2".into())]);
        // A directory renamed: each match under it.
        store.rename("d/sub", "d/sub2").unwrap();
        assert_eq!(tell(&mut store, &[Change::renamed("d/sub", "d/sub2")]).0, [moved("sub/x", "sub2/x"), moved("sub/y", "sub2/y")]);
        // Two renames in one commit, and a value out of range after one.
        store.rename("d/a2", "d/a3").unwrap();
        store.rename("d/a3", "d/sub2/a").unwrap();
        store.rename("d/sub2/x", "d/x").unwrap();
        let changes = [Change::renamed("d/a2", "d/a3"), Change::renamed("d/a3", "d/sub2/a"), Change::renamed("d/sub2/x", "d/x"), rate(&mut store, "d/x", 0)];
        assert_eq!(tell(&mut store, &changes).0, [(event::LEFT, "sub2/x".into()), moved("a2", "sub2/a")]);
        // In and out of the directory: as before.
        store.rename("d/b", "other/b").unwrap();
        store.rename("other/c", "d/c").unwrap();
        assert_eq!(tell(&mut store, &[Change::renamed("d/b", "other/b"), Change::renamed("other/c", "d/c")]).0, [(event::LEFT, "b".into()), (event::ENTERED, "c".into())]);
        // Over another match: that one left, this one moved there.
        store.rename("d/c", "d/sub2/a").unwrap();
        assert_eq!(tell(&mut store, &[Change::renamed("d/c", "d/sub2/a")]).0, [(event::LEFT, "sub2/a".into()), moved("c", "sub2/a")]);
        // A chain in one commit (y to z as a to y): the one ahead first.
        store.rename("d/sub2/y", "d/z").unwrap();
        store.rename("d/sub2/a", "d/sub2/y").unwrap();
        let changes = [Change::renamed("d/sub2/y", "d/z"), Change::renamed("d/sub2/a", "d/sub2/y")];
        assert_eq!(tell(&mut store, &changes).0, [moved("sub2/y", "z"), moved("sub2/a", "sub2/y")]);
        // A ring - two swapped through a third name: LEFT and ENTERED.
        store.rename("d/z", "d/t").unwrap();
        store.rename("d/sub2/y", "d/z").unwrap();
        store.rename("d/t", "d/sub2/y").unwrap();
        let changes = [Change::renamed("d/z", "d/t"), Change::renamed("d/sub2/y", "d/z"), Change::renamed("d/t", "d/sub2/y")];
        assert_eq!(tell(&mut store, &changes).0, [(event::LEFT, "sub2/y".into()), (event::LEFT, "z".into()), (event::ENTERED, "sub2/y".into()), (event::ENTERED, "z".into())]);
        assert_eq!(live.matches, matches(&mut store, "d", "rating > 3", None).unwrap());
        assert_eq!(live.matches, plain.matches);
    }

    #[test]
    fn what_a_hold_keeps_is_read_back() {
        let live = Live { dir: "a/b".into(), text: "x == \"y\"".into(), matches: BTreeSet::new(), view: None, moves: false };
        assert_eq!(Live::parts(&live.to_bytes()), Some((false, None, "a/b", "x == \"y\"")));
        let live = Live { moves: true, ..live };
        assert_eq!(Live::parts(&live.to_bytes()), Some((true, None, "a/b", "x == \"y\"")));
        assert_eq!(Live::parts(b"no zero"), None);
    }
}
