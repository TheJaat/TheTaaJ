//! A package (J98): a program's files, its manifest (K105's text: what
//! the program is given), its name and version, what other packages it
//! needs, and a signature over all of it.
//!
//! ```text
//!   "TAAJPKG1"                  8 bytes: what it is, and the format's version
//!   header length, header       u32 LE, then UTF-8 lines "key value":
//!                                 package NAME       once
//!                                 version X.Y.Z      once
//!                                 summary TEXT       at most once
//!                                 needs NAME [X.Y.Z] for each package needed
//!                                                    (and the least version)
//!   manifest length, manifest   u32 LE, then the manifest's text (may be empty)
//!   file count                  u32 LE
//!   each file                   kind (1: file, 2: directory, 3: symbolic link),
//!                               mode (u16 LE, 0o7777 at most), path (u16 LE
//!                               length, then UTF-8), size (u64 LE), SHA-256 of
//!                               its bytes (32; zeros for a directory)
//!   the bytes                   each file's, and each link's target, in order
//!   signature block             docs/signatures.md: "TheTaaJ package 1";
//!                               version 1 (Ed25519) or 2 (Ed25519 and
//!                               ML-DSA-65, pkgsig-pq-1)
//! ```
//!
//! Reading is strict: the signature is checked first, by a key the
//! reader trusts, and only signed bytes are read; then every length
//! against what is there, every path (relative; no "." or ".."; no
//! name longer than TaajFS's; nothing twice; nothing inside a file or a
//! link the package also has), every file's hash. Anything else -
//! unknown lines, bytes left over - is refused, not passed over.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod active;
pub mod catalog;
pub mod details;
pub mod developer;
pub mod fetch;
pub mod grants;
pub mod packaged;
pub mod programs;
pub mod publishers;
pub mod repo;
pub mod record;
pub mod release;
pub mod switch;
pub mod verified;
pub mod system;
pub mod signature;
pub mod stream;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crypto::Suite;

pub use signature::{Policy, PublicKey, Signer};

pub const MAGIC: [u8; 8] = *b"TAAJPKG1";
/// What a package's signature signs (docs/signatures.md).
pub const CONTEXT: &str = "TheTaaJ package 1";

pub const HEADER_MAX: usize = 4096;
pub const MANIFEST_MAX: usize = 16 * 1024;
pub const FILES_MAX: usize = 4096;
pub const NEEDS_MAX: usize = 64;
pub const PATH_MAX: usize = 255;
/// TaajFS's longest name (taajfs::format::LONG_NAME_MAX, 255 since
/// version 17), and the file protocol's (COMPONENT_MAX, since its version
/// 2 - J118).
pub const COMPONENT_MAX: usize = 255;
pub const NAME_MAX: usize = 32;
pub const SUMMARY_MAX: usize = 200;
/// Where an installer keeps what each package put on a disk. No package
/// may have anything there, nor a "var" that is not a directory: one
/// could otherwise write a record that says it owns another's files.
pub const RECORDS: &str = "var/packages";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The signature: none, not known, a key not trusted, or forged.
    Signature(signature::Refused),
    /// Not a package of this format.
    NotAPackage,
    /// Shorter than it says, or bytes left over.
    Truncated,
    /// More than this format allows: header, manifest, files, needs.
    TooBig,
    /// A header line wrong, missing or twice: which.
    Header(&'static str),
    /// A manifest that is not text.
    Manifest,
    /// A file's kind, mode or path not allowed.
    Entry,
    /// Two entries with one path, or an entry inside a file or a link.
    Clash,
    /// A file's bytes are not what its hash says.
    Hash,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Signature(signature::Refused::Unsigned) => write!(f, "not signed"),
            Error::Signature(signature::Refused::Unknown) => write!(f, "signed in a way not known here"),
            Error::Signature(signature::Refused::UntrustedKey) => write!(f, "signed by a key not trusted"),
            Error::Signature(signature::Refused::Forged) => write!(f, "its signature does not check: changed, or forged"),
            Error::Signature(signature::Refused::ClassicOnly) => write!(f, "signed with Ed25519 alone, and hybrid signatures are required"),
            Error::Signature(signature::Refused::Downgraded) => write!(f, "signed with Ed25519 alone by a key trusted only as hybrid"),
            Error::NotAPackage => write!(f, "not a package"),
            Error::Truncated => write!(f, "not whole, or with bytes left over"),
            Error::TooBig => write!(f, "bigger than a package may be"),
            Error::Header(what) => write!(f, "its header: {what}"),
            Error::Manifest => write!(f, "its manifest is not text"),
            Error::Entry => write!(f, "a file's kind, mode or path not allowed"),
            Error::Clash => write!(f, "two files at one path, or one inside a file"),
            Error::Hash => write!(f, "a file's bytes are not what its hash says"),
        }
    }
}

