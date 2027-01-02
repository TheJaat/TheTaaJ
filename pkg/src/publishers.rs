//! Publishers' keys (publishers-1, docs/design/publishers.md): keys an
//! administrator trusts to sign third-party apps, and nothing else.
//!
//! ```text
//!   packages/publishers      the list, one file:
//!     TheTaaJ publishers 1     the first line: what it is
//!     publisher NAME id ID expires DATE|never added-by WHO key KEY
//!                              one line each, sorted by NAME
//! ```
//!
//! A publisher's key is never a system key: the keys `/bin/signed`, a
//! repository's index, a system update, a certificate or the revoked
//! list are checked against never come from here (`taaj::signed::
//! trusted` does not read this file). A package a publisher's key signed
//! may be only a third-party app: its paths in its own name's namespace
//! ([`confine`]), its menu entry starting its own program
//! ([`entry_program`]), its name none of the system's ([`RESERVED`], and
//! what the disk says, `taaj::signed::system_name`), its manifest's
//! names from `packaged::ALLOWED`. So the rules here are the ones a
//! publisher can never get past, whoever checks: the packages service,
//! `pkg add`, pkgtool, the SDK.
//!
//! The list is read strictly: anything not exactly as [`parse`] wants
//! refuses the whole file, and a refused file trusts no publisher - never
//! the entries that did read.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crypto::Suite;

use crate::signature::{PublicKey, PUBLIC_HYBRID};
use crate::Kind;

/// The list's place, from the disk's root, and the name a new one is
/// written under before it takes the list's place (one RENAME).
pub const LIST: &str = "packages/publishers";
pub const LIST_NEW: &str = "packages/publishers.part";
/// The list's first line: what it is and its format's version.
pub const FIRST: &str = "TheTaaJ publishers 1";
/// The most publishers one list holds.
pub const PUBLISHERS_MAX: usize = 64;
/// The longest list taken: 64 lines of a hybrid key in hex (3968) and
/// the rest, with room.
pub const LIST_MAX: usize = 280 * 1024;
/// The longest publisher's name, and the longest name of a publisher's
/// package.
pub const NAME_MAX: usize = 32;
/// Where a publisher's package keeps its data, under its own name: a
/// directory of /system that no part of the system reads.
pub const NAMESPACE: &str = "published";
/// An `added-by` that is no user: the machine's own shell (no one
/// logged in), or the SDK's runner writing its copy of an image.
pub const MACHINE: &str = "machine";
pub const SDK: &str = "taaj-sdk";
/// A time before this (2026-01-01, seconds since 1970) is a clock that
/// was never set: a key with an expiry is not taken then.
pub const CLOCK_FLOOR: u64 = 1_767_225_600;
/// The widest mode a publisher's file or directory may have: no set-id
/// or sticky bit, nothing group- or world-writable.
pub const MODE_MAX: u16 = 0o755;
/// The longest menu entry the display reads (gui::apps::FILE_MAX).
pub const ENTRY_MAX: usize = 1024;

/// Names no publisher's package may take, whatever the disk has: the
/// system's own packages and the names of its parts, and no publisher
/// may be named so that one is in its namespace ([`reserved_within`]).
/// Sorted. The test `reserved_names_every_system_package` holds it to
/// every package the Makefile makes that is not a /bin program's. The
/// rest of the system's names are read from the disk (`taaj::signed::
/// system_name`): the shell's built-ins, what is in / and /bin, what
/// var/packages records, the menu's optional programs.
pub const RESERVED: [&str; 29] = [
    "base",
    "bin",
    "boot",
    "display",
    "files",
    "imaged",
    "init",
    "kernel",
    "libc",
    "libc++",
    "libc-dev",
    "libunwind",
    "notes",
    "packages",
    "pkg",
    "published",
    "registry",
    "root",
    "rust-late",
    "rust-std",
    "shell",
    "system",
    "system-list",
    "taaj",
    "taajui",
    "terminfo",
    "thetaaj",
    "toolkit",
    "user",
];

/// Whether `name` may name a publisher, or a publisher's package (and so
/// its program, `/system/bin/NAME`): 1 to NAME_MAX of a-z, 0-9 and '-',
/// a letter first - a program's name the menu's entries can carry too.
pub fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z')) && name.len() <= NAME_MAX && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

/// Whether `who` may be an entry's `added-by`: a user's name (K108), the
/// machine, or the SDK's runner.
pub fn valid_added_by(who: &str) -> bool {
    who == MACHINE || who == SDK || crate::developer::valid_user(who)
}

