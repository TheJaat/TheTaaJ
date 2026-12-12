//! Which packages are in use (J99): the list packagefs shows, kept on
//! the disk beside the packages themselves.
//!
//! ```text
//!   packages/                    on the disk, at its root
//!     active                     "NAME X.Y.Z" a line, in name order
//!     NAME-X.Y.Z.pkg             each package, whole, as it was signed
//!     trusted/NAME.pub           the keys a package may be signed by
//! ```
//!
//! A package is in use when `active` names it; one on the disk that it
//! does not name is not shown. So every change to what is in use -
//! one package added, one taken away, a whole set updated - is one new
//! list put in the old one's place (a RENAME over it, one step): a
//! crash leaves the old list or the new one, never half of either. The
//! packages a new list names are put on the disk before it; those only
//! the old one named are removed after - unless an update keeps the old
//! set until it is confirmed (J102, pkg::switch).
//!
//! Nothing a package has can be put here: `valid_path` keeps
//! `packages` for this, as it keeps `var/packages`.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{valid_name, Header, Version};

/// The directory, from the disk's root.
pub const DIRECTORY: &str = "packages";
/// The list, and the name a new one is written under before it takes
/// the list's place.
pub const LIST: &str = "packages/active";
pub const LIST_NEW: &str = "packages/active.new";
/// The keys trusted: each a public key (docs/signatures.md) - Ed25519's
/// 32 bytes, or a hybrid key's 1984 - any name ending ".pub".
pub const TRUSTED: &str = "packages/trusted";
/// Which signatures are taken (pkgsig-pq-1): a file holding "hybrid"
/// takes only hybrid ones; "classic", or no file, takes Ed25519 alone
/// too (from keys trusted as Ed25519 alone). Anything else takes only
/// hybrid: a policy not understood is not loosened.
pub const POLICY: &str = "packages/policy";

/// The policy a POLICY file's `text` says.
pub fn policy(text: Option<&[u8]>) -> crate::Policy {
    match text.map(|text| text.trim_ascii()) {
        None | Some(b"classic") => crate::Policy::AcceptClassic,
        Some(_) => crate::Policy::RequireHybrid,
    }
}
/// The most packages in use at once.
pub const IN_USE_MAX: usize = 1024;

/// The file a package is kept in, from the disk's root.
pub fn file(name: &str, version: Version) -> String {
    alloc::format!("{DIRECTORY}/{name}-{version}.pkg")
}

/// A list's line that is not right: its number, from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadLine(pub usize);

/// The packages in use: each name once, in name order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Active {
    pub packages: Vec<(String, Version)>,
}

impl Active {
    /// A list read. Strict: a line that is not "NAME X.Y.Z", a name
    /// twice, more than IN_USE_MAX - the whole list refused, since half
    /// of a set is not what anyone chose.
    pub fn parse(text: &str) -> Result<Active, BadLine> {
        let mut packages: Vec<(String, Version)> = Vec::new();
        for (at, line) in text.lines().enumerate() {
            let bad = BadLine(at + 1);
            let (name, version) = line.split_once(' ').ok_or(bad)?;
            let version = Version::parse(version).ok_or(bad)?;
            if !valid_name(name) || packages.iter().any(|(there, _)| there == name) || packages.len() == IN_USE_MAX {
                return Err(bad);
            }
            packages.push((String::from(name), version));
        }
        packages.sort();
        Ok(Active { packages })
    }

    /// Its text: what `parse` reads back.
    pub fn text(&self) -> String {
        self.packages.iter().map(|(name, version)| alloc::format!("{name} {version}\n")).collect()
    }

    /// The version in use of `name`, if it is.
    pub fn version(&self, name: &str) -> Option<Version> {
        self.packages.iter().find(|(there, _)| there == name).map(|&(_, version)| version)
    }

    /// The list with `name` at `version`: added, or in place of the
    /// version there. Returns the version it replaced.
    pub fn with(&mut self, name: &str, version: Version) -> Option<Version> {
        match self.packages.iter_mut().find(|(there, _)| there == name) {
            Some((_, there)) => Some(core::mem::replace(there, version)),
            None => {
                self.packages.push((String::from(name), version));
                self.packages.sort();
                None
            }
        }
    }

    /// The list without `name`. Returns the version that was in use.
    pub fn without(&mut self, name: &str) -> Option<Version> {
        let at = self.packages.iter().position(|(there, _)| there == name)?;
        Some(self.packages.remove(at).1)
    }
}

/// What a package needs that a set does not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unmet {
    /// The package that needs it.
    pub package: String,
    /// What it needs, and the least version (if it says one).
    pub needs: String,
    pub least: Option<Version>,
    /// The version the set has of it, if any: too old.
    pub have: Option<Version>,
}