/// A version: three numbers, compared in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    /// "X.Y.Z": decimal, no sign, no leading zeros, each below 10^9.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.');
        let mut number = || -> Option<u32> {
            let part = parts.next()?;
            let digits_only = !part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit());
            if !digits_only || (part.len() > 1 && part.starts_with('0')) {
                return None;
            }
            part.parse().ok()
        };
        let version = Version { major: number()?, minor: number()?, patch: number()? };
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// A package needed, and the least version that will do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need {
    pub name: String,
    pub least: Option<Version>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File = 1,
    Directory = 2,
    Link = 3,
}

/// A file of a package: what it is, its mode, its path from the root,
/// and its bytes (a link's: its target).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub kind: Kind,
    pub mode: u16,
    pub path: &'a str,
    pub bytes: &'a [u8],
}

/// A package's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub name: String,
    pub version: Version,
    pub summary: String,
    pub needs: Vec<Need>,
}

/// A package, read: its header, its manifest and its files, borrowed
/// from the bytes it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package<'a> {
    pub header: Header,
    pub manifest: &'a str,
    pub files: Vec<Entry<'a>>,
    /// The public key that signed it.
    pub signer: PublicKey,
}

/// Whether `name` may name a package: a lower-case letter or digit,
/// then those or '+', '-', '.', NAME_MAX at most.
pub fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let first_ok = bytes.next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    first_ok && name.len() <= NAME_MAX && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'+' || b == b'-' || b == b'.')
}

/// Whether `path` is `directory` or inside it.
fn at_or_under(path: &str, directory: &str) -> bool {
    path == directory || path.strip_prefix(directory).is_some_and(|rest| rest.starts_with('/'))
}

/// Whether `path` may be a path in a package (see the crate's text):
/// nothing at or under RECORDS among them, nor under packagefs's
/// directory (active::DIRECTORY): an installer that unpacks a package
/// there could write the list of what is in use.
pub fn valid_path(path: &str) -> bool {
    let reserved = at_or_under(path, RECORDS) || at_or_under(path, active::DIRECTORY);
    !reserved
        && !path.is_empty()
        && path.len() <= PATH_MAX
        && path.split('/').all(|name| {
            !name.is_empty() && name != "." && name != ".." && name.len() <= COMPONENT_MAX && !name.chars().any(char::is_control)
        })
}

fn valid_summary(summary: &str) -> bool {
    summary.len() <= SUMMARY_MAX && !summary.chars().any(char::is_control) && summary.trim() == summary
}

impl Header {
    /// Its text, as a package holds it.
    pub fn text(&self) -> String {
        let mut text = alloc::format!("package {}\nversion {}\n", self.name, self.version);
        if !self.summary.is_empty() {
            text.push_str(&alloc::format!("summary {}\n", self.summary));
        }
        for need in &self.needs {
            match need.least {
                Some(least) => text.push_str(&alloc::format!("needs {} {least}\n", need.name)),
                None => text.push_str(&alloc::format!("needs {}\n", need.name)),
            }
        }
        text
    }

