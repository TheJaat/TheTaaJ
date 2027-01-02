//! A repository's index (J101): which packages there are, each one's
//! version, size and SHA-256, signed as packages are - so that a
//! package fetched from anywhere, a web server or a USB stick, is the
//! one the repository's key put in the index.
//!
//! ```text
//!   TheTaaJ repository 1          the first line: what it is
//!   repository NAME               the repository's name (as a package's)
//!   sequence N                    1 or more: each new index a larger one
//!   expires T                     seconds since 1970: no good after it
//!   package NAME X.Y.Z SIZE SHA256    for each package, in no order;
//!   needs NAME [X.Y.Z]                its header's needs, after it, as
//!                                     its header has them
//!   signature block               docs/signatures.md, context
//!                                 "TheTaaJ repository 1"
//! ```
//!
//! A package's file in the repository is `NAME-X.Y.Z.pkg`, next to the
//! index (`index`). Lines end with LF; nothing else is taken: no blank
//! lines, no line twice, no package twice, numbers in decimal without
//! leading zeros.
//!
//! What the index stops (TUF's threats, "The Update Framework" spec 1.0,
//! section 1.5.2):
//!
//!   - **arbitrary installation** and **mix-and-match**: every package's
//!     hash and size in one signed index, and the package's own
//!     signature checked as well when it is put in use;
//!   - **rollback**: `sequence` is kept, per repository name, and an
//!     index with a lower one is refused; one with the same number is
//!     taken only if it is the same index (its SHA-256 is kept too);
//!   - **indefinite freeze**: `expires`. A mirror that keeps sending the
//!     last index it had is refused once that time has passed;
//!   - **endless data**: an index at most INDEX_MAX bytes; a package no
//!     longer than its size in the index (the fetcher stops there);
//!   - **wrong software** and **extraneous dependencies**: the package's
//!     header must have the index's name, version and needs exactly;
//!   - **malicious mirrors**: a mirror can only withhold, which the
//!     expiry bounds; whatever it changes fails the signature or a hash.
//!
//! What it does not: **fast-forward** (an index signed with a huge
//! sequence by a stolen key stops updates until the number is reset by
//! hand), **key compromise** (one key, no thresholds or roles, no
//! rotation), **slow retrieval** (only the fetcher's timeouts).

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crypto::Suite;

use crate::signature::{self, Policy, PublicKey, Refused, Signer};
use crate::active::Active;
use crate::{valid_name, Header, Need, Version, NEEDS_MAX};

/// What an index's signature signs (docs/signatures.md).
pub const CONTEXT: &str = "TheTaaJ repository 1";
/// The index's first line.
pub const MAGIC: &str = "TheTaaJ repository 1";
/// The index's file name in a repository.
pub const INDEX: &str = "index";
/// The longest index taken, its signature block included.
pub const INDEX_MAX: usize = 1024 * 1024;
/// The most packages one index lists.
pub const PACKAGES_MAX: usize = 4096;

/// On the machine, from the disk's root: the last index taken, as it
/// came (signature block and all), checked again whenever it is used.
pub const KEPT: &str = "packages/index";
/// Where that index came from: one line, as `fetch::Source` reads it.
pub const SOURCE: &str = "packages/source";
/// What was seen of each repository: `SEEN/NAME`, a `Seen` (a file
/// per repository name, so that one repository's numbers never hold
/// another's back).
pub const SEEN: &str = "packages/seen";
/// The certificates an HTTPS repository's server may be under: each
/// file in it ending ".der" (as tlsget's anchor).
pub const ANCHORS: &str = "packages/anchors";

/// A package as the index lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub version: Version,
    pub size: u64,
    pub sha256: [u8; 32],
    pub needs: Vec<Need>,
}

impl Listed {
    /// Its file's name in the repository.
    pub fn file(&self) -> String {
        alloc::format!("{}-{}.pkg", self.name, self.version)
    }

    /// Whether `header` - a fetched package's, its signature checked - is
    /// the package this entry says: the same name, version and needs.
    pub fn matches(&self, header: &Header) -> Result<(), Mismatch> {
        if header.name != self.name || header.version != self.version {
            return Err(Mismatch::Package);
        }
        if header.needs != self.needs {
            return Err(Mismatch::Needs);
        }
        Ok(())
    }
}

