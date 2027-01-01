//! A GNU `.mo` catalogue, read strictly (design sections 1 and 2).
//!
//! The format (GNU gettext's manual, "The Format of GNU MO Files"):
//!
//! ```text
//!    0  magic 0x950412de, in the file's byte order
//!    4  revision: major (high 16 bits) 0
//!    8  N, the number of strings
//!   12  O, where the originals' table is: N pairs (length, offset)
//!   16  T, where the translations' table is: N pairs
//!   20  S, the hash table's size    24  H, where it is
//! ```
//!
//! Each string is `length` bytes at `offset` and a NUL after them. An
//! original with a context is `CONTEXT \x04 MSGID`; a plural one is
//! `MSGID \0 MSGID_PLURAL`, its translation the forms separated by NUL.
//! The originals are sorted by their bytes up to the first NUL - the
//! key - which the lookup's binary search relies on. The empty original
//! is the header: `Name: value` lines, among them `Content-Type` (its
//! charset) and `Plural-Forms`.
//!
//! The hash table is never read: nothing in it is followed.
//!
//! Refused whole (`Refusal`): a file too big or too small, a wrong
//! magic or revision, too many strings, a table or string outside the
//! file, a string without its NUL, originals out of order or twice, no
//! header, a charset other than UTF-8, a plural rule not valid. Left
//! out alone (counted in `refused`): an entry that is not UTF-8, empty,
//! too long, with a control character the original does not have, or
//! the wrong number of forms. Placeholders are checked at each lookup,
//! against the caller's strings in the caller's syntax (`Syntax`;
//! placeholder.rs says why), and a plural entry is used only when its
//! plural original is the caller's, byte for byte.
//!
//! Nothing here panics on any input: every bound is checked with
//! `checked_add` or `get` before a slice is taken (fuzzed:
//! fuzz/src/bin/intl.rs).

use crate::placeholder::{braces_match, printf_matches};
use crate::plural::Plural;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// The biggest catalogue read.
pub const FILE_MAX: usize = 1 << 20;
/// The most strings one may hold.
pub const STRINGS_MAX: usize = 16384;
/// The longest translation (each form), in bytes.
pub const TRANSLATION_MAX: usize = 4096;
/// The magic, as read in the file's own byte order.
const MAGIC: u32 = 0x950412de;
/// The context's separator in an original.
pub const CONTEXT_SEPARATOR: char = '\u{4}';

/// Why a catalogue is refused whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    TooBig,
    TooSmall,
    Magic,
    Revision,
    TooManyStrings,
    OutsideTheFile,
    NoNul,
    OutOfOrder,
    NoHeader,
    Charset,
    PluralRule,
}

impl Refusal {
    pub fn describe(self) -> &'static str {
        match self {
            Refusal::TooBig => "bigger than 1 MiB",
            Refusal::TooSmall => "too small for a catalogue",
            Refusal::Magic => "not a .mo file (its magic)",
            Refusal::Revision => "a revision this reader does not know",
            Refusal::TooManyStrings => "more than 16384 strings",
            Refusal::OutsideTheFile => "a table or string outside the file",
            Refusal::NoNul => "a string without its NUL",
            Refusal::OutOfOrder => "its originals are not sorted, or one is there twice",
            Refusal::NoHeader => "no header",
            Refusal::Charset => "a charset other than UTF-8",
            Refusal::PluralRule => "its Plural-Forms is not valid",
        }
    }
}

/// One accepted entry: its key (the original up to the first NUL,
/// context included), the plural original if any, the translation (the
/// forms separated by NUL).
#[derive(Clone, Copy, Debug)]
struct Entry<'a> {
    key: &'a str,
    plural: Option<&'a str>,
    translation: &'a str,
}

/// A catalogue: its accepted entries, sorted by key, and its plural rule.
#[derive(Debug)]
pub struct Catalogue<'a> {
    entries: Vec<Entry<'a>>,
    plural: Plural,
    /// Entries left out (not counting the header).
    pub refused: usize,
}

