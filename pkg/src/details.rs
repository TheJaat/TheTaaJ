//! A repository's descriptions of its packages (appstore-1,
//! docs/design/software-window.md): for each package an index lists,
//! its category, summary, description and the names its programs are
//! given - what the Software window shows before anything is
//! installed. A file of its own beside the index, `details`, signed by
//! the same key under a context of its own, and bound to one index by
//! that index's SHA-256: the index itself is unchanged (an older `pkg`
//! refuses any line it does not know).
//!
//! ```text
//!   TheTaaJ details 1            the first line: what it is
//!   repository NAME              the index's repository
//!   index SHA256                 the SHA-256 of the index file it describes
//!   package NAME X.Y.Z           for each package described, then:
//!   category WORD                  at most once; a word of CATEGORIES,
//!                                  or another, read as "other"
//!   summary TEXT                   once
//!   description TEXT               at most DESCRIPTION_LINES, a paragraph each
//!   uses NAME                      each name its programs are given,
//!                                  sorted, once; none: it asks for nothing
//!   signature block              docs/signatures.md, context CONTEXT
//! ```
//!
//! Read strictly, as the index is: lines end with LF, in that order,
//! nothing else, nothing twice. The text is hostile until read: every
//! length bounded; no control character, and none of the characters
//! that reorder or hide text (the bidirectional overrides and isolates,
//! the marks, a byte-order mark), which could make one name look like
//! another or move words on the page; no space at either end.
//!
//! A later version is a new file and context (`details-2`), served
//! beside this one as long as older machines are.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crypto::Suite;

use crate::packaged::{allowed, USES_MAX};
use crate::repo::Index;
use crate::signature::{self, Policy, PublicKey, Refused, Signer};
use crate::{valid_name, Version, SUMMARY_MAX};

/// What the file's signature signs (docs/signatures.md).
pub const CONTEXT: &str = "TheTaaJ details 1";
/// Its first line.
pub const MAGIC: &str = "TheTaaJ details 1";
/// Its name in a repository, beside `index`.
pub const FILE: &str = "details";
/// On the machine, from the disk's root: the details of the index kept
/// (`repo::KEPT`), as they came, checked again whenever they are used.
pub const KEPT: &str = "packages/details";
/// The longest file taken, its signature block included.
pub const DETAILS_MAX: usize = 4 * 1024 * 1024;
/// The most description lines one package has, and the longest.
pub const DESCRIPTION_LINES: usize = 16;
pub const LINE_MAX: usize = 1000;
/// The most text one package's lines hold together.
pub const TEXT_MAX: usize = 8 * 1024;
/// The menu's categories' words (gui::apps::Category), but "other".
pub const CATEGORIES: [&str; 8] = ["accessories", "development", "games", "graphics", "internet", "media", "office", "system"];
/// The longest category word.
pub const CATEGORY_MAX: usize = 16;
/// What a package's files may hold beyond its own programs (the design
/// review's: its names are not all it can do), sorted, with the words
/// the window shows: `lib/` is linked into other packages' programs and
/// runs with their names; `firmware/` is read by the system for
/// devices; `apps/` is on everyone's menu; anything else but `bin/` is
/// read by other programs (`share/`, `include/`, ...).
pub const KINDS: [(&str, &str); 4] = [
    ("firmware", "Carries firmware that the system loads into devices"),
    ("libraries", "Carries libraries that other programs load; they run with that program's access - an administrator's, when an administrator runs it"),
    ("menu", "Adds an entry to the menu, under a name of its own choosing"),
    ("shared", "Carries files other programs may read"),
];

/// The kinds a package's files hold (KINDS' words), sorted, once each:
/// from each file's path in the package (`lib/...`, `firmware/...`,
/// `apps/...`, `bin/...`, anything else). Directories count as the
/// files in them would: an empty `lib/` carries nothing, but says so.
pub fn carries<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<&'static str> {
    let mut kinds: Vec<&'static str> = Vec::new();
    for path in paths {
        let top = path.split('/').next().unwrap_or("");
        let kind = match top {
            "bin" => continue,
            "lib" => "libraries",
            "firmware" => "firmware",
            "apps" => "menu",
            _ => "shared",
        };
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds.sort_unstable();
    kinds
}

