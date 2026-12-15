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

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::view::View;
use crate::Store;

use crate::protocol::event;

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
    let to = change.to.as_deref();
    // What is watched, itself.
    if change.path == watched {
        return Some(match change.what {
            What::Made => message(event::MADE, ""),
            What::Changed => message(event::CHANGED, ""),
            What::Removed => message(event::REMOVED, ""),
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
}