    /// The header's text read: every line one this format has.
    pub fn parse(text: &str) -> Result<Header, Error> {
        let (mut name, mut version, mut summary) = (None, None, None);
        let mut needs: Vec<Need> = Vec::new();
        let Some(body) = text.strip_suffix('\n') else { return Err(Error::Header("its last line is not ended")) };
        for line in body.split('\n') {
            let (key, value) = line.split_once(' ').ok_or(Error::Header("a line that is not \"key value\""))?;
            match key {
                "package" if name.is_none() && valid_name(value) => name = Some(String::from(value)),
                "version" if version.is_none() => version = Some(Version::parse(value).ok_or(Error::Header("a version that is not X.Y.Z"))?),
                "summary" if summary.is_none() && valid_summary(value) && !value.is_empty() => summary = Some(String::from(value)),
                "needs" => {
                    let (needed, least) = match value.split_once(' ') {
                        Some((needed, least)) => (needed, Some(Version::parse(least).ok_or(Error::Header("a need's version that is not X.Y.Z"))?)),
                        None => (value, None),
                    };
                    if !valid_name(needed) || needs.iter().any(|need| need.name == needed) {
                        return Err(Error::Header("a need's name not allowed, or twice"));
                    }
                    if needs.len() == NEEDS_MAX {
                        return Err(Error::TooBig);
                    }
                    needs.push(Need { name: String::from(needed), least });
                }
                "package" | "version" | "summary" => return Err(Error::Header("a line twice, or a name or summary not allowed")),
                _ => return Err(Error::Header("a line this format does not have")),
            }
        }
        let header = Header {
            name: name.ok_or(Error::Header("no package line"))?,
            version: version.ok_or(Error::Header("no version line"))?,
            summary: summary.unwrap_or_default(),
            needs,
        };
        if header.needs.iter().any(|need| need.name == header.name) {
            return Err(Error::Header("it needs itself"));
        }
        Ok(header)
    }
}

/// Reading, a field at a time, every length checked.
pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if n > self.bytes.len() {
            return Err(Error::Truncated);
        }
        let (taken, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(taken)
    }

    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().map_err(|_| Error::Truncated)?))
    }

    fn u32(&mut self) -> Result<usize, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| Error::Truncated)?) as usize)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| Error::Truncated)?))
    }

    /// A u32 length, at most `most`, and that many bytes as text.
    fn text(&mut self, most: usize, wrong: Error) -> Result<&'a str, Error> {
        let length = self.u32()?;
        if length > most {
            return Err(Error::TooBig);
        }
        core::str::from_utf8(self.take(length)?).map_err(|_| wrong)
    }
}

/// Checks the paths together: none twice, none inside a file or a link
/// of the package.
fn check_paths(paths: &[(&str, Kind)]) -> Result<(), Error> {
    let mut sorted: Vec<(&str, Kind)> = paths.to_vec();
    sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
    if sorted.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(Error::Clash);
    }
    for &(path, _) in paths {
        let mut parent = path;
        while let Some((above, _)) = parent.rsplit_once('/') {
            if let Ok(at) = sorted.binary_search_by(|probe| probe.0.cmp(above)) {
                if sorted[at].1 != Kind::Directory {
                    return Err(Error::Clash);
                }
            }
            parent = above;
        }
    }
    Ok(())
}

/// A file's line in a package's table: kind, mode, path, size and the
/// SHA-256 of its bytes.
pub(crate) type Row<'a> = (Kind, u16, &'a str, u64, [u8; 32]);