/// Whether every package of `headers` has what it needs among them:
/// the first need that is not met, if one is not.
pub fn unmet(headers: &[&Header]) -> Option<Unmet> {
    for header in headers {
        for need in &header.needs {
            let have = headers.iter().find(|other| other.name == need.name).map(|other| other.version);
            let met = match (have, need.least) {
                (Some(have), Some(least)) => have >= least,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if !met {
                return Some(Unmet { package: header.name.clone(), needs: need.name.clone(), least: need.least, have });
            }
        }
    }
    None
}

/// Of `headers`, those that can be in use together: any whose needs are
/// not met by the others left out - and then any that needed those, and
/// so on. Returns which are kept (by position) and what each left out
/// lacked, in the order they were left out.
pub fn usable(headers: &[&Header]) -> (Vec<usize>, Vec<Unmet>) {
    let mut kept: Vec<usize> = (0..headers.len()).collect();
    let mut left_out = Vec::new();
    loop {
        let set: Vec<&Header> = kept.iter().map(|&at| headers[at]).collect();
        let Some(why) = unmet(&set) else { return (kept, left_out) };
        kept.retain(|&at| headers[at].name != why.package);
        left_out.push(why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Need;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn header(name: &str, version: &str, needs: &[(&str, Option<&str>)]) -> Header {
        Header {
            name: String::from(name),
            version: v(version),
            summary: String::new(),
            needs: needs.iter().map(|&(name, least)| Need { name: String::from(name), least: least.map(v) }).collect(),
        }
    }

    #[test]
    fn a_list_read_and_written() {
        let active = Active::parse("ls 1.0.0\nlibc 0.2.1\n").unwrap();
        assert_eq!(active.packages, [(String::from("libc"), v("0.2.1")), (String::from("ls"), v("1.0.0"))]);
        assert_eq!(active.text(), "libc 0.2.1\nls 1.0.0\n");
        assert_eq!(Active::parse(&active.text()).unwrap(), active);
        assert_eq!(Active::parse("").unwrap(), Active::default());
        assert_eq!(active.version("ls"), Some(v("1.0.0")));
        assert_eq!(active.version("cat"), None);
        assert_eq!(file("ls", v("1.0.0")), "packages/ls-1.0.0.pkg");
    }

    #[test]
    fn a_wrong_line_refuses_the_list() {
        for (text, line) in [
            ("ls\n", 1),
            ("ls 1.0\n", 1),
            ("ls 1.0.0\nLs 1.0.0\n", 2),
            ("ls 1.0.0\nls 2.0.0\n", 2),
            ("ls  1.0.0\n", 1),
            ("ls 1.0.0 extra\n", 1),
            ("../x 1.0.0\n", 1),
        ] {
            assert_eq!(Active::parse(text), Err(BadLine(line)), "{text:?}");
        }
        let many: String = (0..=IN_USE_MAX).map(|n| alloc::format!("p{n} 1.0.0\n")).collect();
        assert_eq!(Active::parse(&many), Err(BadLine(IN_USE_MAX + 1)));
    }

    #[test]
    fn added_replaced_and_taken_away() {
        let mut active = Active::default();
        assert_eq!(active.with("ls", v("1.0.0")), None);
        assert_eq!(active.with("cat", v("1.0.0")), None);
        assert_eq!(active.with("ls", v("1.1.0")), Some(v("1.0.0")));
        assert_eq!(active.text(), "cat 1.0.0\nls 1.1.0\n");
        assert_eq!(active.without("cat"), Some(v("1.0.0")));
        assert_eq!(active.without("cat"), None);
        assert_eq!(active.text(), "ls 1.1.0\n");
    }

    #[test]
    fn needs_met_and_not() {
        let libc = header("libc", "0.2.0", &[]);
        let ls = header("ls", "1.0.0", &[("libc", Some("0.1.0"))]);
        let new_ls = header("ls", "2.0.0", &[("libc", Some("0.3.0"))]);
        let any = header("any", "1.0.0", &[("libc", None)]);
        assert_eq!(unmet(&[&libc, &ls, &any]), None);
        let why = unmet(&[&libc, &new_ls]).unwrap();
        assert_eq!((why.package.as_str(), why.needs.as_str(), why.least, why.have), ("ls", "libc", Some(v("0.3.0")), Some(v("0.2.0"))));
        let why = unmet(&[&ls]).unwrap();
        assert_eq!(why.have, None);
    }

    #[test]
    fn what_cannot_be_used_is_left_out_and_what_needed_it() {
        let libc = header("libc", "0.2.0", &[]);
        let make = header("make", "1.0.0", &[("sh", None)]);
        let sh = header("sh", "1.0.0", &[("libc", Some("0.5.0"))]);
        let ls = header("ls", "1.0.0", &[("libc", None)]);
        let (kept, left_out) = usable(&[&libc, &make, &sh, &ls]);
        // sh needs a newer libc; make needs sh. libc and ls stay.
        assert_eq!(kept, [0, 3]);
        let out: Vec<&str> = left_out.iter().map(|why| why.package.as_str()).collect();
        assert_eq!(out, ["sh", "make"]);
    }
}
