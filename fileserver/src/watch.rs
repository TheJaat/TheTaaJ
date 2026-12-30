//! Change notification (J69): what a watch hears of a change.
//!
//! A client WATCHes a file or a directory (`protocol::WATCH`), and the
//! service keeps the channel it sent. Each change a request makes is
//! noted - what happened, and to which path (`Change`, from `Nodes`) -
//! and once the commit that made it is on the disk, every watch is
//! asked here what, if anything, it hears of it: one event, a code and
//! a name (`protocol::event`).
//!
//! A watch is on a path, as it was when it was made: a watched file or
//! directory that is renamed is heard of (RENAMED, with its new path),
//! and the watch then hears of nothing more under the old name - the
//! client watches the new one if it wants to. As inotify does it, near
//! enough: one level - a watched directory hears of the names in it,
//! not of what happens inside its subdirectories.
//!
//! A change made behind the requests - a roll back to a snapshot, a
//! writable clone made or deleted (J114, j114-rest-1) - changes files no
//! request named. Each watch is told of it all the same: what every
//! watch can see is looked at before (`Watchers::look`) and after
//! (`Watchers::replaced`), and the differences become the changes a
//! request would have noted - a name made, removed, or changed.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::view::View;
use crate::Store;

use crate::protocol::{event, Kind, Status};

/// What a change did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// Something was made where nothing was: a file, a directory.
    Made,
    /// A file's bytes or its time changed.
    Changed,
    /// Removed.
    Removed,
    /// Renamed, to `Change::to`.
    Renamed,
    /// Anything under the path may have changed, behind the requests: a
    /// roll back (j114-rest-1). For what follows changes whole trees - a
    /// live query runs again, the MAP cache forgets - never told to a
    /// watch as it is: each hears what `Watchers::replaced` found.
    Replaced,
    /// The directory at the path changed behind the requests in ways not
    /// worked out - too many names to compare (`LOOK_MAX`): a watch on
    /// it hears OVERFLOWED, with the other changes, once they are on the
    /// disk (j114-rest-1).
    Overflowed,
}

/// One change a request made: what, to which path from the root, and -
/// for a rename - the path it went to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub what: What,
    pub path: String,
    pub to: Option<String>,
}

impl Change {
    pub fn new(what: What, path: &str) -> Change {
        Change { what, path: String::from(path), to: None }
    }

    pub fn renamed(from: &str, to: &str) -> Change {
        Change { what: What::Renamed, path: String::from(from), to: Some(String::from(to)) }
    }
}

/// The directory a path is in ("" is the root), and its last name.
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn message(code: u8, name: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(1 + name.len());
    bytes.push(code);
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// The event a watch on `watched` (a directory, or a file) hears of
/// `change`, if any: the message to send on its channel.
pub fn event(watched: &str, directory: bool, change: &Change) -> Option<Vec<u8>> {
    match change.what {
        What::Replaced => return None,
        What::Overflowed => return (directory && change.path == watched).then(|| alloc::vec![event::OVERFLOWED]),
        _ => {}
    }
    let to = change.to.as_deref();
    // What is watched, itself.
    if change.path == watched {
        return Some(match change.what {
            What::Made => message(event::MADE, ""),
            What::Changed => message(event::CHANGED, ""),
            What::Removed => message(event::REMOVED, ""),
            What::Replaced | What::Overflowed => return None,
            What::Renamed => {
                let mut bytes = message(event::RENAMED, "");
                bytes.push(0);
                bytes.extend_from_slice(to.unwrap_or("").as_bytes());
                bytes
            }
        });
    }
    // Something else took its name: it is new.
    if to == Some(watched) {
        return Some(message(event::MADE, ""));
    }
    if !directory {
        return None;
    }
    // A name in the watched directory.
    let (from_in, from_name) = match split(&change.path) {
        (parent, name) if parent == watched => (true, name),
        _ => (false, ""),
    };
    let (to_in, to_name) = match to.map(split) {
        Some((parent, name)) if parent == watched => (true, name),
        _ => (false, ""),
    };
    match change.what {
        What::Renamed => match (from_in, to_in) {
            (true, true) => {
                let mut bytes = message(event::RENAMED, from_name);
                bytes.push(0);
                bytes.extend_from_slice(to_name.as_bytes());
                Some(bytes)
            }
            (true, false) => Some(message(event::REMOVED, from_name)),
            (false, true) => Some(message(event::MADE, to_name)),
            (false, false) => None,
        },
        what if from_in => Some(message(
            match what {
                What::Made => event::MADE,
                What::Changed => event::CHANGED,
                _ => event::REMOVED,
            },
            from_name,
        )),
        _ => None,
    }
}

/// What a list of watches needs of the system around it: the file
/// service's channels, its port and its hold (K146) - pretend ones in
/// the tests (watch-sweep-1).
pub trait WatchChannels {
    /// Whether the client has closed its end; anything it sent on the
    /// channel (a watch is answered, never asked) is taken and dropped.
    fn closed(&mut self, channel: u64) -> bool;
    /// Sends one event.
    fn send(&mut self, channel: u64, event: &[u8]) -> Sent;
    /// The service is to be woken, under `key`, when `channel` is
    /// ready: a message, or its client gone. Once; bound again after.
    fn bind(&mut self, channel: u64, key: u64);
    /// The watch is over: the channel unbound and closed, and its entry
    /// in the hold forgotten.
    fn let_go(&mut self, channel: u64, key: u64);
}

/// What sending an event came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Done,
    /// The channel is full: the event is lost, and OVERFLOWED goes
    /// first once there is room.
    Full,
    /// The client has gone.
    Gone,
}

