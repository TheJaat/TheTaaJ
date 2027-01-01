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
//!   - `.clones` (j114-rest-1): not there either - a writable clone holds
//!     a whole tree as it was, every home and private path in it, under
//!     names no rule above would catch; clones are the administrator's;
//!   - everything else: read only.
//!
//! Every node opened through a view keeps it (`Node::view`); `..` cannot
//! leave a channel's directory (entry 115), so a view is all its holder
//! reaches.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::disk::CLONES;
use crate::nodes::REMOVED;
use crate::{names, Status, Store};

/// The list of private paths, one a line, `#` for a comment.
pub const PRIVATE: &str = "etc/private";

/// Most lines of `PRIVATE` read, and its most bytes.
const PRIVATE_MAX: usize = 64;
const PRIVATE_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// The user's home, a path from the root: "home/NAME".
    pub home: String,
    /// The paths no view shows, from the root, `PRIVATE` among them -
    /// or None if the list could not be read when a held view came back
    /// (`restore`): then nothing but the home is shown.
    private: Option<Vec<String>>,
}

/// Whether `path` is `prefix` or below it (paths from the root, "" the root).
fn under(path: &str, prefix: &str) -> bool {
    prefix.is_empty() || path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

/// A path in its plain form: its names joined by "/".
fn plain(path: &str) -> String {
    names(path).collect::<Vec<_>>().join("/")
}

/// `home` in its plain form, if it is a home: "home/NAME", NAME a good
/// name. Anything else - "", "home", a deeper path - is no view's home:
/// with "" every path would be "in the home" (TheJat-WSL, mail 164).
fn home_of(home: &str) -> Option<String> {
    let parts: Vec<&str> = names(home).collect();
    match parts[..] {
        ["home", user] if user_name(user) => Some(plain(home)),
        _ => None,
    }
}

/// Whether `name` may be a user's: the `users` crate's rule (`valid_name`
/// there, which the user list keeps to), written again here for the file
/// service has no other use for that crate - 1 to 32 bytes, a lower-case
/// letter or `_`, then those, digits and `-`. A home of any other name is
/// none a user can have.
fn user_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'_')) && name.len() <= 32 && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

impl View {
    /// The view of `home` (OPEN with `open::VIEW`), on a store whose
    /// names are exact - with the private paths `store` lists, or the
    /// reason not: BadName for no home, NotSupported for a store that
    /// takes "HOME/BOB" for "home/bob" (FAT, exFAT, NTFS: a view compares
    /// bytes), and a private list that cannot be read, or is too long,
    /// refuses the view rather than show what it would hide.
    pub fn open(store: &mut impl Store, home: &str) -> Result<Arc<View>, Status> {
        let home = home_of(home).ok_or(Status::BadName)?;
        if !store.exact_names() {
            return Err(Status::NotSupported);
        }
        Ok(Arc::new(View { home, private: Some(read_private(store)?) }))
    }

    /// A view a hold kept, back (K146): None if `home` is no home, or the
    /// store's names are not exact - the record is dropped, never kept
    /// as a view of more. A private list that cannot be read now (the
    /// disk gone, disk-gone-1) leaves only the home shown, so the
    /// session's open files live through it.
    pub fn restore(store: &mut impl Store, home: &str) -> Option<Arc<View>> {
        let home = home_of(home)?;
        if !store.exact_names() {
            return None;
        }
        Some(Arc::new(View { home, private: read_private(store).ok() }))
    }