fn word(data: &[u8], at: usize, big: bool) -> Result<u32, Refusal> {
    let bytes: [u8; 4] = data.get(at..at.checked_add(4).ok_or(Refusal::OutsideTheFile)?).ok_or(Refusal::OutsideTheFile)?.try_into().map_err(|_| Refusal::OutsideTheFile)?;
    Ok(if big { u32::from_be_bytes(bytes) } else { u32::from_le_bytes(bytes) })
}

/// String `n` of the table at `table`: its bytes, without the NUL.
fn string(data: &[u8], table: usize, n: usize, big: bool) -> Result<&[u8], Refusal> {
    let at = table.checked_add(n.checked_mul(8).ok_or(Refusal::OutsideTheFile)?).ok_or(Refusal::OutsideTheFile)?;
    let length = word(data, at, big)? as usize;
    let offset = word(data, at + 4, big)? as usize;
    let end = offset.checked_add(length).ok_or(Refusal::OutsideTheFile)?;
    if end >= data.len() {
        return Err(Refusal::OutsideTheFile);
    }
    if data[end] != 0 {
        return Err(Refusal::NoNul);
    }
    Ok(&data[offset..end])
}

/// The key of an original: up to its first NUL.
fn key_of(original: &[u8]) -> &[u8] {
    original.iter().position(|&b| b == 0).map_or(original, |at| &original[..at])
}

/// The header's charset, if it names one.
fn charset(header: &str) -> Option<&str> {
    let line = header.lines().find(|line| line.get(..13).is_some_and(|name| name.eq_ignore_ascii_case("Content-Type:")))?;
    let at = line.to_ascii_lowercase().find("charset=")?;
    Some(line[at + 8..].split(|c: char| c == ';' || c.is_whitespace()).next().unwrap_or(""))
}

/// Whether `c` is refused in a translation (but `\n` and `\t` where
/// the original has as many): every control character (C0, DEL, C1),
/// the bidi embeddings, overrides and isolates, the line and paragraph
/// separators, the byte order mark and the tag characters.
fn guarded(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}')
}

/// How the caller formats what it is given: which placeholders count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    /// Rust's `{name}` (`tr!`, `trf!`, ...).
    Braces,
    /// C's printf (gettext in libc).
    Printf,
}

impl Syntax {
    fn matches(self, original: &str, translation: &str, part: bool) -> bool {
        match self {
            Syntax::Braces => braces_match(original, translation, part),
            Syntax::Printf => printf_matches(original, translation, part),
        }
    }
}

/// Whether `form` has no guarded character but the `\n` and `\t` the
/// original has, as many of each.
fn clean(original: &str, form: &str) -> bool {
    let count = |text: &str, c: char| text.chars().filter(|&x| x == c).count();
    form.chars().all(|c| !guarded(c) || c == '\n' || c == '\t') && count(form, '\n') == count(original, '\n') && count(form, '\t') == count(original, '\t')
}