/// One watch: its channel, what it watches, its key (its name in the
/// hold, "watch.KEY", and in the port's wakes).
#[derive(Debug)]
pub struct Watcher {
    pub channel: u64,
    pub path: String,
    pub directory: bool,
    pub key: u64,
    /// An event found the channel full: OVERFLOWED goes first.
    pub overflowed: bool,
    /// Asked through a user's view (K108): it hears only of what the
    /// view shows (`seen`).
    pub view: Option<Arc<View>>,
}

impl Watcher {
    /// How a hold keeps it (K146): 1 for a directory or 0, with VIEWED
    /// added if it has a view; the path; then, with a view, a 0 byte and
    /// the view's home (no path holds a 0).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = alloc::vec![u8::from(self.directory) | if self.view.is_some() { VIEWED } else { 0 }];
        bytes.extend_from_slice(self.path.as_bytes());
        if let Some(view) = &self.view {
            bytes.push(0);
            bytes.extend_from_slice(view.describe().as_bytes());
        }
        bytes
    }

    /// A watch a hold kept, on `channel` under `key`: None if the bytes
    /// are not one.
    pub fn restore(store: &mut impl Store, bytes: &[u8], channel: u64, key: u64) -> Option<Watcher> {
        let (&first, rest) = bytes.split_first()?;
        if first & !(1 | VIEWED) != 0 {
            return None;
        }
        // A view's record cut before its home, or a home that is no
        // home: dropped, never a watch that hears of more.
        let (path, home) = match (rest.iter().position(|&b| b == 0), first & VIEWED != 0) {
            (Some(at), true) => (&rest[..at], Some(core::str::from_utf8(&rest[at + 1..]).ok()?)),
            (None, false) => (rest, None),
            _ => return None,
        };
        let path = String::from(core::str::from_utf8(path).ok()?);
        let view = match home {
            Some(home) => Some(View::restore(store, home)?),
            None => None,
        };
        Some(Watcher { channel, path, directory: first & 1 == 1, key, overflowed: false, view })
    }
}

/// A held watch's first byte (`Watcher::to_bytes`): it has a view.
const VIEWED: u8 = 2;

/// `change` as a view sees it (K108): what goes out of sight is removed
/// for it, what comes into sight is made, and the rest it never hears of
/// - so a watch through a view is not told another's names, nor where
/// a file of its own was moved to outside the view.
pub fn seen(view: &View, change: &Change) -> Option<Change> {
    let from = view.visible(&change.path);
    match (change.what, change.to.as_deref()) {
        (What::Renamed, Some(to)) => match (from, view.visible(to)) {
            (true, true) => Some(change.clone()),
            (true, false) => Some(Change::new(What::Removed, &change.path)),
            (false, true) => Some(Change::new(What::Made, to)),
            (false, false) => None,
        },
        _ => from.then(|| change.clone()),
    }
}

/// The most names of one watched directory compared across a change made
/// behind the requests (`Watchers::replaced`): a watch on a bigger one
/// hears OVERFLOWED instead - anything may have changed, look again.
pub const LOOK_MAX: usize = 1024;

/// What a watch can see of one thing (j114-rest-1): enough to tell
/// whether a request would have said it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    kind: Kind,
    size: u64,
    stamp: u64,
    time: u64,
    owner: u32,
    group: u32,
    mode: u32,
}