/// Whether `name` is one of [`RESERVED`].
pub fn reserved(name: &str) -> bool {
    RESERVED.binary_search(&name).is_ok()
}

// ------------------------------------------------------------ dates

/// Days since 1970-01-01 of a day of the proleptic Gregorian calendar
/// (Howard Hinnant's days_from_civil).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The day `days` after 1970-01-01, as (year, month, day).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

fn leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// `YYYY-MM-DD`, a real day of the years 2000 to 9999: its number of
/// days since 1970-01-01. One spelling only: four, two and two digits.
pub fn parse_date(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let number = |range: core::ops::Range<usize>| -> Option<i64> {
        let part = &text[range];
        part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse().ok())?
    };
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap(year) => 29,
        2 => 28,
        _ => return None,
    };
    if !(2000..=9999).contains(&year) || !(1..=days_in_month).contains(&day) {
        return None;
    }
    u32::try_from(days_from_civil(year, month, day)).ok()
}

/// A day's number as `YYYY-MM-DD`: what [`parse_date`] reads back.
pub fn date_text(days: u32) -> String {
    let (year, month, day) = civil_from_days(i64::from(days));
    alloc::format!("{year:04}-{month:02}-{day:02}")
}

/// The day a time (seconds since 1970) is in.
pub fn day_of(seconds: u64) -> u32 {
    u32::try_from(seconds / 86_400).unwrap_or(u32::MAX)
}

// ------------------------------------------------------------ the list

/// One publisher: its name, its key (hybrid), the key's id, the day its
/// key is refused from (None: never), and who added it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Publisher {
    pub name: String,
    pub key: PublicKey,
    pub id: [u8; 32],
    pub expires: Option<u32>,
    pub added_by: String,
}

/// Why a list is not taken: the line (from 1; 0 for the file as a
/// whole) and what is wrong on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadList {
    pub line: usize,
    pub what: &'static str,
}

impl fmt::Display for BadList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.what)
        } else {
            write!(f, "line {}: {}", self.line, self.what)
        }
    }
}

/// Lower-case hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
}

/// Lower-case hex only, an even count: one spelling for each value.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()).collect()
}

impl Publisher {
    /// A publisher for `key`, which must be hybrid: None if it is not, or
    /// the name or `added_by` is not allowed.
    pub fn new<S: Suite>(name: &str, key: PublicKey, expires: Option<u32>, added_by: &str) -> Option<Publisher> {
        (valid_name(name) && valid_added_by(added_by) && key.is_hybrid()).then(|| Publisher { name: String::from(name), id: key.id::<S>(), key, expires, added_by: String::from(added_by) })
    }

    /// Its line in the list, without the end of line.
    pub fn line(&self) -> String {
        let expires = self.expires.map_or(String::from("never"), date_text);
        alloc::format!("publisher {} id {} expires {expires} added-by {} key {}", self.name, hex(&self.id), self.added_by, hex(&self.key.to_bytes()))
    }

    /// A line read: exactly the ten words [`line`] writes.
    fn parse_line<S: Suite>(line: &str, at: usize) -> Result<Publisher, BadList> {
        let bad = |what| BadList { line: at, what };
        let words: Vec<&str> = line.split(' ').collect();
        let ["publisher", name, "id", id, "expires", expires, "added-by", added_by, "key", key] = words[..] else {
            return Err(bad("not \"publisher NAME id ID expires DATE added-by WHO key KEY\""));
        };
        if !valid_name(name) {
            return Err(bad("a publisher's name not allowed"));
        }
        let key = unhex(key).filter(|bytes| bytes.len() == PUBLIC_HYBRID).and_then(|bytes| PublicKey::from_bytes(&bytes)).ok_or(bad("a key that is not a hybrid public key in hex"))?;
        let id: [u8; 32] = unhex(id).and_then(|bytes| bytes.try_into().ok()).ok_or(bad("an id that is not 32 bytes in hex"))?;
        if id != key.id::<S>() {
            return Err(bad("an id that is not its key's"));
        }
        let expires = match expires {
            "never" => None,
            date => Some(parse_date(date).ok_or(bad("an expiry that is not never or a day YYYY-MM-DD"))?),
        };
        if !valid_added_by(added_by) {
            return Err(bad("an added-by that is not a user, machine or taaj-sdk"));
        }
        Ok(Publisher { name: String::from(name), key, id, expires, added_by: String::from(added_by) })
    }