/// How a package differs from its entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mismatch {
    /// Another name or version than the index's.
    Package,
    /// Other needs than the index's.
    Needs,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mismatch::Package => write!(f, "it is not the package the index lists under that name"),
            Mismatch::Needs => write!(f, "it needs other packages than the index says"),
        }
    }
}

/// An index, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    pub repository: String,
    pub sequence: u64,
    pub expires: u64,
    pub packages: Vec<Listed>,
}

/// Why an index is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Its signature (docs/signatures.md's refusals).
    Signature(Refused),
    /// Longer than INDEX_MAX, or more than PACKAGES_MAX packages.
    TooBig,
    /// Not this format: what is wrong (the first thing found).
    Format(&'static str),
    /// Older than one already seen from this repository.
    Replayed { seen: u64, sequence: u64 },
    /// The same sequence number as the one seen, but another index.
    Forked { sequence: u64 },
    /// Past its time.
    Expired { expires: u64, now: u64 },
    /// The machine does not know the time, so cannot tell.
    NoTime,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Signature(refused) => write!(f, "{}", crate::Error::Signature(*refused)),
            Refusal::TooBig => write!(f, "larger than an index may be"),
            Refusal::Format(what) => write!(f, "not an index: {what}"),
            Refusal::Replayed { seen, sequence } => write!(f, "an old index: sequence {sequence}, and {seen} has been seen"),
            Refusal::Forked { sequence } => write!(f, "another index with sequence {sequence}, which has been seen"),
            Refusal::Expired { expires, now } => write!(f, "expired: good until {expires}, and it is {now}"),
            Refusal::NoTime => write!(f, "the time is not known, so whether it has expired cannot be told"),
        }
    }
}

fn number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.len() <= 19 && text.bytes().all(|b| b.is_ascii_digit());
    if !digits || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    text.parse().ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

impl Index {
    /// Its text, as the index holds it before its signature.
    pub fn text(&self) -> String {
        let mut text = alloc::format!("{MAGIC}\nrepository {}\nsequence {}\nexpires {}\n", self.repository, self.sequence, self.expires);
        for listed in &self.packages {
            text.push_str(&alloc::format!("package {} {} {} {}\n", listed.name, listed.version, listed.size, hex(&listed.sha256)));
            for need in &listed.needs {
                match need.least {
                    Some(least) => text.push_str(&alloc::format!("needs {} {least}\n", need.name)),
                    None => text.push_str(&alloc::format!("needs {}\n", need.name)),
                }
            }
        }
        text
    }

    /// The index's text read: every line one this format has.
    pub fn parse(text: &str) -> Result<Index, Refusal> {
        let body = text.strip_suffix('\n').ok_or(Refusal::Format("its last line is not ended"))?;
        let mut lines = body.split('\n');
        if lines.next() != Some(MAGIC) {
            return Err(Refusal::Format("its first line is not \"TheTaaJ repository 1\""));
        }
        let mut field = |key: &str| -> Result<&str, Refusal> {
            let line = lines.next().ok_or(Refusal::Format("it ends before its repository, sequence and expires lines"))?;
            match line.split_once(' ') {
                Some((k, value)) if k == key => Ok(value),
                _ => Err(Refusal::Format("its repository, sequence and expires lines, in that order")),
            }
        };
        let repository = field("repository")?;
        if !valid_name(repository) {
            return Err(Refusal::Format("a repository name not allowed"));
        }
        let repository = String::from(repository);
        let sequence = number(field("sequence")?).filter(|&n| n > 0).ok_or(Refusal::Format("a sequence that is not a number from 1"))?;
        let expires = number(field("expires")?).ok_or(Refusal::Format("an expiry that is not a number"))?;
        let mut packages: Vec<Listed> = Vec::new();
        for line in lines {
            let words: Vec<&str> = line.split(' ').collect();
            match words[..] {
                ["package", name, version, size, sha256] => {
                    if !valid_name(name) || packages.iter().any(|listed| listed.name == name) {
                        return Err(Refusal::Format("a package's name not allowed, or twice"));
                    }
                    if packages.len() == PACKAGES_MAX {
                        return Err(Refusal::TooBig);
                    }
                    packages.push(Listed {
                        name: String::from(name),
                        version: Version::parse(version).ok_or(Refusal::Format("a package's version that is not X.Y.Z"))?,
                        size: number(size).ok_or(Refusal::Format("a package's size that is not a number"))?,
                        sha256: unhex(sha256).ok_or(Refusal::Format("a package's SHA-256 that is not 64 lower-case hex digits"))?,
                        needs: Vec::new(),
                    });
                }
                ["needs", needed] | ["needs", needed, _] => {
                    let least = match words.get(2) {
                        Some(least) => Some(Version::parse(least).ok_or(Refusal::Format("a need's version that is not X.Y.Z"))?),
                        None => None,
                    };
                    let listed = packages.last_mut().ok_or(Refusal::Format("a needs line before any package"))?;
                    if !valid_name(needed) || needed == listed.name || listed.needs.iter().any(|need| need.name == needed) {
                        return Err(Refusal::Format("a need's name not allowed, or twice"));
                    }
                    if listed.needs.len() == NEEDS_MAX {
                        return Err(Refusal::TooBig);
                    }
                    listed.needs.push(Need { name: String::from(needed), least });
                }
                _ => return Err(Refusal::Format("a line this format does not have")),
            }
        }
        Ok(Index { repository, sequence, expires, packages })
    }

