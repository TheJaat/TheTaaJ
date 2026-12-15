//! A user's view of the volume (K108, users-1; `docs/design/users.md`).
//!
//! A user's session is not given the root's channel: whoever holds it can
//! name any path, whatever mounts the program keeps (J62's are in its own
//! memory). It is given a channel the service confines, opened with
//! `open::VIEW` on the root's read-write channel - a view:
//!
//!   - the user's home, `home/NAME` and all in it: read, and changed if
//!     the channel may change files (the home itself is not removed or
//!     renamed through its view);
//!   - `home`: only NAME in it;
//!   - other homes, and the paths listed in `etc/private` (and that file
//!     itself): not there - NotFound, never listed, never told to a watch;
//!   - everything else: read only.
//!
//! Every node opened through a view keeps it (`Node::view`); `..` cannot
//! leave a channel's directory (entry 115), so a view is all its holder
//! reaches.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::nodes::REMOVED;
use crate::{names, Store};

/// The list of private paths, one a line, `#` for a comment.
pub const PRIVATE: &str = "etc/private";

/// Most lines of `PRIVATE` read, and its most bytes.
const PRIVATE_MAX: usize = 64;
const PRIVATE_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// The user's home, a path from the root: "home/NAME".
    pub home: String,
    /// The paths no view shows, from the root, `PRIVATE` among them.
    pub private: Vec<String>,
}

/// Whether `path` is `prefix` or below it (paths from the root, "" the root).
fn under(path: &str, prefix: &str) -> bool {
    prefix.is_empty() || path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

/// A path in its plain form: its names joined by "/".
fn plain(path: &str) -> String {
    names(path).collect::<Vec<_>>().join("/")
}

impl View {
    /// The view of `home`, with the private paths `store` lists.
    pub fn new(store: &mut impl Store, home: &str) -> Arc<View> {
        Arc::new(View { home: plain(home), private: read_private(store) })
    }

    /// Whether the view shows what `path` names.
    pub fn visible(&self, path: &str) -> bool {
        let first = names(path).next();
        if first == Some(REMOVED) {
            return false;
        }
        if self.private.iter().any(|private| under(path, private)) {
            return false;
        }
        // Inside `home`: the way to the user's own, and all in it.
        if first == Some("home") {
            return under(path, &self.home) || under(&self.home, path);
        }
        true
    }

    /// Whether what `path` names may be changed through the view (by a
    /// channel that may change files): inside the home, not the home.
    pub fn writable(&self, path: &str) -> bool {
        path != self.home && under(path, &self.home)
    }

    /// How a hold keeps it (K146): the home; the private list is read
    /// again from the volume when it is taken back.
    pub fn describe(&self) -> &str {
        &self.home
    }
}

/// The private paths: `PRIVATE`'s lines, and `PRIVATE` itself. A file
/// that cannot be read hides only itself - and the user's own files and
/// homes are still kept apart by `visible`.
fn read_private(store: &mut impl Store) -> Vec<String> {
    let mut private = alloc::vec![String::from(PRIVATE)];
    let mut bytes = alloc::vec![0u8; PRIVATE_BYTES];
    if let Ok(n) = store.read(PRIVATE, 0, &mut bytes) {
        let text = String::from_utf8_lossy(&bytes[..n]);
        for line in text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).take(PRIVATE_MAX) {
            let path = plain(line);
            if !path.is_empty() && !private.contains(&path) {
                private.push(path);
            }
        }
    }
    private
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RamStore;

    fn view(private: &str) -> Arc<View> {
        let mut store = RamStore::new();
        store.make_directory("etc").unwrap();
        store.write(PRIVATE, 0, private.as_bytes()).unwrap();
        View::new(&mut store, "/home/ann/")
    }

    #[test]
    fn a_view_shows_its_home_the_system_and_nothing_private() {
        let v = view("# keys and passwords\netc/users\n/var/keys/\n\n");
        assert_eq!(v.home, "home/ann");
        assert_eq!(v.private, ["etc/private", "etc/users", "var/keys"]);
        for shown in ["", "bin", "bin/ls", "etc", "etc/hosts", "home", "home/ann", "home/ann/notes", "var", "var/log/system.log", "home.txt", "homework/x", "etc/users2"] {
            assert!(v.visible(shown), "{shown} hidden");
        }
        for hidden in ["home/bob", "home/bob/notes", "home/an", "home/anne", "home/anne/x", "etc/users", "etc/private", "var/keys", "var/keys/ring", REMOVED, ".taaj-removed/3"] {
            assert!(!v.visible(hidden), "{hidden} shown");
        }
    }

    #[test]
    fn only_inside_the_home_is_changed() {
        let v = view("");
        for yes in ["home/ann/notes", "home/ann/a/b/c"] {
            assert!(v.writable(yes), "{yes}");
        }
        for no in ["", "home", "home/ann", "home/annex", "home/bob/x", "bin/ls", "etc", "tmp"] {
            assert!(!v.writable(no), "{no}");
        }
    }

    #[test]
    fn a_missing_or_huge_private_list_hides_at_least_itself() {
        let mut store = RamStore::new();
        assert_eq!(View::new(&mut store, "home/ann").private, ["etc/private"]);
        store.make_directory("etc").unwrap();
        let many: String = (0..200).map(|n| alloc::format!("p{n}\n")).collect();
        store.write(PRIVATE, 0, many.as_bytes()).unwrap();
        assert_eq!(View::new(&mut store, "home/ann").private.len(), 1 + PRIVATE_MAX);
    }
}
