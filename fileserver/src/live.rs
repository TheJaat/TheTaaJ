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
//! Running the whole query again, rather than reasoning about each
//! change, keeps the answer exactly what a QUERY would say at that
//! moment - whatever moved, into or out of the directory, a file or a
//! whole tree - and costs what a query costs: the indexes' records in
//! range, and the files they name.

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;

use crate::nodes::REMOVED;
use crate::protocol::{event, Status};
use crate::view::View;
use crate::watch::Change;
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
    /// query run again and its answer compared - and the answer kept.
    /// Err if it cannot be run any more: it has ended.
    pub fn update(&mut self, store: &mut impl Store, changes: &[Change]) -> Result<Vec<Vec<u8>>, Status> {
        if !changes.iter().any(|change| self.concerns(change)) {
            return Ok(Vec::new());
        }
        let now = matches(store, &self.dir, &self.text, self.view.as_deref())?;
        let mut events: Vec<Vec<u8>> = self.matches.difference(&now).map(|path| message(event::LEFT, path)).collect();
        events.extend(now.difference(&self.matches).map(|path| message(event::ENTERED, path)));
        self.matches = now;
        Ok(events)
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

    #[test]
    fn what_a_hold_keeps_is_read_back() {
        let live = Live { dir: "a/b".into(), text: "x == \"y\"".into(), matches: BTreeSet::new(), view: None };
        assert_eq!(Live::parts(&live.to_bytes()), Some((None, "a/b", "x == \"y\"")));
        assert_eq!(Live::parts(b"no zero"), None);
    }
}