    /// The package of this name, if the index lists it.
    pub fn find(&self, name: &str) -> Option<&Listed> {
        self.packages.iter().find(|listed| listed.name == name)
    }

    /// Whether this index may be used now: `seen`, the last index taken
    /// from this repository (its sequence and SHA-256), if any; `digest`,
    /// this index's SHA-256; `now`, seconds since 1970, 0 if not known.
    pub fn fresh(&self, seen: Option<Seen>, digest: &[u8; 32], now: u64) -> Result<(), Refusal> {
        if let Some(seen) = seen {
            if self.sequence < seen.sequence {
                return Err(Refusal::Replayed { seen: seen.sequence, sequence: self.sequence });
            }
            if self.sequence == seen.sequence && *digest != seen.digest {
                return Err(Refusal::Forked { sequence: self.sequence });
            }
        }
        if now == 0 {
            return Err(Refusal::NoTime);
        }
        if now >= self.expires {
            return Err(Refusal::Expired { expires: self.expires, now });
        }
        Ok(())
    }
}

/// The index in `bytes` - its text and signature block - checked: the
/// signature first, by a key trusted, then the text. Not whether it is
/// fresh: that is `Index::fresh`, given what was seen before.
pub fn open<S: Suite>(bytes: &[u8], trusted: &[PublicKey], policy: Policy) -> Result<Index, Refusal> {
    open_signed::<S>(bytes, trusted, policy).map(|(index, _)| index)
}

/// `open`, and the key that checked it: whatever else is signed for
/// this repository - its `details` (appstore-1) - must be signed by the
/// same key.
pub fn open_signed<S: Suite>(bytes: &[u8], trusted: &[PublicKey], policy: Policy) -> Result<(Index, PublicKey), Refusal> {
    if bytes.len() > INDEX_MAX {
        return Err(Refusal::TooBig);
    }
    let (text, signer) = signature::verify::<S>(CONTEXT, bytes, trusted, policy).map_err(Refusal::Signature)?;
    let text = core::str::from_utf8(text).map_err(|_| Refusal::Format("not text"))?;
    Ok((Index::parse(text)?, signer))
}

/// The packages in use that `index` has a newer version of, by name:
/// what `pkg update` fetches, and what the Software window's Updates
/// list shows (appstore-1) - one rule for both.
pub fn newer(index: &Index, list: &Active) -> Vec<String> {
    list.packages.iter().filter(|(name, version)| index.find(name).is_some_and(|listed| listed.version > *version)).map(|(name, _)| name.clone()).collect()
}