    /// Whether its key is taken at `now` (seconds since 1970; below
    /// CLOCK_FLOOR, a clock never set) with `revoked` the root's word.
    pub fn taken(&self, now: u64, revoked: &Revoked) -> Result<(), NotTaken> {
        match revoked {
            Revoked::Unreadable => return Err(NotTaken::RevokedListBad),
            Revoked::Ids(ids) if ids.binary_search(&self.id).is_ok() => return Err(NotTaken::Revoked),
            Revoked::None | Revoked::Ids(_) => {}
        }
        match self.expires {
            None => Ok(()),
            Some(_) if now < CLOCK_FLOOR => Err(NotTaken::ClockUnknown),
            Some(day) if now >= u64::from(day) * 86_400 => Err(NotTaken::Expired(day)),
            Some(_) => Ok(()),
        }
    }

    /// When its key stops being taken (seconds since 1970), if ever.
    pub fn deadline(&self) -> Option<u64> {
        self.expires.map(|day| u64::from(day) * 86_400)
    }
}

/// What the root's revoked list (pkg::release) says, as a publisher's
/// key is judged by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Revoked<'a> {
    /// There is no revoked list.
    None,
    /// The ids it names, sorted.
    Ids(&'a [[u8; 32]]),
    /// There is one, and it does not check: no publisher is taken, as no
    /// certified key is.
    Unreadable,
}

/// Why a publisher's key is not taken now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotTaken {
    /// Its expiry (a day's number) has come.
    Expired(u32),
    /// It has an expiry, and the machine does not know the date.
    ClockUnknown,
    /// The root's revoked list names it.
    Revoked,
    /// The root's revoked list is there and does not check.
    RevokedListBad,
    /// It shares a half with a key of the system's, a root or a
    /// developer's ([`shares_half`]).
    SystemKey,
}

impl fmt::Display for NotTaken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotTaken::Expired(day) => write!(f, "its key expired on {}", date_text(*day)),
            NotTaken::ClockUnknown => write!(f, "its key has an expiry and the machine does not know the date"),
            NotTaken::Revoked => write!(f, "its key is revoked by the root's revoked list"),
            NotTaken::RevokedListBad => write!(f, "the root's revoked list does not check, so which keys it revokes cannot be told"),
            NotTaken::SystemKey => write!(f, "its key is, or shares a half with, a key the system trusts for more"),
        }
    }
}

/// The publishers a list names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    pub publishers: Vec<Publisher>,
}

/// Why a publisher cannot be added to a list, or taken from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    NameThere,
    KeyThere,
    Full,
    NotThere,
    Overlaps,
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Change::NameThere => "a publisher of that name is trusted already",
            Change::KeyThere => "that key is trusted already, under another name",
            Change::Full => "the list holds as many publishers as it may",
            Change::NotThere => "no publisher of that name is trusted",
            Change::Overlaps => "its name and a trusted publisher's overlap (one is the other and '-' more): their apps' names would be both's",
        })
    }
}

impl List {
    /// A list's bytes read strictly (see the module's text).
    pub fn parse<S: Suite>(bytes: &[u8]) -> Result<List, BadList> {
        let whole = |what| BadList { line: 0, what };
        if bytes.len() > LIST_MAX {
            return Err(whole("larger than a list of publishers may be"));
        }
        let text = core::str::from_utf8(bytes).map_err(|_| whole("not text"))?;
        let body = text.strip_suffix('\n').ok_or(whole("its last line is not ended"))?;
        let mut lines = body.split('\n');
        if lines.next() != Some(FIRST) {
            return Err(BadList { line: 1, what: "its first line is not \"TheTaaJ publishers 1\"" });
        }
        let mut publishers: Vec<Publisher> = Vec::new();
        for (at, line) in lines.enumerate() {
            let at = at + 2;
            if publishers.len() == PUBLISHERS_MAX {
                return Err(BadList { line: at, what: "more publishers than a list may hold" });
            }
            let publisher = Publisher::parse_line::<S>(line, at)?;
            if publishers.last().is_some_and(|last| last.name >= publisher.name) {
                return Err(BadList { line: at, what: "names not sorted, or one twice" });
            }
            if publishers.iter().any(|there| there.id == publisher.id) {
                return Err(BadList { line: at, what: "a key twice" });
            }
            if publishers.iter().any(|there| overlaps(&there.name, &publisher.name)) {
                return Err(BadList { line: at, what: "two publishers' names overlap" });
            }
            publishers.push(publisher);
        }
        Ok(List { publishers })
    }