/// A kind's words, or None for a word KINDS does not have.
pub fn kind(word: &str) -> Option<(&'static str, &'static str)> {
    KINDS.iter().find(|(known, _)| *known == word).copied()
}

/// A package as the details describe it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Described {
    pub name: String,
    pub version: Version,
    /// As written: a word of a-z. [`Described::category`] says which of
    /// CATEGORIES it is.
    pub category: Option<String>,
    pub summary: String,
    pub description: Vec<String>,
    /// The registry's names its programs are given (`grants::given`),
    /// sorted.
    pub uses: Vec<&'static str>,
    /// What its files hold beyond its programs (`carries`), sorted.
    pub carries: Vec<&'static str>,
}

impl Described {
    /// Its category: a word of CATEGORIES, or "other".
    pub fn category(&self) -> &'static str {
        let word = self.category.as_deref().unwrap_or("other");
        CATEGORIES.iter().find(|known| **known == word).copied().unwrap_or("other")
    }
}

/// A `details` file, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Details {
    pub repository: String,
    /// The SHA-256 of the index file it describes.
    pub index: [u8; 32],
    pub packages: Vec<Described>,
}

/// Why a `details` file is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Signature(Refused),
    /// Longer than DETAILS_MAX, or more than the index may list.
    TooBig,
    /// Not this format: the first thing found wrong.
    Format(&'static str),
    /// Not the details of the index it is read with.
    NotThisIndex,
    /// A package the index does not list at that version.
    NotListed,
    /// Signed by a key trusted, but not the one that signed the index.
    OtherKey,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Signature(refused) => write!(f, "{}", crate::Error::Signature(*refused)),
            Refusal::TooBig => write!(f, "larger than the details may be"),
            Refusal::Format(what) => write!(f, "not the details: {what}"),
            Refusal::NotThisIndex => write!(f, "the details of another index"),
            Refusal::NotListed => write!(f, "they describe a package the index does not list"),
            Refusal::OtherKey => write!(f, "signed by another key than the index"),
        }
    }
}

/// The most combining marks in a row `text_ok` lets by: enough for any
/// script's letters, too few to smear one over the lines around it.
pub const MARKS_MAX: usize = 4;

/// Whether `text` may be shown: 1 to `max` bytes, no space at either
/// end, no control character, nothing that reorders or hides text, no
/// code point with no agreed look, no long run of combining marks.
pub fn text_ok(text: &str, max: usize) -> bool {
    let blank = |c: char| c.is_whitespace() || c == '\u{2800}';
    if text.is_empty() || text.len() > max || text.starts_with(blank) || text.ends_with(blank) {
        return false;
    }
    let mut marks = 0;
    for c in text.chars() {
        if hidden(c) {
            return false;
        }
        marks = if combining(c) { marks + 1 } else { 0 };
        if marks > MARKS_MAX {
            return false;
        }
    }
    true
}

/// A character that is not shown as itself, or changes how what is
/// around it is shown: C0 and C1 controls, DEL; the soft hyphen, the
/// combining grapheme joiner, the Hangul and Khmer fillers and invisible
/// vowels, the Mongolian selectors and vowel separator; the
/// bidirectional marks, embeddings, overrides and isolates; the
/// zero-width characters, word joiner and invisible operators; the line
/// and paragraph separators; the variation selectors and tags; the
/// byte-order mark; and the code points with no agreed look - private
/// use, surrogates' neighbours, noncharacters.
fn hidden(c: char) -> bool {
    let n = c as u32;
    matches!(c, '\0'..='\x1f' | '\x7f'..='\u{9f}' | '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fffc}' | '\u{13430}'..='\u{1343f}' | '\u{1d173}'..='\u{1d17a}' | '\u{e000}'..='\u{f8ff}' | '\u{fdd0}'..='\u{fdef}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}' | '\u{f0000}'..)
        || n & 0xfffe == 0xfffe
}