/// `names` and what they need that is not in use (or not new enough),
/// as `index` lists them: what `pkg fetch` and `pkg update` fetch (moved
/// from pkg.rs for the Software window, which shows them first). A need
/// the index does not have, or has too old, is left for `pkg add`'s own
/// check to refuse, with its reason.
pub fn with_needs(index: &Index, list: &Active, names: &[String]) -> Result<Vec<Listed>, String> {
    let mut wanted: Vec<Listed> = Vec::new();
    let mut queue: Vec<String> = names.to_vec();
    while let Some(name) = queue.pop() {
        if wanted.iter().any(|listed| listed.name == name) {
            continue;
        }
        let listed = index.find(&name).ok_or_else(|| alloc::format!("{name} is not in {}'s index", index.repository))?;
        for need in &listed.needs {
            let enough = |version: Version| need.least.is_none_or(|least| version >= least);
            if list.version(&need.name).is_some_and(enough) {
                continue;
            }
            if index.find(&need.name).is_some_and(|there| enough(there.version)) {
                queue.push(need.name.clone());
            }
        }
        wanted.push(listed.clone());
    }
    Ok(wanted)
}

/// The index's bytes: its text, signed with `key`.
pub fn build<S: Suite>(index: &Index, key: &Signer, random: &[u8; 32]) -> Vec<u8> {
    let mut bytes = index.text().into_bytes();
    let block = signature::sign::<S>(CONTEXT, &bytes, key, random);
    bytes.extend_from_slice(&block);
    bytes
}

/// What a machine keeps of the last index it took from a repository:
/// its sequence and its SHA-256 (`/packages/seen/NAME`: one line,
/// "SEQUENCE SHA256").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub sequence: u64,
    pub digest: [u8; 32],
}

impl Seen {
    pub fn text(&self) -> String {
        alloc::format!("{} {}\n", self.sequence, hex(&self.digest))
    }