    /// Its text: what [`parse`] reads back.
    pub fn text(&self) -> String {
        let mut text = alloc::format!("{FIRST}\n");
        for publisher in &self.publishers {
            text.push_str(&publisher.line());
            text.push('\n');
        }
        text
    }

    /// The publisher of `name`.
    pub fn find(&self, name: &str) -> Option<&Publisher> {
        self.publishers.iter().find(|publisher| publisher.name == name)
    }

    /// The publisher whose key's id is `id`.
    pub fn by_id(&self, id: &[u8; 32]) -> Option<&Publisher> {
        self.publishers.iter().find(|publisher| publisher.id == *id)
    }

    /// `publisher` added, in name order: never a name or a key twice.
    pub fn add(&mut self, publisher: Publisher) -> Result<(), Change> {
        if self.find(&publisher.name).is_some() {
            return Err(Change::NameThere);
        }
        if self.by_id(&publisher.id).is_some() {
            return Err(Change::KeyThere);
        }
        if self.publishers.iter().any(|there| overlaps(&there.name, &publisher.name)) {
            return Err(Change::Overlaps);
        }
        if self.publishers.len() == PUBLISHERS_MAX {
            return Err(Change::Full);
        }
        let at = self.publishers.partition_point(|there| there.name < publisher.name);
        self.publishers.insert(at, publisher);
        Ok(())
    }

    /// The publisher of `name` taken out.
    pub fn remove(&mut self, name: &str) -> Result<Publisher, Change> {
        let at = self.publishers.iter().position(|publisher| publisher.name == name).ok_or(Change::NotThere)?;
        Ok(self.publishers.remove(at))
    }
}

// ------------------------------------------------------------ a publisher's package

/// Why a package a publisher signed may not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confined {
    /// Its name is not one a publisher's package may have.
    Name,
    /// Its name is the system's: which.
    Reserved(String),
    /// Its name is not its publisher's, nor begins with it and '-'.
    Namespace(String),
    /// Its manifest has a line other than `uses`, or is longer than
    /// /system carries.
    Manifest,
    /// A path outside its namespace: which.
    Path(String),
    /// A symbolic link: which.
    Link(String),
    /// A mode wider than MODE_MAX: which path.
    Mode(String),
    /// Its menu entry does not start its own program, or is not one.
    Entry,
}

impl fmt::Display for Confined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Confined::Name => write!(f, "a publisher's package is named with a-z, 0-9 and '-', a letter first, at most {NAME_MAX}"),
            Confined::Reserved(name) => write!(f, "\"{name}\" is the system's: no publisher's package may take it"),
            Confined::Namespace(publisher) => write!(f, "a package {publisher} publishes is named {publisher} or {publisher}-SOMETHING"),
            Confined::Manifest => write!(f, "its manifest may say only `uses NAME` lines (and # lines), at most {MANIFEST_MAX} bytes"),
            Confined::Path(path) => write!(f, "/system/{path} is outside its own name's place (bin/NAME, apps/NAME.entry, {NAMESPACE}/NAME/)"),
            Confined::Link(path) => write!(f, "/system/{path} is a link, and a publisher's package may have none"),
            Confined::Mode(path) => write!(f, "/system/{path} has a mode wider than 0755"),
            Confined::Entry => write!(f, "its menu entry does not start its own program (one `program NAME` line; only name, program, icon, category, terminal)"),
        }
    }
}

/// Whether `path` (from /system) may be in publisher's package `name`,
/// as a file (`file`) or a directory.
pub fn path_allowed(name: &str, path: &str, file: bool) -> bool {
    let own = |rest: &str| rest.strip_prefix(name).is_some_and(|after| after.is_empty() || after.starts_with('/'));
    if file {
        path.strip_prefix("bin/") == Some(name)
            || path.strip_prefix("apps/").and_then(|entry| entry.strip_suffix(".entry")) == Some(name)
            || path.strip_prefix(NAMESPACE).and_then(|rest| rest.strip_prefix('/')).is_some_and(|rest| own(rest) && rest.len() > name.len())
    } else {
        matches!(path, "bin" | "apps" | NAMESPACE) || path.strip_prefix(NAMESPACE).and_then(|rest| rest.strip_prefix('/')).is_some_and(own)
    }
}

