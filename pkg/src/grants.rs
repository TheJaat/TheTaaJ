//! What a package's programs may use, in words a person reads before
//! installing it (appstore-1, docs/design/software-window.md).
//!
//! A package's programs are given its manifest's names, each checked
//! against [`crate::packaged::ALLOWED`] ([`crate::packaged::uses`]); a
//! manifest asking for any other name gives them none at all. What a
//! name *means* is the registry's side of a `uses` line: `uses files
//! from files.look` is the files, to read only. So what is said is
//! [`given`]'s list - the registry's names, each once, sorted - and
//! each has its words in [`WORDS`]. Every name ALLOWED has words there
//! (a const assertion below, and a test): a name added to ALLOWED
//! without them stops the build.

use alloc::string::String;
use alloc::vec::Vec;

use crate::packaged::ALLOWED;

/// Each name a package's program may be given, and what it means to
/// the person installing it - in ALLOWED's order.
pub const WORDS: [(&str, &str); 12] = [
    ("audio", "Can play sound and record from a microphone"),
    ("dev", "Can use devices attached to the computer"),
    // ddk-1's "drivers": a package's client opens a packaged driver by
    // name, and does nothing else with it (its administration is
    // drivers.admin, never a package's). Words added when mak-hand-1
    // put ddk-1 and appstore-1 together.
    ("drivers", "Can use device drivers installed from packages"),
    ("files", "Can read and change your files - every file on this computer when an administrator runs it"),
    ("files.look", "Can read your files - every file on this computer when an administrator runs it"),
    ("init", "Can start other programs - any program on this computer, with an administrator's rights when an administrator runs it"),
    ("net", "Can use the network and the internet"),
    ("packages", "Can read the files of installed programs"),
    ("proc", "Can see the running programs and their use of the computer"),
    ("tmp", "Can keep temporary files - everyone's when an administrator runs it"),
    ("tmp.look", "Can read temporary files - everyone's when an administrator runs it"),
    ("windows", "Can open windows"),
];

// Every name ALLOWED has, in its order, and no other: checked as the
// crate is built, so a name ALLOWED gains without words stops it.
const _: () = {
    assert!(WORDS.len() == ALLOWED.len(), "every name ALLOWED needs its words in grants::WORDS");
    let mut i = 0;
    while i < WORDS.len() {
        assert!(same(WORDS[i].0, ALLOWED[i]), "grants::WORDS must be in ALLOWED's order, one for each");
        i += 1;
    }
};

/// Whether two names are the same - a const fn, for the assertion.
const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// What is said of a package that asks for nothing.
pub const NOTHING: &str = "Asks for nothing: it runs with no access to your files, the network or windows";
/// What is said of a package whose manifest asks for a name no
/// package's program may have: its programs are given nothing.
pub const REFUSED: &str = "Asks for something no program from a package may have, so it will run with nothing";

/// The words for `name`, a name ALLOWED; None for any other.
pub fn words(name: &str) -> Option<&'static str> {
    WORDS.iter().find(|(known, _)| *known == name).map(|(_, said)| *said)
}

/// The names a manifest's `uses` lines (as `servicefile::manifest`
/// reads them: each the program's name, then the registry's) give a
/// package's programs: the registry's side of each, sorted, each once -
/// or none if [`crate::packaged::uses`] refuses the manifest (then the
/// starters give none: `taaj::signed::package_names`). The second half
/// of the answer says whether it was refused.
pub fn given(uses: &[(&str, &str)]) -> (Vec<&'static str>, bool) {
    match crate::packaged::uses(uses) {
        Ok(checked) => {
            let mut names: Vec<&'static str> = checked.into_iter().map(|(_, from)| from).collect();
            names.sort_unstable();
            names.dedup();
            (names, false)
        }
        Err(_) => (Vec::new(), true),
    }
}

/// The lines a page shows for `names` (each ALLOWED, as [`given`] gives
/// them): one a name, or [`NOTHING`]; [`REFUSED`] if `refused`.
pub fn lines(names: &[&str], refused: bool) -> Vec<&'static str> {
    if refused {
        return alloc::vec![REFUSED];
    }
    if names.is_empty() {
        return alloc::vec![NOTHING];
    }
    names.iter().filter_map(|name| words(name)).collect()
}


/// `bytes` as lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_allowed_name_has_words_and_no_other() {
        for name in ALLOWED {
            let said = words(name).unwrap_or_else(|| panic!("{name} has no words"));
            assert!(said.starts_with("Can "), "{name}: {said}");
        }
        assert_eq!(WORDS.len(), ALLOWED.len());
        for name in ["mnt", "net.admin", "software.admin", "keyring.admin", "settings", "", "files.unlock"] {
            assert_eq!(words(name), None, "{name}");
        }
        // No two names say the same.
        for (i, (_, a)) in WORDS.iter().enumerate() {
            assert!(WORDS[i + 1..].iter().all(|(_, b)| a != b));
        }
    }

    #[test]
    fn given_is_the_registry_side_sorted() {
        assert_eq!(given(&[]), (Vec::new(), false));
        assert_eq!(given(&[("windows", "windows"), ("files", "files.look")]), (alloc::vec!["files.look", "windows"], false));
        assert_eq!(given(&[("net", "net"), ("audio", "audio")]), (alloc::vec!["audio", "net"], false));
        // Two names meaning one: said once.
        assert_eq!(given(&[("files", "files.look"), ("files.look", "files.look")]), (alloc::vec!["files.look"], false));
        // One name outside ALLOWED refuses the whole manifest: nothing.
        assert_eq!(given(&[("windows", "windows"), ("mnt", "mnt")]), (Vec::new(), true));
        assert_eq!(given(&[("files", "mnt")]), (Vec::new(), true));
    }

    #[test]
    fn lines_say_nothing_refused_or_each() {
        assert_eq!(lines(&[], false), alloc::vec![NOTHING]);
        assert_eq!(lines(&[], true), alloc::vec![REFUSED]);
        assert_eq!(lines(&["net", "windows"], false), alloc::vec!["Can use the network and the internet", "Can open windows"]);
        assert_eq!(lines(&["net"], true), alloc::vec![REFUSED]);
    }
}