/// What comes before the files' bytes: the header, the manifest and the
/// table, each line checked alone. `reader` is left at the first byte
/// of the first file.
pub(crate) fn table<'a>(reader: &mut Reader<'a>) -> Result<(Header, &'a str, Vec<Row<'a>>), Error> {
    if reader.take(MAGIC.len()).map_err(|_| Error::NotAPackage)? != MAGIC {
        return Err(Error::NotAPackage);
    }
    let header = Header::parse(reader.text(HEADER_MAX, Error::Header("not text"))?)?;
    let manifest = reader.text(MANIFEST_MAX, Error::Manifest)?;
    let count = reader.u32()?;
    if count > FILES_MAX {
        return Err(Error::TooBig);
    }
    let mut table = Vec::with_capacity(count);
    let mut total: u64 = 0;
    for _ in 0..count {
        let kind = match reader.take(1)?[0] {
            1 => Kind::File,
            2 => Kind::Directory,
            3 => Kind::Link,
            _ => return Err(Error::Entry),
        };
        let mode = reader.u16()?;
        let path_length = usize::from(reader.u16()?);
        if path_length > PATH_MAX {
            return Err(Error::Entry);
        }
        let path = core::str::from_utf8(reader.take(path_length)?).map_err(|_| Error::Entry)?;
        let size = reader.u64()?;
        let hash: [u8; 32] = reader.take(32)?.try_into().map_err(|_| Error::Truncated)?;
        let sizes_fit = match kind {
            Kind::Directory => size == 0 && hash == [0; 32],
            Kind::Link => (1..=PATH_MAX as u64).contains(&size),
            Kind::File => true,
        };
        // The directory the records are in: only ever a directory.
        let var_not_a_directory = path == "var" && kind != Kind::Directory;
        if mode > 0o7777 || !valid_path(path) || !sizes_fit || var_not_a_directory {
            return Err(Error::Entry);
        }
        total = total.checked_add(size).ok_or(Error::Truncated)?;
        table.push((kind, mode, path, size, hash));
    }
    let paths: Vec<(&str, Kind)> = table.iter().map(|&(kind, _, path, ..)| (path, kind)).collect();
    check_paths(&paths)?;
    if !table.iter().all(|&(kind, _, path, ..)| catalogue_allowed(&header.name, path, kind)) {
        return Err(Error::Entry);
    }
    Ok((header, manifest, table))
}

/// Where translations' catalogues are (K307, i18n-1):
/// share/locale/LANG/LC_MESSAGES/DOMAIN.mo.
pub const LOCALE: &str = "share/locale";
/// The package whose catalogues hold the system's own domain.
pub const SYSTEM_LOCALE_PACKAGE: &str = "locale";
/// The system's own domain (intl::SYSTEM).
pub const SYSTEM_DOMAIN: &str = "taaj";

/// Whether package `package` may carry `path`: a catalogue only of its
/// own domain - its name - and the system's (`taaj`) only from the
/// `locale` package. The one-owner rule alone would let any signed
/// package add `share/locale/fr/LC_MESSAGES/taaj.mo` for a language the
/// system does not ship, and so put its words on the display's buttons
/// and the power question (the design review's finding 15).
///
/// And no link (`kind`) at, under or above share/locale (the code
/// review's finding 2): a link `share/locale/fr` to the package's own
/// `share/notes/fr`, with `LC_MESSAGES/taaj.mo` in it, passed the rule
/// by its path, and the reader follows links. The system's domain is
/// the locale package's alone even for a package named `taaj`.
pub fn catalogue_allowed(package: &str, path: &str, kind: Kind) -> bool {
    if kind == Kind::Link && (at_or_under(path, LOCALE) || at_or_under(LOCALE, path)) {
        return false;
    }
    let Some(rest) = path.strip_prefix(LOCALE).and_then(|rest| rest.strip_prefix('/')) else { return true };
    let Some(domain) = rest.rsplit('/').next().and_then(|name| name.strip_suffix(".mo")) else { return true };
    if domain == SYSTEM_DOMAIN {
        return package == SYSTEM_LOCALE_PACKAGE;
    }
    domain == package
}

/// The sum of a table's sizes: how many bytes of files follow it.
pub(crate) fn data_length(table: &[Row]) -> Result<u64, Error> {
    table.iter().try_fold(0u64, |total, row| total.checked_add(row.3).ok_or(Error::Truncated))
}