/// Whether package `name` is in publisher `publisher`'s namespace: the
/// publisher's own name, or it and '-' in front (`acme`, `acme-notes`).
/// So a publisher can never name a package as another publisher's, nor
/// take a system program's name unless its own name is one - which
/// `pkg publisher add` and the service refuse.
pub fn in_namespace(name: &str, publisher: &str) -> bool {
    name.strip_prefix(publisher).is_some_and(|rest| rest.is_empty() || rest.len() > 1 && rest.starts_with('-'))
}

/// Whether two publishers' namespaces meet: one's name is in the
/// other's (`acme` and `acme-notes`). A list never holds two such
/// (publishers-1's second review): publisher `acme-notes` could
/// otherwise publish the `acme-notes` acme's users expect, and hold
/// it against acme's key by continuity.
pub fn overlaps(a: &str, b: &str) -> bool {
    in_namespace(a, b) || in_namespace(b, a)
}

/// A reserved name in `publisher`'s namespace, if there is one: no such
/// publisher is added (`pkg publisher add`) - its packages could take
/// a system package's name (`rust-late` for a publisher `rust`).
pub fn reserved_within(publisher: &str) -> Option<&'static str> {
    RESERVED.iter().copied().find(|reserved| in_namespace(reserved, publisher))
}

/// The name a menu entry shows, read as the display reads it
/// (gui::apps::parse: `name`, or else the program's) but leniently -
/// any keys, the first of each - for the system's packages' entries,
/// which a publisher's may not take (publishers-1's second review).
pub fn entry_shown(text: &[u8]) -> Option<String> {
    let text = core::str::from_utf8(text.get(..text.len().min(ENTRY_MAX))?).ok()?;
    let value = |key: &str| {
        text.lines().find_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix(key)?;
            rest.starts_with([' ', '\t']).then(|| rest.trim()).filter(|value| !value.is_empty())
        })
    };
    value("name").or_else(|| value("program")).map(String::from)
}

/// The rules a publisher's package meets by its name and its table
/// alone (the design's rules 1 and 2, and [`RESERVED`]): `name` in
/// `publisher`'s namespace; `rows` its files' kinds, modes and paths,
/// each already a valid package path (`crate::valid_path`: no "..",
/// ".", empty part).
pub fn confine<'a>(name: &str, publisher: &str, rows: impl IntoIterator<Item = (Kind, u16, &'a str)>) -> Result<(), Confined> {
    if !valid_name(name) {
        return Err(Confined::Name);
    }
    if !in_namespace(name, publisher) {
        return Err(Confined::Namespace(String::from(publisher)));
    }
    if reserved(name) {
        return Err(Confined::Reserved(String::from(name)));
    }
    for (kind, mode, path) in rows {
        if kind == Kind::Link {
            return Err(Confined::Link(String::from(path)));
        }
        if mode & !MODE_MAX != 0 {
            return Err(Confined::Mode(String::from(path)));
        }
        if !path_allowed(name, path, kind == Kind::File) {
            return Err(Confined::Path(String::from(path)));
        }
    }
    Ok(())
}

/// The keys a publisher's menu entry may have: a closed set, so that a
/// key a later display learns (an argument, a start at log-in) is never
/// one a publisher's entry written today could carry.
pub const ENTRY_KEYS: [&str; 5] = ["category", "icon", "name", "program", "terminal"];

/// The program a publisher's menu entry's text starts, read as the
/// display reads it (gui::apps::parse): None when the display would
/// refuse it, or it has no program, a key twice, an empty value, or a
/// key not in ENTRY_KEYS (`open` among them: a path, not a program). The
/// same lines, split the same way - gui's test `entry_program_is_gui_s`
/// holds them together. Also the entry's `name`, if it gives one.
pub fn entry_program(text: &[u8]) -> Option<(&str, Option<&str>)> {
    if text.len() > ENTRY_MAX {
        return None;
    }
    let text = core::str::from_utf8(text).ok()?;
    let mut seen: Vec<&str> = Vec::new();
    let (mut program, mut name) = (None, None);
    for line in text.lines() {
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return None;
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once([' ', '\t']) {
            Some((key, value)) => (key, value.trim()),
            None => (line, ""),
        };
        if value.is_empty() || !ENTRY_KEYS.contains(&key) || seen.contains(&key) {
            return None;
        }
        seen.push(key);
        match key {
            "program" => program = Some(value),
            "name" => name = Some(value),
            _ => {}
        }
    }
    // As the display's own checks (gui::apps::program_is_valid,
    // name_is_valid): a program of letters, digits and '-', a name of
    // printable ASCII, each at most 32.
    let program = program.filter(|p| p.len() <= NAME_MAX && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))?;
    if name.is_some_and(|n| n.len() > NAME_MAX || !n.bytes().all(|b| b.is_ascii_graphic() || b == b' ')) {
        return None;
    }
    Some((program, name))
}