    /// Whether the view shows what `path` names.
    pub fn visible(&self, path: &str) -> bool {
        let first = names(path).next();
        if first == Some(REMOVED) || first == Some(CLONES) {
            return false;
        }
        let Some(private) = &self.private else {
            return under(path, &self.home) || under(&self.home, path);
        };
        if private.iter().any(|private| under(path, private)) {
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

    /// Whether `path` is the home or in it: a directory elsewhere says no
    /// size through the view (`Nodes`), which for `home` would count
    /// the users.
    pub fn mine(&self, path: &str) -> bool {
        under(path, &self.home)
    }

    /// How a hold keeps it (K146): the home; the private list is read
    /// again from the volume when it is taken back.
    pub fn describe(&self) -> &str {
        &self.home
    }
}

/// The private paths: `PRIVATE`'s lines, and `PRIVATE` itself; only
/// `PRIVATE` if there is no such file. Read to its end. Any other error,
/// a file over PRIVATE_BYTES or PRIVATE_MAX lines, or one that is not
/// text, is an error: a line dropped would be a path shown.
fn read_private(store: &mut impl Store) -> Result<Vec<String>, Status> {
    let mut private = alloc::vec![String::from(PRIVATE)];
    let mut bytes = alloc::vec![0u8; PRIVATE_BYTES + 1];
    let mut length = 0;
    loop {
        match store.read(PRIVATE, length as u64, &mut bytes[length..]) {
            Err(Status::NotFound) if length == 0 => return Ok(private),
            Err(status) => return Err(status),
            Ok(0) => break,
            Ok(n) => {
                length += n;
                if length > PRIVATE_BYTES {
                    return Err(Status::TooBig);
                }
            }
        }
    }
    let text = core::str::from_utf8(&bytes[..length]).map_err(|_| Status::BadRequest)?;
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).collect();
    if lines.len() > PRIVATE_MAX {
        return Err(Status::TooBig);
    }
    for line in lines {
        let path = plain(line);
        // "/" alone would hide everything: a view of nothing is no view.
        if path.is_empty() {
            return Err(Status::BadRequest);
        }
        if !private.contains(&path) {
            private.push(path);
        }
    }
    Ok(private)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RamStore;

    fn store(private: &str) -> RamStore {
        let mut store = RamStore::new();
        store.make_directory("etc").unwrap();
        store.write(PRIVATE, 0, private.as_bytes()).unwrap();
        store
    }

    fn view(private: &str) -> Arc<View> {
        View::open(&mut store(private), "/home/ann/").unwrap()
    }

    #[test]
    fn a_view_shows_its_home_the_system_and_nothing_private() {
        let v = view("# keys and passwords\netc/users\n/var/keys/\n\n");
        assert_eq!(v.home, "home/ann");
        assert_eq!(v.private.as_deref(), Some(&[String::from("etc/private"), String::from("etc/users"), String::from("var/keys")][..]));
        for shown in ["", "bin", "bin/ls", "etc", "etc/hosts", "home", "home/ann", "home/ann/notes", "var", "var/log/system.log", "home.txt", "homework/x", "etc/users2", ".clones2"] {
            assert!(v.visible(shown), "{shown} hidden");
        }
        for hidden in ["home/bob", "home/bob/notes", "home/an", "home/anne", "home/anne/x", "etc/users", "etc/private", "var/keys", "var/keys/ring", REMOVED, ".taaj-removed/3", CLONES, ".clones/c", ".clones/c/home/bob/notes", ".clones/c/home/ann/x"] {
            assert!(!v.visible(hidden), "{hidden} shown");
        }
        assert!(v.mine("home/ann") && v.mine("home/ann/x") && !v.mine("home") && !v.mine("") && !v.mine("home/annex"));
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
    fn a_view_is_only_of_a_home() {
        for bad in ["", "/", "home", "home/", "home/ann/x", "etc/ann", "home/Ann", "home/a b", "home/..", "home/.", "x/home/ann"] {
            assert_eq!(View::open(&mut store(""), bad).map(|_| ()), Err(Status::BadName), "{bad}");
            assert_eq!(View::restore(&mut store(""), bad), None, "{bad}: a held record with no home is dropped, not a view of more");
        }
        assert!(View::restore(&mut store(""), "home/ann").is_some());
    }

    #[test]
    fn a_private_list_that_cannot_be_read_whole_refuses_the_view() {
        // None at all: only the list itself is hidden.
        let mut none = RamStore::new();
        assert_eq!(View::open(&mut none, "home/ann").unwrap().private.as_deref(), Some(&[String::from(PRIVATE)][..]));
        // At the limits: read whole.
        let lines: String = (0..PRIVATE_MAX).map(|n| alloc::format!("p{n}\n")).collect();
        assert_eq!(View::open(&mut store(&lines), "home/ann").unwrap().private.as_ref().unwrap().len(), 1 + PRIVATE_MAX);
        // Past them, not text, or "/": refused - a dropped line would be a path shown.
        let more: String = (0..=PRIVATE_MAX).map(|n| alloc::format!("p{n}\n")).collect();
        let long = alloc::format!("{}\nlast\n", "#".repeat(PRIVATE_BYTES));
        for (text, status) in [(&more[..], Status::TooBig), (&long[..], Status::TooBig), ("/\n", Status::BadRequest), ("//\n", Status::BadRequest)] {
            assert_eq!(View::open(&mut store(text), "home/ann").map(|_| ()), Err(status), "{}", &text[..text.len().min(20)]);
        }
        let mut bad = store("");
        bad.write(PRIVATE, 0, &[0xff, b'\n']).unwrap();
        assert_eq!(View::open(&mut bad, "home/ann").map(|_| ()), Err(Status::BadRequest));
    }

    /// A store whose reads give a few bytes at a time, or fail.
    struct Trickle(RamStore, Option<Status>);
    impl Store for Trickle {
        fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
            if let Some(status) = self.1 {
                return Err(status);
            }
            let n = out.len().min(3);
            self.0.read(name, offset, &mut out[..n])
        }
        fn exact_names(&self) -> bool {
            true
        }
        fn list(&mut self, n: &str, from: usize, each: &mut dyn FnMut(&str, crate::protocol::Kind, u64) -> bool) -> Result<(), Status> { self.0.list(n, from, each) }
        fn stat(&mut self, n: &str) -> Result<(crate::protocol::Kind, u64), Status> { self.0.stat(n) }
        fn write(&mut self, n: &str, o: u64, d: &[u8]) -> Result<u64, Status> { self.0.write(n, o, d) }
        fn truncate(&mut self, n: &str, l: u64) -> Result<(), Status> { self.0.truncate(n, l) }
        fn remove(&mut self, n: &str) -> Result<(), Status> { self.0.remove(n) }
        fn rename(&mut self, f: &str, t: &str) -> Result<(), Status> { self.0.rename(f, t) }
        fn make_directory(&mut self, n: &str) -> Result<(), Status> { self.0.make_directory(n) }
        fn stamp(&mut self, n: &str) -> Result<u64, Status> { self.0.stamp(n) }
        fn touch(&mut self, n: &str) -> Result<(), Status> { self.0.touch(n) }
    }

    #[test]
    fn a_private_list_is_read_to_its_end_and_a_failed_read_hides_all_but_the_home() {
        let mut trickle = Trickle(store("etc/users\nvar/keys\n"), None);
        assert_eq!(View::open(&mut trickle, "home/ann").unwrap().private.as_ref().unwrap().len(), 3, "short reads, read on to the end");
        trickle.1 = Some(Status::DiskError);
        assert_eq!(View::open(&mut trickle, "home/ann").map(|_| ()), Err(Status::DiskError), "a new view: refused");
        let held = View::restore(&mut trickle, "home/ann").unwrap();
        for hidden in ["", "etc", "etc/users", "bin/ls", "home/bob"] {
            assert!(!held.visible(hidden) || hidden.is_empty(), "{hidden}");
        }
        assert!(held.visible("home/ann/x") && held.visible("home") && held.visible(""), "the way to the home, and the home");
        assert!(!held.visible("etc/users") && !held.visible("bin"));
    }

    #[test]
    fn a_store_that_folds_case_has_no_views() {
        struct Folds(RamStore);
        impl Store for Folds {
            fn read(&mut self, n: &str, o: u64, out: &mut [u8]) -> Result<usize, Status> { self.0.read(n, o, out) }
            fn list(&mut self, n: &str, from: usize, each: &mut dyn FnMut(&str, crate::protocol::Kind, u64) -> bool) -> Result<(), Status> { self.0.list(n, from, each) }
            fn stat(&mut self, n: &str) -> Result<(crate::protocol::Kind, u64), Status> { self.0.stat(n) }
            fn write(&mut self, n: &str, o: u64, d: &[u8]) -> Result<u64, Status> { self.0.write(n, o, d) }
            fn truncate(&mut self, n: &str, l: u64) -> Result<(), Status> { self.0.truncate(n, l) }
            fn remove(&mut self, n: &str) -> Result<(), Status> { self.0.remove(n) }
            fn rename(&mut self, f: &str, t: &str) -> Result<(), Status> { self.0.rename(f, t) }
            fn make_directory(&mut self, n: &str) -> Result<(), Status> { self.0.make_directory(n) }
        fn stamp(&mut self, n: &str) -> Result<u64, Status> { self.0.stamp(n) }
        fn touch(&mut self, n: &str) -> Result<(), Status> { self.0.touch(n) }
        }
        let mut folds = Folds(store(""));
        assert_eq!(View::open(&mut folds, "home/ann").map(|_| ()), Err(Status::NotSupported));
        assert_eq!(View::restore(&mut folds, "home/ann"), None);
    }
}