/// `path` as a watch sees it; None if nothing is there.
fn seen_at(store: &mut impl Store, path: &str) -> Option<Seen> {
    match store.stat_all(path, false) {
        Ok(all) => Some(Seen { kind: all.kind, size: all.size, stamp: all.stamp, time: all.time, owner: all.meta.owner, group: all.meta.group, mode: all.meta.mode }),
        Err(Status::NotFound | Status::NotDirectory) => None,
        // There, but not to be described (a file whose user's key is not
        // loaded): its kind and size, which a stat would give.
        Err(_) => store.stat(path).ok().map(|(kind, size)| Seen { kind, size, stamp: 0, time: 0, owner: 0, group: 0, mode: 0 }),
    }
}

/// What one watched path looked like.
#[derive(Debug)]
struct Looked {
    path: String,
    /// Watched as a directory: its names looked at, if it is one.
    directory: bool,
    itself: Option<Seen>,
    /// A directory's names, each as seen; None for a file, or for a
    /// directory past LOOK_MAX names.
    names: Option<BTreeMap<String, Seen>>,
    too_many: bool,
}

fn look_at(store: &mut impl Store, path: &str, directory: bool) -> Looked {
    let itself = seen_at(store, path);
    let mut too_many = false;
    let names = match &itself {
        Some(seen) if directory && seen.kind == Kind::Directory => {
            let mut listed: Vec<String> = Vec::new();
            let _ = store.list(path, 0, &mut |name, _, _| {
                listed.push(String::from(name));
                too_many = listed.len() > LOOK_MAX;
                !too_many
            });
            // The file service's own, at a tree's root: never told of.
            listed.retain(|name| !(crate::nodes::holds_removed(path) && name == crate::nodes::REMOVED));
            match too_many {
                true => None,
                false => Some(
                    listed
                        .into_iter()
                        .filter_map(|name| {
                            let full = if path.is_empty() { name.clone() } else { alloc::format!("{path}/{name}") };
                            seen_at(store, &full).map(|seen| (name, seen))
                        })
                        .collect(),
                ),
            }
        }
        _ => None,
    };
    Looked { path: String::from(path), directory, itself, names, too_many }
}

/// What every watch could see before a change made behind the requests:
/// each watched path once (`Watchers::look`).
#[derive(Debug, Default)]
pub struct Look {
    looked: Vec<Looked>,
}

impl Look {
    /// Whether there was nothing to look at: nobody watches.
    pub fn is_empty(&self) -> bool {
        self.looked.is_empty()
    }
}

/// The changes between `before` and `after` of one watched path, as a
/// request would have noted them, onto `out` (`replaced` puts them in
/// order).
fn differences(before: &Looked, after: &Looked, out: &mut Vec<Change>) {
    let path = before.path.as_str();
    let kind = |seen: &Option<Seen>| seen.as_ref().map(|seen| seen.kind);
    // The path itself: made, removed, or another kind in its place.
    let mut itself = Vec::new();
    match (&before.itself, &after.itself) {
        (None, Some(_)) => itself.push(Change::new(What::Made, path)),
        (Some(_), None) => itself.push(Change::new(What::Removed, path)),
        (Some(_), Some(_)) if kind(&before.itself) != kind(&after.itself) => {
            itself.push(Change::new(What::Removed, path));
            itself.push(Change::new(What::Made, path));
        }
        // A file's bytes, time or metadata (a directory's own are not
        // what a watch on it hears of: its names are).
        (Some(old), Some(new)) if old.kind != Kind::Directory && old != new => itself.push(Change::new(What::Changed, path)),
        _ => {}
    }
    // Its names: none where it is no directory; not compared where it
    // has too many, before or after (`replaced` says OVERFLOWED).
    if before.too_many || after.too_many {
        out.extend(itself);
        return;
    }
    let empty = BTreeMap::new();
    let mut names = Vec::new();
    names_differ(path, before.names.as_ref().unwrap_or(&empty), after.names.as_ref().unwrap_or(&empty), &mut names);
    out.extend(itself.into_iter().chain(names));
}

fn names_differ(path: &str, old: &BTreeMap<String, Seen>, new: &BTreeMap<String, Seen>, out: &mut Vec<Change>) {
    let full = |name: &str| if path.is_empty() { String::from(name) } else { alloc::format!("{path}/{name}") };
    for (name, seen) in old {
        match new.get(name) {
            None => out.push(Change::new(What::Removed, &full(name))),
            Some(now) if now.kind != seen.kind => {
                out.push(Change::new(What::Removed, &full(name)));
                out.push(Change::new(What::Made, &full(name)));
            }
            Some(now) if now.kind != Kind::Directory && now != seen => out.push(Change::new(What::Changed, &full(name))),
            Some(_) => {}
        }
    }
    for name in new.keys().filter(|name| !old.contains_key(*name)) {
        out.push(Change::new(What::Made, &full(name)));
    }
}