    pub fn parse(text: &str) -> Option<Seen> {
        let (sequence, digest) = text.strip_suffix('\n')?.split_once(' ')?;
        Some(Seen { sequence: number(sequence)?, digest: unhex(digest)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crypto::Ours;

    fn key() -> Signer {
        Signer::from_seed::<Ours>(&[7; 64]).unwrap()
    }

    fn index() -> Index {
        Index {
            repository: String::from("test"),
            sequence: 5,
            expires: 2_000_000_000,
            packages: alloc::vec![
                Listed { name: String::from("base"), version: Version { major: 1, minor: 0, patch: 0 }, size: 123, sha256: [0xab; 32], needs: Vec::new() },
                Listed {
                    name: String::from("hello"),
                    version: Version { major: 2, minor: 1, patch: 0 },
                    size: 4567,
                    sha256: [0x01; 32],
                    needs: alloc::vec![Need { name: String::from("base"), least: Some(Version { major: 1, minor: 0, patch: 0 }) }, Need { name: String::from("libc"), least: None }],
                },
            ],
        }
    }

    #[test]
    fn round_trip() {
        let bytes = build::<Ours>(&index(), &key(), &[0; 32]);
        let trusted = [key().public::<Ours>()];
        assert_eq!(open::<Ours>(&bytes, &trusted, Policy::RequireHybrid), Ok(index()));
        assert_eq!(index().find("hello").unwrap().file(), "hello-2.1.0.pkg");
        assert!(index().text().contains("package hello 2.1.0 4567 0101"));
        assert!(index().text().contains("needs base 1.0.0\nneeds libc\n"));
    }

    #[test]
    fn signatures() {
        let bytes = build::<Ours>(&index(), &key(), &[0; 32]);
        let other = Signer::from_seed::<Ours>(&[8; 64]).unwrap().public::<Ours>();
        assert_eq!(open::<Ours>(&bytes, &[other], Policy::AcceptClassic), Err(Refusal::Signature(Refused::UntrustedKey)));
        // A byte of the text changed, anywhere.
        let trusted = [key().public::<Ours>()];
        let text = index().text().len();
        for at in 0..text {
            let mut changed = bytes.clone();
            changed[at] ^= 0x20;
            assert_eq!(open::<Ours>(&changed, &trusted, Policy::AcceptClassic), Err(Refusal::Signature(Refused::Forged)), "byte {at}");
        }
        // Cut short: the block's end is gone.
        for cut in [0, 1, text, bytes.len() - 1] {
            assert!(matches!(open::<Ours>(&bytes[..cut], &trusted, Policy::AcceptClassic), Err(Refusal::Signature(_))), "cut at {cut}");
        }
        // A package's signature is no index's: the same text signed in
        // the package context.
        let mut as_package = index().text().into_bytes();
        let block = signature::sign::<Ours>(crate::CONTEXT, &as_package, &key(), &[0; 32]);
        as_package.extend_from_slice(&block);
        assert_eq!(open::<Ours>(&as_package, &trusted, Policy::AcceptClassic), Err(Refusal::Signature(Refused::Forged)));
        // Ed25519 alone under the hybrid policy.
        let classic = Signer::from_seed::<Ours>(&[9; 32]).unwrap();
        let bytes = build::<Ours>(&index(), &classic, &[0; 32]);
        assert_eq!(open::<Ours>(&bytes, &[classic.public::<Ours>()], Policy::RequireHybrid), Err(Refusal::Signature(Refused::ClassicOnly)));
        assert!(open::<Ours>(&bytes, &[classic.public::<Ours>()], Policy::AcceptClassic).is_ok());
        assert_eq!(open::<Ours>(&alloc::vec![0; INDEX_MAX + 1], &trusted, Policy::AcceptClassic), Err(Refusal::TooBig));
    }

    #[test]
    fn replay_fork_and_expiry() {
        let i = index();
        let digest = [3; 32];
        let now = 1_900_000_000;
        assert_eq!(i.fresh(None, &digest, now), Ok(()));
        assert_eq!(i.fresh(Some(Seen { sequence: 4, digest: [9; 32] }), &digest, now), Ok(()));
        assert_eq!(i.fresh(Some(Seen { sequence: 5, digest }), &digest, now), Ok(()), "the same index again");
        assert_eq!(i.fresh(Some(Seen { sequence: 5, digest: [9; 32] }), &digest, now), Err(Refusal::Forked { sequence: 5 }));
        assert_eq!(i.fresh(Some(Seen { sequence: 6, digest }), &digest, now), Err(Refusal::Replayed { seen: 6, sequence: 5 }));
        assert_eq!(i.fresh(None, &digest, 2_000_000_000), Err(Refusal::Expired { expires: 2_000_000_000, now: 2_000_000_000 }));
        assert_eq!(i.fresh(None, &digest, 0), Err(Refusal::NoTime));
        let seen = Seen { sequence: 12, digest: [0xcd; 32] };
        assert_eq!(Seen::parse(&seen.text()), Some(seen));
        assert_eq!(Seen::parse("012 cd\n"), None);
    }

    #[test]
    fn strict_text() {
        let good = index().text();
        assert_eq!(Index::parse(&good), Ok(index()));
        let bad = [
            good.replace("TheTaaJ repository 1", "TheTaaJ repository 2"),
            good.replace("sequence 5", "sequence 05"),
            good.replace("sequence 5", "sequence 0"),
            good.replace("expires ", "expires -"),
            good.replace("repository test", "repository Test"),
            good.replace("2.1.0 4567", "2.1 4567"),
            good.replace(" 4567 ", " 45x7 "),
            good.replace("0101", "0G01"),
            good.replace("0101", "0A01"),
            good.replace("package base", "package hello"),
            good.replace("needs libc", "needs base"),
            good.replace("needs libc", "needs hello"),
            good.replace("needs libc\n", "needs libc\n\n"),
            good.replace("needs libc\n", "needs libc\nsummary hi\n"),
            good.replace("sequence 5\nexpires 2000000000\n", "expires 2000000000\nsequence 5\n"),
            good.trim_end().to_string(),
        ];
        for (n, text) in bad.iter().enumerate() {
            assert!(Index::parse(text).is_err(), "case {n}: {text}");
        }
        // Needs before any package.
        let early = good.replace("expires 2000000000\n", "expires 2000000000\nneeds base\n");
        assert_eq!(Index::parse(&early), Err(Refusal::Format("a needs line before any package")));
    }

    #[test]
    fn limits() {
        let head = "TheTaaJ repository 1\nrepository test\nsequence 1\nexpires 2000000000\n";
        let digest = "00".repeat(32);
        let package = |n: usize| alloc::format!("package p{n} 1.0.0 1 {digest}\n");
        let most: String = (0..PACKAGES_MAX).map(package).collect();
        assert_eq!(Index::parse(&alloc::format!("{head}{most}")).map(|index| index.packages.len()), Ok(PACKAGES_MAX));
        assert_eq!(Index::parse(&alloc::format!("{head}{most}{}", package(PACKAGES_MAX))), Err(Refusal::TooBig));
        let needs: String = (0..NEEDS_MAX).map(|n| alloc::format!("needs n{n}\n")).collect();
        assert_eq!(Index::parse(&alloc::format!("{head}{}{needs}", package(0))).map(|index| index.packages[0].needs.len()), Ok(NEEDS_MAX));
        assert_eq!(Index::parse(&alloc::format!("{head}{}{needs}needs extra\n", package(0))), Err(Refusal::TooBig));
    }

    #[test]
    fn messages() {
        use alloc::string::ToString;
        let said = [
            (Refusal::TooBig.to_string(), "larger than an index may be"),
            (Refusal::Format("x").to_string(), "not an index: x"),
            (Refusal::Replayed { seen: 2, sequence: 1 }.to_string(), "an old index: sequence 1, and 2 has been seen"),
            (Refusal::Forked { sequence: 2 }.to_string(), "another index with sequence 2, which has been seen"),
            (Refusal::Expired { expires: 5, now: 6 }.to_string(), "expired: good until 5, and it is 6"),
            (Refusal::NoTime.to_string(), "the time is not known, so whether it has expired cannot be told"),
            (Refusal::Signature(Refused::UntrustedKey).to_string(), "signed by a key not trusted"),
            (Mismatch::Package.to_string(), "it is not the package the index lists under that name"),
            (Mismatch::Needs.to_string(), "it needs other packages than the index says"),
        ];
        for (got, want) in said {
            assert_eq!(got, want);
        }
    }


    #[test]
    fn newer_and_what_comes_with_it() {
        let v = |major, minor, patch| Version { major, minor, patch };
        let i = index();
        let signed = build::<Ours>(&i, &key(), &[0; 32]);
        let (opened, signer) = open_signed::<Ours>(&signed, &[key().public::<Ours>()], Policy::RequireHybrid).unwrap();
        assert_eq!((opened, signer.id::<Ours>()), (index(), key().public::<Ours>().id::<Ours>()));
        let list = |pairs: &[(&str, Version)]| Active { packages: pairs.iter().map(|(n, v)| (String::from(*n), *v)).collect() };
        // hello 2.0.0 listed; 1.0.0 in use: newer. base 1.0.0 the same: not.
        assert_eq!(newer(&i, &list(&[("base", v(1, 0, 0)), ("hello", v(1, 0, 0)), ("other", v(9, 0, 0))])), alloc::vec![String::from("hello")]);
        assert_eq!(newer(&i, &list(&[("hello", v(3, 0, 0))])), Vec::<String>::new());
        // hello needs base 1.0.0 (listed) and libc (not listed: left to add).
        let names = |wanted: Vec<Listed>| wanted.into_iter().map(|l| l.name).collect::<Vec<_>>();
        assert_eq!(with_needs(&i, &list(&[]), &[String::from("hello")]).map(names), Ok(alloc::vec![String::from("hello"), String::from("base")]));
        assert_eq!(with_needs(&i, &list(&[("base", v(1, 0, 0))]), &[String::from("hello")]).map(names), Ok(alloc::vec![String::from("hello")]));
        assert_eq!(with_needs(&i, &list(&[("base", v(0, 9, 0))]), &[String::from("hello")]).map(names), Ok(alloc::vec![String::from("hello"), String::from("base")]), "too old in use");
        assert_eq!(with_needs(&i, &list(&[]), &[String::from("nope")]), Err(String::from("nope is not in test's index")));
    }
    #[test]
    fn a_package_against_its_entry() {
        let i = index();
        let hello = i.find("hello").unwrap();
        let mut header = Header { name: String::from("hello"), version: hello.version, summary: String::from("hi"), needs: hello.needs.clone() };
        assert_eq!(hello.matches(&header), Ok(()));
        header.version.patch += 1;
        assert_eq!(hello.matches(&header), Err(Mismatch::Package));
        header.version.patch -= 1;
        header.needs.pop();
        assert_eq!(hello.matches(&header), Err(Mismatch::Needs));
        header.name = String::from("base");
        assert_eq!(hello.matches(&header), Err(Mismatch::Package));
    }
}
