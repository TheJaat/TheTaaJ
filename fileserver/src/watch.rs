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
use alloc::vec::Vec;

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
}