/// The service's watches (J69). Each one's channel wakes the service
/// when its client closes it (`bind`): the watch goes then, with its
/// hold entry - not at the next change it would hear of, which on a
/// quiet directory might be never (watch-sweep-1, MaK-WSL's finding).
#[derive(Debug, Default)]
pub struct Watchers {
    list: Vec<Watcher>,
}

impl Watchers {
    pub fn new() -> Watchers {
        Watchers { list: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// A new watch (already kept in the hold by the caller), bound to
    /// wake the service when its client closes it.
    pub fn add(&mut self, watcher: Watcher, channels: &mut impl WatchChannels) {
        channels.bind(watcher.channel, watcher.key);
        self.list.push(watcher);
    }

    /// The service was woken for watch `key`: if its client has gone,
    /// the watch goes; otherwise it is bound again. False if there is
    /// no such watch (gone already).
    pub fn woken(&mut self, key: u64, channels: &mut impl WatchChannels) -> bool {
        let Some(index) = self.list.iter().position(|watcher| watcher.key == key) else {
            return false;
        };
        let channel = self.list[index].channel;
        if channels.closed(channel) {
            let gone = self.list.remove(index);
            channels.let_go(gone.channel, gone.key);
        } else {
            channels.bind(channel, key);
        }
        true
    }

    /// Every watch whose client has gone, gone (before refusing a new
    /// one for want of room).
    pub fn sweep(&mut self, channels: &mut impl WatchChannels) {
        let mut index = 0;
        while index < self.list.len() {
            if channels.closed(self.list[index].channel) {
                let gone = self.list.remove(index);
                channels.let_go(gone.channel, gone.key);
            } else {
                index += 1;
            }
        }
    }

    /// What every watch can see now (j114-rest-1), before a change made
    /// behind the requests: each watched path once.
    pub fn look(&self, store: &mut impl Store) -> Look {
        let mut look = Look::default();
        for watcher in &self.list {
            match look.looked.iter_mut().find(|looked| looked.path == watcher.path) {
                // A file's watch and a directory's on one path: the
                // directory's look holds the file's.
                Some(looked) if watcher.directory && !looked.directory => {
                    *looked = look_at(store, &watcher.path, true);
                }
                Some(_) => {}
                None => look.looked.push(look_at(store, &watcher.path, watcher.directory)),
            }
        }
        look
    }

    /// After a change made behind the requests (a roll back, a clone made
    /// or deleted): what every watch can see compared with `before`, and
    /// the differences as the changes requests note - each once, in the
    /// order found - for the caller to note with the request's
    /// (`Nodes::note`), so that every watch is told once they are on the
    /// disk, as of any change. A directory too big to compare, before or
    /// after: what happened to it itself, and Overflowed - its watches
    /// hear OVERFLOWED, a watch on it as a file its own change.
    pub fn replaced(&self, store: &mut impl Store, before: Look) -> Vec<Change> {
        let mut changes: Vec<Change> = Vec::new();
        let mut overflowed: Vec<Change> = Vec::new();
        for old in &before.looked {
            let new = look_at(store, &old.path, old.directory);
            if old.too_many || new.too_many {
                overflowed.push(Change::new(What::Overflowed, &old.path));
            }
            let mut found = Vec::new();
            differences(old, &new, &mut found);
            for change in found {
                if !changes.contains(&change) {
                    changes.push(change);
                }
            }
        }
        // In the order requests could have made them, whichever watch
        // found each: what was removed, the deepest first (a directory's
        // names before it); what changed; what was made, the shallowest
        // first (a directory before its names).
        let depth = |change: &Change| crate::names(&change.path).count();
        changes.sort_by(|a, b| {
            let phase = |change: &Change| match change.what {
                What::Removed => 0,
                What::Made => 2,
                _ => 1,
            };
            let order = |change: &Change| match change.what {
                What::Removed => usize::MAX - depth(change),
                _ => depth(change),
            };
            (phase(a), order(a), &a.path).cmp(&(phase(b), order(b), &b.path))
        });
        // OVERFLOWED last: a watch hears anything else first.
        changes.extend(overflowed);
        changes
    }

    /// Every watch told of `changes`, in order. A channel that is full
    /// loses the event, and the watch hears OVERFLOWED first once there
    /// is room; a channel whose client has gone ends its watch.
    pub fn tell(&mut self, changes: &[Change], channels: &mut impl WatchChannels) {
        for change in changes {
            let mut index = 0;
            while index < self.list.len() {
                let watcher = &mut self.list[index];
                let change = match &watcher.view {
                    Some(view) => match seen(view, change) {
                        Some(change) => change,
                        None => {
                            index += 1;
                            continue;
                        }
                    },
                    None => change.clone(),
                };
                let keep = match event(&watcher.path, watcher.directory, &change) {
                    Some(bytes) => tell_one(watcher, &bytes, channels),
                    None => true,
                };
                if keep {
                    index += 1;
                } else {
                    let gone = self.list.remove(index);
                    channels.let_go(gone.channel, gone.key);
                }
            }
        }
    }
}

/// Sends one event to a watch; false if its client has gone.
fn tell_one(watcher: &mut Watcher, bytes: &[u8], channels: &mut impl WatchChannels) -> bool {
    if watcher.overflowed {
        match channels.send(watcher.channel, &[event::OVERFLOWED]) {
            Sent::Done => watcher.overflowed = false,
            Sent::Full => return true,
            Sent::Gone => return false,
        }
    }
    match channels.send(watcher.channel, bytes) {
        Sent::Done => true,
        Sent::Full => {
            watcher.overflowed = true;
            true
        }
        Sent::Gone => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::event::*;

    fn said(watched: &str, directory: bool, change: Change) -> Option<(u8, String)> {
        event(watched, directory, &change).map(|bytes| (bytes[0], String::from_utf8(bytes[1..].to_vec()).unwrap()))
    }

    #[test]
    fn a_directory_hears_of_its_names() {
        let d = |change| said("docs", true, change);
        assert_eq!(d(Change::new(What::Made, "docs/a")), Some((MADE, String::from("a"))));
        assert_eq!(d(Change::new(What::Changed, "docs/a")), Some((CHANGED, String::from("a"))));
        assert_eq!(d(Change::new(What::Removed, "docs/a")), Some((REMOVED, String::from("a"))));
        assert_eq!(d(Change::renamed("docs/a", "docs/b")), Some((RENAMED, String::from("a\0b"))));
        // Moved away, moved in.
        assert_eq!(d(Change::renamed("docs/a", "elsewhere/a")), Some((REMOVED, String::from("a"))));
        assert_eq!(d(Change::renamed("elsewhere/c", "docs/c")), Some((MADE, String::from("c"))));
        // Not in it: deeper, beside it, a name that starts the same.
        assert_eq!(d(Change::new(What::Made, "docs/sub/x")), None);
        assert_eq!(d(Change::new(What::Made, "other/x")), None);
        assert_eq!(d(Change::new(What::Made, "docsy/x")), None);
        // Itself: removed, renamed.
        assert_eq!(d(Change::new(What::Removed, "docs")), Some((REMOVED, String::new())));
        assert_eq!(d(Change::renamed("docs", "old/docs")), Some((RENAMED, String::from("\0old/docs"))));
    }

    #[test]
    fn the_root_hears_of_names_at_the_top() {
        assert_eq!(said("", true, Change::new(What::Made, "notes")), Some((MADE, String::from("notes"))));
        assert_eq!(said("", true, Change::new(What::Made, "docs/notes")), None);
    }

    #[test]
    fn a_file_hears_of_itself_only() {
        let f = |change| said("docs/a", false, change);
        assert_eq!(f(Change::new(What::Changed, "docs/a")), Some((CHANGED, String::new())));
        assert_eq!(f(Change::new(What::Removed, "docs/a")), Some((REMOVED, String::new())));
        assert_eq!(f(Change::renamed("docs/a", "docs/b")), Some((RENAMED, String::from("\0docs/b"))));
        // Another file renamed over it: a new one in its place.
        assert_eq!(f(Change::renamed("docs/new", "docs/a")), Some((MADE, String::new())));
        assert_eq!(f(Change::new(What::Changed, "docs/b")), None);
        assert_eq!(f(Change::new(What::Made, "docs/a/x")), None);
    }

    /// Pretend channels: which clients have gone, what was sent, what is
    /// bound, and what the hold still keeps.
    #[derive(Default)]
    struct Pretend {
        gone: Vec<u64>,
        sent: Vec<(u64, Vec<u8>)>,
        bound: Vec<(u64, u64)>,
        held: Vec<u64>,
        closes_asked: usize,
    }

    impl WatchChannels for Pretend {
        fn closed(&mut self, channel: u64) -> bool {
            self.closes_asked += 1;
            self.gone.contains(&channel)
        }
        fn send(&mut self, channel: u64, event: &[u8]) -> Sent {
            if self.gone.contains(&channel) {
                return Sent::Gone;
            }
            self.sent.push((channel, event.to_vec()));
            Sent::Done
        }
        fn bind(&mut self, channel: u64, key: u64) {
            self.bound.retain(|&(c, _)| c != channel);
            self.bound.push((channel, key));
        }
        fn let_go(&mut self, channel: u64, key: u64) {
            self.bound.retain(|&(c, _)| c != channel);
            self.held.retain(|&k| k != key);
        }
    }

    fn watch(watchers: &mut Watchers, channels: &mut Pretend, channel: u64, path: &str) {
        channels.held.push(channel + 1000);
        watchers.add(Watcher { channel, path: String::from(path), directory: true, key: channel + 1000, overflowed: false, view: None }, channels);
    }

    /// watch-sweep-1 (MaK-WSL): a watch on a quiet directory, closed, is
    /// gone when its close wakes the service - with no change made, and
    /// its hold entry and its binding with it.
    #[test]
    fn a_closed_watch_goes_when_it_is_closed_not_at_the_next_change() {
        let mut watchers = Watchers::new();
        let mut channels = Pretend::default();
        watch(&mut watchers, &mut channels, 7, "quiet");
        assert_eq!((watchers.len(), channels.bound.clone(), channels.held.clone()), (1, vec![(7, 1007)], vec![1007]), "bound to wake, kept in the hold");
        // A wake while the client is still there: bound again, kept.
        assert!(watchers.woken(1007, &mut channels));
        assert_eq!((watchers.len(), channels.bound.len()), (1, 1));
        // The client closes it; the close wakes the service.
        channels.gone.push(7);
        assert!(watchers.woken(1007, &mut channels));
        assert_eq!((watchers.len(), channels.bound.len(), channels.held.len()), (0, 0, 0), "gone, unbound, forgotten - no change needed");
        assert!(!watchers.woken(1007, &mut channels), "a wake for a watch gone already");
        assert!(channels.sent.is_empty(), "nothing was told");
    }

    /// Of 64 watches, the closed ones go - each on its own wake, or all
    /// in a sweep - and the others stay, and still hear of changes.
    #[test]
    fn of_many_watches_only_the_closed_ones_go() {
        let mut watchers = Watchers::new();
        let mut channels = Pretend::default();
        for channel in 0..64 {
            watch(&mut watchers, &mut channels, channel, "d");
        }
        // Every third closed: half woken one by one, the rest swept.
        let closed: Vec<u64> = (0..64).filter(|c| c % 3 == 0).collect();
        channels.gone.extend(&closed);
        for &channel in closed.iter().take(11) {
            assert!(watchers.woken(channel + 1000, &mut channels));
        }
        assert_eq!(watchers.len(), 64 - 11);
        watchers.sweep(&mut channels);
        assert_eq!(watchers.len(), 64 - closed.len());
        assert_eq!(channels.held.len(), 64 - closed.len(), "only their hold entries went");
        assert!(channels.bound.iter().all(|&(c, _)| c % 3 != 0) && channels.bound.len() == 64 - closed.len());
        // The rest still hear of a change in "d".
        watchers.tell(&[Change::new(What::Made, "d/f")], &mut channels);
        assert_eq!(channels.sent.len(), 64 - closed.len());
    }

    /// Telling: a full channel loses the event and hears OVERFLOWED first
    /// later; a client gone ends its watch there too.
    #[test]
    fn telling_ends_a_watch_whose_client_has_gone() {
        let mut watchers = Watchers::new();
        let mut channels = Pretend::default();
        watch(&mut watchers, &mut channels, 1, "d");
        watch(&mut watchers, &mut channels, 2, "d");
        channels.gone.push(2);
        watchers.tell(&[Change::new(What::Made, "d/f")], &mut channels);
        assert_eq!((watchers.len(), channels.held.clone()), (1, vec![1001]));
    }

    // ---- told of a roll back, a clone made or deleted (j114-rest-1) ------

    fn disk(blocks: u32) -> crate::disk::DiskStore<taajfs::MemDevice> {
        let mut device = taajfs::MemDevice::new(u64::from(blocks));
        taajfs::format_volume(&mut device, u64::from(blocks)).unwrap();
        crate::disk::DiskStore::mount(device).unwrap()
    }

    fn watch_as(watchers: &mut Watchers, channels: &mut Pretend, channel: u64, path: &str, directory: bool) {
        channels.held.push(channel + 1000);
        watchers.add(Watcher { channel, path: String::from(path), directory, key: channel + 1000, overflowed: false, view: None }, channels);
    }

    fn heard(channels: &Pretend, channel: u64) -> Vec<(u8, String)> {
        channels.sent.iter().filter(|(c, _)| *c == channel).map(|(_, bytes)| (bytes[0], String::from_utf8(bytes[1..].to_vec()).unwrap())).collect()
    }

    /// A roll back changes files no request named: each watch hears what
    /// changed of what it watches - names made, removed, changed, of
    /// another kind; a file itself; a directory that goes, its names
    /// first - and nothing of what it does not (one level, as J69), and a
    /// watch on a quiet directory nothing at all. Each change once.
    #[test]
    fn a_roll_back_is_told_as_the_changes_it_made() {
        let mut s = disk(2048);
        s.make_directory("d").unwrap();
        s.make_directory("d/sub").unwrap();
        s.make_directory("q").unwrap();
        for (path, bytes) in [("d/same", &b"same"[..]), ("d/changed", b"before"), ("d/back", b"back"), ("d/kind", b"a file"), ("d/sub/deep", b"deep"), ("watched", b"before"), ("q/quiet", b"quiet")] {
            s.write(path, 0, bytes).unwrap();
        }
        s.snapshot_take("s").unwrap();
        // After it: what the roll back will undo.
        s.write("d/changed", 0, b"after!").unwrap();
        s.remove("d/back").unwrap();
        s.write("d/new", 0, b"new").unwrap();
        s.remove("d/kind").unwrap();
        s.make_directory("d/kind").unwrap();
        s.write("d/sub/deep", 0, b"DEEP").unwrap();
        s.set_mode("watched", 0o600).unwrap();
        s.make_directory("e").unwrap();
        s.write("e/x", 0, b"x").unwrap();
        let mut watchers = Watchers::new();
        let mut channels = Pretend::default();
        watch_as(&mut watchers, &mut channels, 1, "d", true);
        watch_as(&mut watchers, &mut channels, 2, "watched", false);
        watch_as(&mut watchers, &mut channels, 3, "e", true);
        watch_as(&mut watchers, &mut channels, 4, "q", true);
        watch_as(&mut watchers, &mut channels, 5, "", true);
        watch_as(&mut watchers, &mut channels, 6, "d", true);
        let look = watchers.look(&mut s);
        assert_eq!(look.looked.len(), 5, "each path looked at once");
        s.roll_back("s", None).unwrap();
        let changes = watchers.replaced(&mut s, look);
        assert!(channels.sent.is_empty(), "nothing told before the caller tells");
        watchers.tell(&changes, &mut channels);
        let d = [
            (REMOVED, String::from("kind")),
            (REMOVED, String::from("new")),
            (CHANGED, String::from("changed")),
            (MADE, String::from("back")),
            (MADE, String::from("kind")),
        ];
        assert_eq!(heard(&channels, 1), d);
        assert_eq!(heard(&channels, 6), d, "two watches on one path, each told");
        assert_eq!(heard(&channels, 2), [(CHANGED, String::new())], "its mode went back");
        assert_eq!(heard(&channels, 3), [(REMOVED, String::from("x")), (REMOVED, String::new())], "its names, then itself");
        assert!(heard(&channels, 4).is_empty(), "nothing changed in q");
        assert_eq!(heard(&channels, 5), [(REMOVED, String::from("e")), (CHANGED, String::from("watched"))]);
        let mut unique = changes.clone();
        unique.dedup();
        assert_eq!(unique.len(), changes.len());
        assert!(!changes.iter().any(|c| c.path.starts_with("d/sub/")), "one level: {changes:?}");
        // A directory that comes back: itself, then its names.
        s.make_directory("e").unwrap();
        s.write("e/y", 0, b"y").unwrap();
        s.snapshot_take("with-e").unwrap();
        s.remove("e/y").unwrap();
        s.remove("e").unwrap();
        let mut channels = Pretend::default();
        let mut watchers = Watchers::new();
        watch_as(&mut watchers, &mut channels, 3, "e", true);
        let look = watchers.look(&mut s);
        s.roll_back("with-e", None).unwrap();
        let changes = watchers.replaced(&mut s, look);
        watchers.tell(&changes, &mut channels);
        assert_eq!(heard(&channels, 3), [(MADE, String::new()), (MADE, String::from("y"))], "itself, then its names");
    }

    /// A directory too big to compare: its watch hears OVERFLOWED at once
    /// (anything may have changed), and the others their changes.
    #[test]
    fn a_directory_too_big_to_compare_is_told_overflowed() {
        let mut s = disk(8192);
        s.make_directory("big").unwrap();
        s.hold();
        for n in 0..=LOOK_MAX {
            s.write(&alloc::format!("big/{n}"), 0, b"").unwrap();
        }
        s.commit_held().unwrap();
        s.write("small", 0, b"before").unwrap();
        s.snapshot_take("s").unwrap();
        s.write("small", 0, b"after!").unwrap();
        let mut watchers = Watchers::new();
        let mut channels = Pretend::default();
        watch_as(&mut watchers, &mut channels, 1, "big", true);
        watch_as(&mut watchers, &mut channels, 2, "small", false);
        let look = watchers.look(&mut s);
        s.roll_back("s", None).unwrap();
        let changes = watchers.replaced(&mut s, look);
        assert!(channels.sent.is_empty(), "nothing told before the changes are on the disk, OVERFLOWED neither");
        watchers.tell(&changes, &mut channels);
        assert_eq!(heard(&channels, 1), [(OVERFLOWED, String::new())], "told with the others");
        assert_eq!(heard(&channels, 2), [(CHANGED, String::new())]);
        assert!(!watchers.list[0].overflowed, "told, not owed");
    }

    /// A file's watch and a directory's on one directory too big to
    /// compare, which a roll back removes: each hears something - the
    /// directory's OVERFLOWED and the removal, the file's the removal.
    #[test]
    fn every_watch_on_a_directory_too_big_hears_of_it() {
        let mut s = disk(8192);
        s.snapshot_take("s").unwrap();
        s.make_directory("big").unwrap();
        s.hold();
        for n in 0..=LOOK_MAX {
            s.write(&alloc::format!("big/{n}"), 0, b"").unwrap();
        }
        s.commit_held().unwrap();
        let mut watchers = Watchers::new();
        let mut channels = Pretend::default();
        watch_as(&mut watchers, &mut channels, 1, "big", true);
        watch_as(&mut watchers, &mut channels, 2, "big", false);
        let look = watchers.look(&mut s);
        s.roll_back("s", None).unwrap();
        let changes = watchers.replaced(&mut s, look);
        watchers.tell(&changes, &mut channels);
        assert_eq!(heard(&channels, 1), [(REMOVED, String::new()), (OVERFLOWED, String::new())]);
        assert_eq!(heard(&channels, 2), [(REMOVED, String::new())], "the file's watch is not left out");
    }

    /// A clone made and deleted: a watch on .clones hears it made and
    /// removed; one in the clone hears its names go with it - not the
    /// REMOVED its snapshot had, the file service's own in a clone too.
    #[test]
    fn a_clone_made_and_deleted_is_told() {
        let mut s = disk(2048);
        s.write("f", 0, b"f").unwrap();
        s.make_directory(crate::nodes::REMOVED).unwrap();
        s.write(&alloc::format!("{}/0", crate::nodes::REMOVED), 0, b"waits").unwrap();
        s.snapshot_take("s").unwrap();
        let mut watchers = Watchers::new();
        let mut channels = Pretend::default();
        watch_as(&mut watchers, &mut channels, 1, ".clones", true);
        watch_as(&mut watchers, &mut channels, 2, ".clones/c", true);
        let look = watchers.look(&mut s);
        s.clone_make("s", "c").unwrap();
        let changes = watchers.replaced(&mut s, look);
        watchers.tell(&changes, &mut channels);
        assert_eq!(heard(&channels, 1), [(MADE, String::from("c"))]);
        assert_eq!(heard(&channels, 2), [(MADE, String::new()), (MADE, String::from("f"))]);
        let mut channels = Pretend::default();
        let look = watchers.look(&mut s);
        s.clone_delete("c").unwrap();
        let changes = watchers.replaced(&mut s, look);
        watchers.tell(&changes, &mut channels);
        assert_eq!(heard(&channels, 1), [(REMOVED, String::from("c"))]);
        assert_eq!(heard(&channels, 2), [(REMOVED, String::from("f")), (REMOVED, String::new())]);
    }

    #[test]
    fn replaced_is_never_told_as_it_is() {
        let change = Change::new(What::Replaced, "");
        assert_eq!(said("", true, change.clone()), None);
        assert_eq!(said("d", true, Change::new(What::Replaced, "d/a")), None);
        assert_eq!(said("d/a", false, Change::new(What::Replaced, "d/a")), None);
    }
}