/// Whether a publisher's package `name`'s entry `text` starts `name`;
/// the name it shows, if it gives one, for the caller to hold against
/// the system's entries.
pub fn entry_ok<'a>(name: &str, text: &'a [u8]) -> Result<Option<&'a str>, Confined> {
    match entry_program(text) {
        Some((program, shown)) if program == name => Ok(shown),
        _ => Err(Confined::Entry),
    }
}

/// The longest manifest /system carries with a file
/// (fileserver::packages::GRANTS_MANIFEST_MAX).
pub const GRANTS_MAX: usize = 2048;

/// The longest manifest a publisher's package may have: what /system
/// carries less the mark the service puts before it (`published-by
/// NAME` and its line's end). A longer one would be shown with no
/// grants, so it is refused instead (publishers-1's second review: 2048
/// was taken, and the mark then pushed it past).
pub const MANIFEST_MAX: usize = GRANTS_MAX - MARK.len() - NAME_MAX - 1;

/// Whether a publisher's package's manifest says only `uses` lines (and
/// `#` lines and blank ones), and fits /system's attribute. What those
/// name is `packaged::uses`'s to check; `swap`, `fullscreen`, `opens`,
/// `carries` and whatever a later manifest learns are never a
/// publisher's.
pub fn manifest_ok(text: &str) -> Result<(), Confined> {
    let only_uses = text.lines().map(str::trim).all(|line| line.is_empty() || line.starts_with('#') || line.starts_with("uses ") || line.starts_with("uses\t"));
    (only_uses && text.len() <= MANIFEST_MAX).then_some(()).ok_or(Confined::Manifest)
}

/// What the packages service puts before a publisher's package's
/// manifest in /system's GRANTS (`published-by NAME`): a line no
/// manifest parser before publishers-1 reads, so an older shell or libc
/// gives such a program no names at all, and a newer one knows it is a
/// publisher's ([`published_by`]).
pub const MARK: &str = "published-by ";

/// A GRANTS manifest with its publisher's mark: the publisher's name,
/// and the manifest after the mark. None if it has no mark.
pub fn published_by(manifest: &str) -> Option<(&str, &str)> {
    let rest = manifest.strip_prefix(MARK)?;
    let (name, manifest) = rest.split_once('\n')?;
    valid_name(name).then_some((name, manifest))
}

/// The names a publisher's program keeps when it is started outside a
/// user's own session - an administrator's or the machine's shell, whose
/// `files` is the whole disk, read and written (K108): none that reaches
/// the disk (`files`, `files.look`, `dev`, `proc`, `packages`) or starts
/// programs (`init`) - nor `tmp`: an administrator's is the whole tmp
/// service, every user's temporary files in it (K108 gives each user a
/// view of its `home/NAME`; publishers-1's second review) - nor
/// `windows`, whose input method sees and types every key of the window
/// with the focus (the third review): a starter that gives it through a
/// door marked a third party's adds it (`taaj::signed::published_names`).
/// Sorted.
pub const OUTSIDE_USER: [&str; 2] = ["audio", "net"];

/// `uses` cut to OUTSIDE_USER, each whole pair kept only when both its
/// halves are in it.
pub fn outside_user<'a>(uses: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    uses.iter().copied().filter(|&(given, from)| OUTSIDE_USER.binary_search(&given).is_ok() && OUTSIDE_USER.binary_search(&from).is_ok()).collect()
}

/// Whether two keys share a half: the same Ed25519 key, or the same
/// ML-DSA key. A publisher's key that shares a half with a system key
/// is refused: made of the system's Ed25519 half and an ML-DSA half of
/// its own, it would turn every Ed25519 signature of the system's into
/// "signed with Ed25519 alone by a key trusted only as hybrid".
pub fn shares_half(a: &PublicKey, b: &PublicKey) -> bool {
    let halves = |key: &PublicKey| -> ([u8; 32], Option<Vec<u8>>) {
        let bytes = key.to_bytes();
        (bytes[..32].try_into().unwrap_or([0; 32]), (bytes.len() > 32).then(|| bytes[32..].to_vec()))
    };
    let (a_ed, a_ml) = halves(a);
    let (b_ed, b_ml) = halves(b);
    a_ed == b_ed || (a_ml.is_some() && a_ml == b_ml)
}

#[cfg(test)]
mod tests;