impl<'a> Catalogue<'a> {
    /// `data` read, or why it is refused whole.
    pub fn parse(data: &'a [u8]) -> Result<Catalogue<'a>, Refusal> {
        if data.len() > FILE_MAX {
            return Err(Refusal::TooBig);
        }
        if data.len() < 28 {
            return Err(Refusal::TooSmall);
        }
        let big = match u32::from_le_bytes([data[0], data[1], data[2], data[3]]) {
            MAGIC => false,
            m if m.swap_bytes() == MAGIC => true,
            _ => return Err(Refusal::Magic),
        };
        if word(data, 4, big)? >> 16 != 0 {
            return Err(Refusal::Revision);
        }
        let count = word(data, 8, big)? as usize;
        if count > STRINGS_MAX {
            return Err(Refusal::TooManyStrings);
        }
        let originals = word(data, 12, big)? as usize;
        let translations = word(data, 16, big)? as usize;
        // Both tables whole inside the file.
        for table in [originals, translations] {
            let end = table.checked_add(count * 8).ok_or(Refusal::OutsideTheFile)?;
            if end > data.len() {
                return Err(Refusal::OutsideTheFile);
            }
        }
        // Every string checked, and the order, before anything is read.
        let mut previous: Option<&[u8]> = None;
        for n in 0..count {
            let key = key_of(string(data, originals, n, big)?);
            string(data, translations, n, big)?;
            if previous.is_some_and(|p| p.cmp(key) != Ordering::Less) {
                return Err(Refusal::OutOfOrder);
            }
            previous = Some(key);
        }
        // The header: the empty original, first by the order.
        if count == 0 || !string(data, originals, 0, big)?.is_empty() {
            return Err(Refusal::NoHeader);
        }
        let header = core::str::from_utf8(string(data, translations, 0, big)?).map_err(|_| Refusal::Charset)?;
        // UTF-8, or ASCII, a part of it; none named is UTF-8.
        if charset(header).is_some_and(|c| !["utf-8", "utf8", "ascii", "us-ascii"].iter().any(|ok| c.eq_ignore_ascii_case(ok))) {
            return Err(Refusal::Charset);
        }
        let plural = Plural::from_header(header).map_err(|_| Refusal::PluralRule)?;
        let mut catalogue = Catalogue { entries: Vec::with_capacity(count - 1), plural, refused: 0 };
        for n in 1..count {
            match catalogue.accept(string(data, originals, n, big)?, string(data, translations, n, big)?) {
                Some(entry) => catalogue.entries.push(entry),
                None => catalogue.refused += 1,
            }
        }
        Ok(catalogue)
    }

    /// An entry, if it may be used (the module's list of what may not).
    fn accept(&self, original: &'a [u8], translation: &'a [u8]) -> Option<Entry<'a>> {
        let original = core::str::from_utf8(original).ok()?;
        let translation = core::str::from_utf8(translation).ok()?;
        let (key, plural) = match original.split_once('\0') {
            Some((key, plural)) if !plural.contains('\0') => (key, Some(plural)),
            Some(_) => return None,
            None => (original, None),
        };
        // The message itself, without its context, is what is compared.
        let message = key.rsplit_once(CONTEXT_SEPARATOR).map_or(key, |(_, message)| message);
        let forms = translation.split('\0');
        let wanted = if plural.is_some() { self.plural.forms() } else { 1 };
        if forms.clone().count() != wanted {
            return None;
        }
        let against = plural.unwrap_or(message);
        for form in forms {
            if form.is_empty() || form.len() > TRANSLATION_MAX || !clean(against, form) {
                return None;
            }
        }
        Some(Entry { key, plural, translation })
    }