/// Whether `bytes` may be a link's target: text, without a zero byte.
/// Where it points is not looked at: an installer never follows one,
/// and a file service hands it to the client to follow (J77).
pub fn valid_link_target(bytes: &[u8]) -> bool {
    core::str::from_utf8(bytes).is_ok() && !bytes.contains(&0)
}

/// The signed bytes of a package (its signature block taken off) read,
/// with `signer` the key that signed it.
fn parse<S: Suite>(bytes: &[u8], signer: PublicKey) -> Result<Package<'_>, Error> {
    let mut reader = Reader { bytes };
    let (header, manifest, table) = table(&mut reader)?;
    // The bytes: exactly what the table says, nothing left over.
    if data_length(&table)? != reader.bytes.len() as u64 {
        return Err(Error::Truncated);
    }
    let mut files = Vec::with_capacity(table.len());
    for (kind, mode, path, size, hash) in table {
        let bytes = reader.take(size as usize)?;
        if kind != Kind::Directory && S::sha256(bytes) != hash {
            return Err(Error::Hash);
        }
        if kind == Kind::Link && !valid_link_target(bytes) {
            return Err(Error::Entry);
        }
        files.push(Entry { kind, mode, path, bytes });
    }
    Ok(Package { header, manifest, files, signer })
}

/// The header at the front of a package's bytes, read without its
/// signature checked: for saying what a package on the disk claims to
/// be (`pkg list`, and what `pkg remove` warns of) - never for deciding
/// to trust it, which `open` and `stream::Check` are for.
pub fn peek_header(front: &[u8]) -> Result<Header, Error> {
    let mut reader = Reader { bytes: front };
    if reader.take(MAGIC.len()).map_err(|_| Error::NotAPackage)? != MAGIC {
        return Err(Error::NotAPackage);
    }
    Header::parse(reader.text(HEADER_MAX, Error::Header("not text"))?)
}

/// A package's bytes opened: its signature checked against `trusted`
/// under `policy` - before anything else in it is read - and then all of
/// it read.
pub fn open<'a, S: Suite>(bytes: &'a [u8], trusted: &[PublicKey], policy: Policy) -> Result<Package<'a>, Error> {
    let (signed, signer) = signature::verify::<S>(CONTEXT, bytes, trusted, policy).map_err(Error::Signature)?;
    parse::<S>(signed, signer)
}

/// A package made: `header`, `manifest` and `files`, signed with `key`
/// (`random`: ML-DSA's rnd, for a hybrid key). What it makes is checked
/// by reading it back as `open` would - a hybrid key's as only hybrid
/// signatures are taken.
pub fn build<S: Suite>(header: &Header, manifest: &str, files: &[Entry], key: &Signer, random: &[u8; 32]) -> Result<Vec<u8>, Error> {
    let text = header.text();
    if text.len() > HEADER_MAX || manifest.len() > MANIFEST_MAX || files.len() > FILES_MAX || header.needs.len() > NEEDS_MAX {
        return Err(Error::TooBig);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    out.extend_from_slice(manifest.as_bytes());
    out.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for entry in files {
        if entry.path.len() > PATH_MAX {
            return Err(Error::Entry);
        }
        out.push(entry.kind as u8);
        out.extend_from_slice(&entry.mode.to_le_bytes());
        out.extend_from_slice(&(entry.path.len() as u16).to_le_bytes());
        out.extend_from_slice(entry.path.as_bytes());
        out.extend_from_slice(&(entry.bytes.len() as u64).to_le_bytes());
        let hash = if entry.kind == Kind::Directory { [0; 32] } else { S::sha256(entry.bytes) };
        out.extend_from_slice(&hash);
    }
    for entry in files {
        out.extend_from_slice(entry.bytes);
    }
    let block = signature::sign::<S>(CONTEXT, &out, key, random);
    out.extend_from_slice(&block);
    let public = key.public::<S>();
    let policy = if public.is_hybrid() { Policy::RequireHybrid } else { Policy::AcceptClassic };
    open::<S>(&out, &[public], policy)?;
    Ok(out)
}

#[cfg(test)]
mod tests;