/// A combining mark, as far as a run of them needs telling: the
/// combining blocks (diacritical marks and their extended and supplement
/// blocks, for symbols, the half marks). Marks of scripts' own blocks
/// are not counted - a run of those is bounded by the text's length.
fn combining(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

fn hex(bytes: &[u8]) -> String {
    crate::grants::hex(bytes)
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

/// Where a package's lines are, in their order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    Package,
    Category,
    Summary,
    Description,
    Uses,
    Carries,
}

impl Details {
    /// Its text, as the file holds it before its signature.
    pub fn text(&self) -> String {
        let mut text = alloc::format!("{MAGIC}\nrepository {}\nindex {}\n", self.repository, hex(&self.index));
        for described in &self.packages {
            text.push_str(&alloc::format!("package {} {}\n", described.name, described.version));
            if let Some(category) = &described.category {
                text.push_str(&alloc::format!("category {category}\n"));
            }
            text.push_str(&alloc::format!("summary {}\n", described.summary));
            for line in &described.description {
                text.push_str(&alloc::format!("description {line}\n"));
            }
            for name in &described.uses {
                text.push_str(&alloc::format!("uses {name}\n"));
            }
            for kind in &described.carries {
                text.push_str(&alloc::format!("carries {kind}\n"));
            }
        }
        text
    }

    /// The text read: every line one this format has, in its order.
    pub fn parse(text: &str) -> Result<Details, Refusal> {
        let body = text.strip_suffix('\n').ok_or(Refusal::Format("its last line is not ended"))?;
        let mut lines = body.split('\n');
        if lines.next() != Some(MAGIC) {
            return Err(Refusal::Format("its first line is not \"TheTaaJ details 1\""));
        }
        let repository = match lines.next().and_then(|line| line.strip_prefix("repository ")) {
            Some(name) if valid_name(name) => String::from(name),
            _ => return Err(Refusal::Format("its second line is not \"repository NAME\"")),
        };
        let index = lines.next().and_then(|line| line.strip_prefix("index ")).and_then(unhex).ok_or(Refusal::Format("its third line is not \"index SHA256\""))?;
        let mut packages: Vec<Described> = Vec::new();
        let mut at = At::Carries;
        let mut used = 0;
        for line in lines {
            let (key, value) = line.split_once(' ').ok_or(Refusal::Format("a line this format does not have"))?;
            if key == "package" {
                if at < At::Summary {
                    return Err(Refusal::Format("a package without its summary"));
                }
                let (name, version) = value.split_once(' ').ok_or(Refusal::Format("a package line that is not \"package NAME X.Y.Z\""))?;
                if !valid_name(name) || packages.iter().any(|described| described.name == name) {
                    return Err(Refusal::Format("a package's name not allowed, or twice"));
                }
                if packages.len() == crate::repo::PACKAGES_MAX {
                    return Err(Refusal::TooBig);
                }
                let version = Version::parse(version).ok_or(Refusal::Format("a package's version that is not X.Y.Z"))?;
                packages.push(Described { name: String::from(name), version, category: None, summary: String::new(), description: Vec::new(), uses: Vec::new(), carries: Vec::new() });
                at = At::Package;
                used = 0;
                continue;
            }
            let described = packages.last_mut().ok_or(Refusal::Format("a line before any package"))?;
            let now = match key {
                "category" => At::Category,
                "summary" => At::Summary,
                "description" => At::Description,
                "uses" => At::Uses,
                "carries" => At::Carries,
                _ => return Err(Refusal::Format("a line this format does not have")),
            };
            // In order; only description, uses and carries more than once.
            if now < at || (now == at && !matches!(now, At::Description | At::Uses | At::Carries)) || (now > At::Summary && at < At::Summary) {
                return Err(Refusal::Format("a package's lines out of order, missing or twice"));
            }
            at = now;
            match now {
                At::Category => {
                    if value.is_empty() || value.len() > CATEGORY_MAX || !value.bytes().all(|b| b.is_ascii_lowercase()) {
                        return Err(Refusal::Format("a category that is not a word of a-z"));
                    }
                    described.category = Some(String::from(value));
                }
                At::Summary => {
                    if !text_ok(value, SUMMARY_MAX) {
                        return Err(Refusal::Format("a summary that may not be shown, or too long"));
                    }
                    described.summary = String::from(value);
                }
                At::Description => {
                    if described.description.len() == DESCRIPTION_LINES || !text_ok(value, LINE_MAX) {
                        return Err(Refusal::Format("a description line that may not be shown, too long, or too many"));
                    }
                    described.description.push(String::from(value));
                }
                At::Uses => {
                    let name = allowed(value).ok_or(Refusal::Format("a name no package's program may be given"))?;
                    if described.uses.len() == USES_MAX || described.uses.last().is_some_and(|last| *last >= name) {
                        return Err(Refusal::Format("its names not sorted, twice, or too many"));
                    }
                    described.uses.push(name);
                }
                At::Carries => {
                    let (word, _) = kind(value).ok_or(Refusal::Format("a kind of file this format does not have"))?;
                    if described.carries.last().is_some_and(|last| *last >= word) {
                        return Err(Refusal::Format("its kinds not sorted, or twice"));
                    }
                    described.carries.push(word);
                }
                At::Package => unreachable!("handled above"),
            }
            used += value.len();
            if used > TEXT_MAX {
                return Err(Refusal::TooBig);
            }
        }
        if !packages.is_empty() && at < At::Summary {
            return Err(Refusal::Format("a package without its summary"));
        }
        Ok(Details { repository, index, packages })
    }

    /// Whether these are the details of `index`, whose file's SHA-256 is
    /// `digest`: its repository and digest, and each package one it
    /// lists at that version.
    pub fn describes(&self, index: &Index, digest: &[u8; 32]) -> Result<(), Refusal> {
        if self.repository != index.repository || self.index != *digest {
            return Err(Refusal::NotThisIndex);
        }
        for described in &self.packages {
            if index.find(&described.name).is_none_or(|listed| listed.version != described.version) {
                return Err(Refusal::NotListed);
            }
        }
        Ok(())
    }

    /// The package of this name, if described.
    pub fn find(&self, name: &str) -> Option<&Described> {
        self.packages.iter().find(|described| described.name == name)
    }
}

/// The details in `bytes` - text and signature block - checked: the
/// signature first, by a key trusted, then the text. Not whether they
/// are the kept index's: that is [`Details::describes`].
pub fn open<S: Suite>(bytes: &[u8], trusted: &[PublicKey], policy: Policy) -> Result<Details, Refusal> {
    open_signed::<S>(bytes, trusted, policy).map(|(details, _)| details)
}

/// As `open`, with the key that signed them: they are taken only if it
/// is the very key that signed the index they describe (the design's:
/// another trusted key cannot put its words on this repository's
/// packages) - [`Details::of`] holds them to both.
pub fn open_signed<S: Suite>(bytes: &[u8], trusted: &[PublicKey], policy: Policy) -> Result<(Details, PublicKey), Refusal> {
    if bytes.len() > DETAILS_MAX {
        return Err(Refusal::TooBig);
    }
    let (text, signer) = signature::verify::<S>(CONTEXT, bytes, trusted, policy).map_err(Refusal::Signature)?;
    let text = core::str::from_utf8(text).map_err(|_| Refusal::Format("not text"))?;
    Ok((Details::parse(text)?, signer))
}

/// The details in `bytes`, taken only as those of `index` - whose file's
/// SHA-256 is `digest`, signed by `index_signer`: their signature by a
/// key trusted and that very key, then `describes`.
pub fn of<S: Suite>(bytes: &[u8], trusted: &[PublicKey], policy: Policy, index: &Index, digest: &[u8; 32], index_signer: &PublicKey) -> Result<Details, Refusal> {
    let (details, signer) = open_signed::<S>(bytes, trusted, policy)?;
    if signer != *index_signer {
        return Err(Refusal::OtherKey);
    }
    details.describes(index, digest)?;
    Ok(details)
}

/// The file's bytes: `details`' text, signed with `key`.
pub fn build<S: Suite>(details: &Details, key: &Signer, random: &[u8; 32]) -> Vec<u8> {
    let mut bytes = details.text().into_bytes();
    let block = signature::sign::<S>(CONTEXT, &bytes, key, random);
    bytes.extend_from_slice(&block);
    bytes
}

#[cfg(test)]
mod tests;