    fn find(&self, context: Option<&str>, message: &str) -> Option<&Entry<'a>> {
        let wanted = || context.into_iter().flat_map(|c| c.bytes().chain([4u8])).chain(message.bytes());
        self.entries.binary_search_by(|entry| entry.key.bytes().cmp(wanted())).ok().map(|at| &self.entries[at])
    }

    /// The translation of `message` (in `context`), if there is one that
    /// is not plural and its placeholders are `message`'s in `syntax`.
    pub fn get(&self, context: Option<&str>, message: &str, syntax: Syntax) -> Option<&'a str> {
        let entry = self.find(context, message).filter(|entry| entry.plural.is_none())?;
        syntax.matches(message, entry.translation, false).then_some(entry.translation)
    }

    /// The translation of `message`/`plural` for `n`: Some(form) if there
    /// is a plural entry for `message` whose plural original is `plural`,
    /// the rule gives a form it has, and that form's placeholders are a
    /// part of `plural`'s in `syntax`.
    pub fn get_plural(&self, context: Option<&str>, message: &str, plural: &str, n: u64, syntax: Syntax) -> Option<&'a str> {
        let entry = self.find(context, message).filter(|entry| entry.plural == Some(plural))?;
        let form = entry.translation.split('\0').nth(self.plural.form(n)?)?;
        syntax.matches(plural, form, true).then_some(form)
    }

    /// How many entries may be used.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use alloc::string::String;
    use alloc::vec;
    const B: Syntax = Syntax::Braces;
    const P: Syntax = Syntax::Printf;

    /// A .mo of `entries` (original, translation), sorted as msgfmt
    /// sorts them, in either byte order - as tools/i18n.py compiles.
    pub fn build(entries: &[(&[u8], &[u8])], big: bool) -> Vec<u8> {
        let mut sorted: Vec<(&[u8], &[u8])> = entries.to_vec();
        sorted.sort_by(|a, b| key_of(a.0).cmp(key_of(b.0)));
        raw(&sorted, big)
    }

    /// As `build`, in the order given.
    pub fn raw(entries: &[(&[u8], &[u8])], big: bool) -> Vec<u8> {
        let put = |out: &mut Vec<u8>, value: u32| out.extend_from_slice(&if big { value.to_be_bytes() } else { value.to_le_bytes() });
        let n = entries.len() as u32;
        let mut out = Vec::new();
        for value in [MAGIC, 0, n, 28, 28 + 8 * n, 0, 28 + 16 * n] {
            put(&mut out, value);
        }
        let mut strings = Vec::new();
        let mut tables = (Vec::new(), Vec::new());
        let base = 28 + 16 * n;
        for (original, translation) in entries {
            for (text, table) in [(original, &mut tables.0), (translation, &mut tables.1)] {
                put(table, text.len() as u32);
                put(table, base + strings.len() as u32);
                strings.extend_from_slice(text);
                strings.push(0);
            }
        }
        out.extend_from_slice(&tables.0);
        out.extend_from_slice(&tables.1);
        out.extend_from_slice(&strings);
        out
    }

    pub const HEADER: &[u8] = b"Project-Id-Version: TheTaaJ\nContent-Type: text/plain; charset=UTF-8\nPlural-Forms: nplurals=2; plural=(n != 1);\n";

    fn german() -> Vec<u8> {
        build(
            &[
                (b"", HEADER),
                (b"Settings", "Einstellungen".as_bytes()),
                (b"Back", "Zurück".as_bytes()),
                (b"menu\x04Open", "Öffnen".as_bytes()),
                (b"{n} file\0{n} files", "{n} Datei\0{n} Dateien".as_bytes()),
                (b"Remove {name}?", "{name} entfernen?".as_bytes()),
                (b"%d of %s", "%d von %s".as_bytes()),
            ],
            false,
        )
    }

    #[test]
    fn lookups() {
        let data = german();
        let c = Catalogue::parse(&data).unwrap();
        assert_eq!((c.len(), c.refused), (6, 0));
        assert_eq!(c.get(None, "Settings", B), Some("Einstellungen"));
        assert_eq!(c.get(None, "Back", B), Some("Zurück"));
        assert_eq!(c.get(None, "Open", B), None, "only in its context");
        assert_eq!(c.get(Some("menu"), "Open", B), Some("Öffnen"));
        assert_eq!(c.get(Some("other"), "Open", B), None);
        assert_eq!(c.get(None, "{n} file", B), None, "a plural entry is not a singular one");
        assert_eq!(c.get_plural(None, "{n} file", "{n} files", 1, B), Some("{n} Datei"));
        assert_eq!(c.get_plural(None, "{n} file", "{n} files", 0, B), Some("{n} Dateien"));
        assert_eq!(c.get_plural(None, "Settings", "Settingss", 2, B), None);
        assert_eq!(c.get(None, "Missing", B), None);
        assert_eq!(c.get(None, "", B), None, "the header is not a message");
    }

    #[test]
    fn big_endian_files_read_the_same() {
        let data = build(&[(b"", HEADER), (b"Back", "Zurück".as_bytes())], true);
        assert_eq!(Catalogue::parse(&data).unwrap().get(None, "Back", B), Some("Zurück"));
    }

    #[test]
    fn refused_whole() {
        let good = german();
        let refusal = |data: &[u8]| Catalogue::parse(data).err();
        assert_eq!(refusal(&good[..27]), Some(Refusal::TooSmall));
        assert_eq!(refusal(&vec![0u8; FILE_MAX + 1]), Some(Refusal::TooBig));
        let mut bad = good.clone();
        bad[0] ^= 1;
        assert_eq!(refusal(&bad), Some(Refusal::Magic));
        let mut bad = good.clone();
        bad[6] = 1;
        assert_eq!(refusal(&bad), Some(Refusal::Revision));
        let mut minor = good.clone();
        minor[4] = 1;
        assert!(refusal(&minor).is_none(), "a minor revision is fine");
        let mut bad = good.clone();
        bad[8..12].copy_from_slice(&(STRINGS_MAX as u32 + 1).to_le_bytes());
        assert_eq!(refusal(&bad), Some(Refusal::TooManyStrings));
        let mut bad = good.clone();
        bad[8..12].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(refusal(&bad), Some(Refusal::OutsideTheFile));
        let mut bad = good.clone();
        bad[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(refusal(&bad), Some(Refusal::OutsideTheFile));
        // A string's length past the end, and its offset wrapping.
        let mut bad = good.clone();
        bad[28 + 8..28 + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(refusal(&bad), Some(Refusal::OutsideTheFile));
        let mut bad = good.clone();
        bad[28 + 12..28 + 16].copy_from_slice(&(u32::MAX - 1).to_le_bytes());
        assert_eq!(refusal(&bad), Some(Refusal::OutsideTheFile));
        // No NUL after a string: its length one shorter than its text.
        let mut bad = good.clone();
        let length = u32::from_le_bytes(bad[28 + 8..28 + 12].try_into().unwrap());
        bad[28 + 8..28 + 12].copy_from_slice(&(length - 1).to_le_bytes());
        assert_eq!(refusal(&bad), Some(Refusal::NoNul));
        // Out of order, and a duplicate.
        let header = (b"" as &[u8], HEADER);
        assert_eq!(refusal(&raw(&[header, (b"b", b"x"), (b"a", b"y")], false)), Some(Refusal::OutOfOrder));
        assert_eq!(refusal(&raw(&[header, (b"a", b"x"), (b"a\0as", b"y\0z")], false)), Some(Refusal::OutOfOrder), "the same key twice");
        assert_eq!(refusal(&raw(&[(b"a", b"x")], false)), Some(Refusal::NoHeader));
        assert_eq!(refusal(&raw(&[], false)), Some(Refusal::NoHeader));
        let latin = b"Content-Type: text/plain; charset=ISO-8859-1\n";
        assert_eq!(refusal(&build(&[(b"", latin), (b"a", b"b")], false)), Some(Refusal::Charset));
        assert_eq!(refusal(&build(&[(b"", b"Plural-Forms: nplurals=2; plural=n/;\n"), (b"a", b"b")], false)), Some(Refusal::PluralRule));
        assert!(refusal(&build(&[(b"", b"Project-Id-Version: x\n")], false)).is_none(), "no charset named: UTF-8");
        // A character across byte 13 of a header line (the review's
        // finding 1): sliced there, it panicked.
        assert!(refusal(&build(&[(b"", "Content-Typ\u{e9}: x\n".as_bytes())], false)).is_none());
        assert!(refusal(&build(&[(b"", "Content-Type\u{e9}: x\n".as_bytes())], false)).is_none());
    }

    #[test]
    fn entries_left_out() {
        let entries: &[(&[u8], &[u8])] = &[
            (b"", HEADER),
            (b"ok", b"gut"),
            (b"not utf8", b"\xff\xfe"),
            (b"\xffbad original", b"x"),
            (b"empty", b""),
            (b"control", b"a\x1b[2Jb"),
            (b"del", b"a\x7fb"),
            (b"c1", "a\u{9b}b".as_bytes()),
            (b"override", "a\u{202E}b".as_bytes()),
            (b"isolate", "a\u{2066}b".as_bytes()),
            (b"newline", b"a\nb"),
            (b"one\nline", b"eine\nZeile"),
            (b"mark", "\u{200F}x".as_bytes()),
            (b"forms\0formss", b"one"),
            (b"three\0threes", b"a\0b\0c"),
            (b"singular", b"a\0b"),
            (b"two\0plurals\0more", b"a\0b"),
            (b"%d item\0%d items", b"ein Ding\0%d Dinge"),
            (b"sep", "a\u{2028}b".as_bytes()),
            (b"bom", "\u{FEFF}b".as_bytes()),
            (b"tag", "a\u{E0041}".as_bytes()),
        ];
        let mut long = String::from("x");
        long.push_str(&"y".repeat(TRANSLATION_MAX));
        let mut with_long = entries.to_vec();
        with_long.push((b"long", long.as_bytes()));
        let data = build(&with_long, false);
        let c = Catalogue::parse(&data).unwrap();
        let kept: Vec<&str> = c.entries.iter().map(|e| e.key).collect();
        assert_eq!(kept, ["%d item", "mark", "ok", "one\nline"]);
        assert_eq!(c.refused, with_long.len() - 1 - kept.len());
        assert_eq!(c.get_plural(None, "%d item", "%d items", 1, P), Some("ein Ding"));
    }

    #[test]
    fn placeholders_are_checked_against_the_callers_strings() {
        let data = build(
            &[
                (b"", HEADER),
                (b"%s swapped %d", b"%d swapped %s"),
                (b"{name} gone", b"weg"),
                (b"70% done", "70 % erledigt".as_bytes()),
                (b"%d file\0%s files", "%d Datei\0%s Dateien".as_bytes()),
                (b"{n} page\0{n} pages", "eine Seite\0{n} Seiten".as_bytes()),
            ],
            false,
        );
        let c = Catalogue::parse(&data).unwrap();
        assert_eq!(c.refused, 0, "nothing is refused at load for its placeholders");
        assert_eq!(c.get(None, "%s swapped %d", P), None);
        assert_eq!(c.get(None, "%s swapped %d", B), Some("%d swapped %s"), "no braces: fine for Rust, which never gives it to printf");
        assert_eq!(c.get(None, "{name} gone", B), None);
        assert_eq!(c.get(None, "70% done", B), Some("70 % erledigt"), "finding 9: a Rust message is not printf's");
        assert_eq!(c.get(None, "70% done", P), None);
        // Finding 10: the catalogue's own plural original says %s; the
        // caller's says %d - the caller's is what printf is given.
        assert_eq!(c.get_plural(None, "%d file", "%d files", 2, P), None);
        assert_eq!(c.get_plural(None, "%d file", "%s files", 2, P), Some("%s Dateien"));
        assert_eq!(c.get_plural(None, "{n} page", "{n} pages", 1, B), Some("eine Seite"));
        assert_eq!(c.get_plural(None, "{n} page", "{n} pages", 5, B), Some("{n} Seiten"));
    }

    #[test]
    fn a_rule_pointing_past_the_forms_gives_none() {
        let data = build(&[(b"", b"Plural-Forms: nplurals=2; plural=n;\n"), (b"f\0fs", b"a\0b")], false);
        let c = Catalogue::parse(&data).unwrap();
        assert_eq!((c.get_plural(None, "f", "fs", 0, B), c.get_plural(None, "f", "fs", 1, B), c.get_plural(None, "f", "fs", 2, B)), (Some("a"), Some("b"), None));
    }

    #[test]
    fn the_hash_table_is_never_followed() {
        let mut data = german();
        data[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
        data[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Catalogue::parse(&data).unwrap().get(None, "Back", B), Some("Zurück"));
    }

    #[test]
    fn every_truncation_and_every_byte_flipped_never_panics() {
        let data = german();
        for end in 0..data.len() {
            let _ = Catalogue::parse(&data[..end]);
        }
        for at in 0..data.len() {
            for bit in 0..8 {
                let mut bad = data.clone();
                bad[at] ^= 1 << bit;
                if let Ok(c) = Catalogue::parse(&bad) {
                    for n in 0..4 {
                        let _ = c.get_plural(None, "{n} file", "{n} files", n, B);
                    }
                    let _ = c.get(Some("menu"), "Open", B);
                }
            }
        }
    }
}
