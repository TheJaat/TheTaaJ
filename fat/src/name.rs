//! Names: the long names VFAT keeps in UTF-16, beside the 8.3 short
//! names FAT itself has.
//!
//! A name that is already a short name - at most 8 characters, a dot
//! and at most 3, in capitals, digits and the few signs allowed - is
//! kept as one. Any other gets a long name, and a short name made of it
//! ("Read Me.txt" is README~1.TXT) for systems that know only those.
//! Names are compared without regard to case, as FAT's are everywhere.

use alloc::string::String;
use alloc::vec::Vec;

/// A long name's most UTF-16 units.
pub const LONG_MAX: usize = 255;

/// Code page 437's upper half: what a short name's bytes past ASCII are.
const CP437: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç',
    'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å',
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù',
    'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ',
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º',
    '¿', '⌐', '¬', '½', '¼', '¡', '«', '»',
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖',
    '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐',
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟',
    '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧',
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫',
    '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ',
    'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩',
    '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈',
    '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];

/// Characters a short name may have besides capitals and digits.
const SHORT_SIGNS: &[u8] = b"!#$%&'()-@^_`{}~";

fn short_char(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || SHORT_SIGNS.contains(&c)
}

/// Whether a long name can be: not empty, not "." or "..", no control
/// characters or `"*/:<>?\|`, not ending in a dot or a blank (Windows
/// takes those away), and at most 255 UTF-16 units.
pub fn valid_long(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && !name.chars().any(|c| (c as u32) < 0x20 || c == '\u{7F}' || "\"*/:<>?\\|".contains(c))
        && name.encode_utf16().count() <= LONG_MAX
}

/// The 11 bytes of a short name, if `name` is one exactly (so needs no
/// long name): "README.TXT" is `README  TXT`.
pub fn exact_short(name: &str) -> Option<[u8; 11]> {
    let bytes = name.as_bytes();
    let (base, ext) = match name.rfind('.') {
        Some(dot) => (&bytes[..dot], &bytes[dot + 1..]),
        None => (bytes, &bytes[..0]),
    };
    if base.is_empty() || base.len() > 8 || ext.len() > 3 || (name.contains('.') && ext.is_empty()) {
        return None;
    }
    if !base.iter().chain(ext).all(|&c| short_char(c)) {
        return None;
    }
    let mut short = [b' '; 11];
    short[..base.len()].copy_from_slice(base);
    short[8..8 + ext.len()].copy_from_slice(ext);
    Some(short)
}

/// A short name made of a long one, before its "~N": the base's first
/// characters and the extension's, in capitals, each character that
/// cannot be in a short name an underscore. Blanks and dots but the
/// last are left out.
pub fn short_basis(name: &str) -> (Vec<u8>, Vec<u8>) {
    let (base, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot + 1..]),
        _ => (name, ""),
    };
    let convert = |part: &str, most: usize| -> Vec<u8> {
        part.chars()
            .filter(|&c| c != ' ' && c != '.')
            .map(|c| {
                // In capitals by the same table as long names are
                // compared by; none past ASCII has one in it, so those
                // stay underscores.
                let c = if (c as u32) < 0x10000 { char::from_u32(u32::from(upper(c as u16))).unwrap_or(c) } else { c };
                if c.is_ascii() && short_char(c as u8) { c as u8 } else { b'_' }
            })
            .take(most)
            .collect()
    };
    let mut base = convert(base, 8);
    if base.is_empty() {
        base.push(b'_');
    }
    (base, convert(ext, 3))
}

/// The short name "BASE~N.EXT", for the Nth try.
pub fn numbered(base: &[u8], ext: &[u8], n: u32) -> [u8; 11] {
    let mut tail = [0u8; 8];
    let mut digits = 0;
    let mut m = n;
    while m > 0 {
        tail[7 - digits] = b'0' + (m % 10) as u8;
        m /= 10;
        digits += 1;
    }
    let keep = base.len().min(8 - 1 - digits);
    let mut short = [b' '; 11];
    short[..keep].copy_from_slice(&base[..keep]);
    short[keep] = b'~';
    short[keep + 1..keep + 1 + digits].copy_from_slice(&tail[8 - digits..]);
    short[8..8 + ext.len()].copy_from_slice(ext);
    short
}

/// The checksum of a short name that each of its long name's entries
/// carries.
pub fn checksum(short: &[u8; 11]) -> u8 {
    short.iter().fold(0u8, |sum, &c| (sum >> 1 | sum << 7).wrapping_add(c))
}

/// A short name as text: "README.TXT"; in small letters where the
/// entry's flags say so (Windows NT keeps "readme.txt" that way).
pub fn short_text(short: &[u8; 11], flags: u8) -> String {
    fn part(text: &mut String, bytes: &[u8], lower: bool, first: bool) {
        for (n, &c) in bytes.iter().enumerate() {
            // 0x05 stands for 0xE5 as a first byte (0xE5 means "deleted").
            let c = if first && n == 0 && c == 0x05 { 0xE5 } else { c };
            let c = if lower { c.to_ascii_lowercase() } else { c };
            // Bytes past ASCII are in the code page DOS left: 437's, as
            // Linux reads them unless told otherwise.
            text.push(if c < 0x80 { char::from(c) } else { CP437[usize::from(c - 0x80)] });
        }
    }
    let mut text = String::new();
    let base_end = short[..8].iter().rposition(|&c| c != b' ').map_or(0, |at| at + 1);
    part(&mut text, &short[..base_end], flags & 0x08 != 0, true);
    let ext_end = short[8..].iter().rposition(|&c| c != b' ').map_or(0, |at| at + 1);
    if ext_end > 0 {
        text.push('.');
        part(&mut text, &short[8..8 + ext_end], flags & 0x10 != 0, false);
    }
    text
}

/// A UTF-16 unit's capital, as Windows compares FAT's long names:
/// NTFS's default up-case table (`upcase.rs`), one unit to one - "ä" is
/// "Ä", "ß" stays "ß" (it has no capital of one unit).
pub fn upper(unit: u16) -> u16 {
    let runs = &crate::upcase::RUNS;
    // The last run starting at or before the unit: runs do not overlap.
    let at = runs.partition_point(|&(first, _, _, _)| first <= unit);
    if at == 0 {
        return unit;
    }
    let (first, count, delta, step) = runs[at - 1];
    let n = unit - first;
    if n % u16::from(step) != 0 || n / u16::from(step) >= count {
        return unit;
    }
    (i32::from(unit) + delta) as u16
}

/// A name in capitals, as FAT compares it: the key two names that are
/// one name on FAT share.
pub fn fold(name: &str) -> String {
    let units: Vec<u16> = name.encode_utf16().map(upper).collect();
    from_utf16(&units)
}

/// Whether two names are the same name on FAT: equal unit for unit in
/// capitals, by `upper` (fat-case-1; before, ASCII letters only, so that
/// "Ä.TXT" and "ä.txt" could both be made, which Windows reads as one).
pub fn same(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.encode_utf16(), b.encode_utf16());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if upper(x) == upper(y) => {}
            _ => return false,
        }
    }
}

/// The UTF-16 of a long name.
pub fn utf16(name: &str) -> Vec<u16> {
    name.encode_utf16().collect()
}

/// A long name from its UTF-16: a unit that is half of a pair alone
/// becomes U+FFFD.
pub fn from_utf16(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}')).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(c: char) -> char {
        char::from_u32(u32::from(upper(c as u16))).unwrap()
    }

    #[test]
    fn capitals_as_windows_compares_fat_names() {
        // ASCII, Latin-1, past it; Greek; Cyrillic.
        for (small, capital) in [('a', 'A'), ('z', 'Z'), ('ä', 'Ä'), ('é', 'É'), ('ø', 'Ø'), ('ÿ', 'Ÿ'), ('ā', 'Ā'), ('ł', 'Ł'), ('α', 'Α'), ('ω', 'Ω'), ('ά', 'Ά'), ('а', 'А'), ('я', 'Я'), ('ё', 'Ё'), ('ж', 'Ж')] {
            assert_eq!(up(small), capital, "{small}");
            assert_eq!(up(capital), capital, "{capital} stays");
        }
        // No capital of one unit: itself.
        for c in ['ß', '1', '.', ' ', '_', 'ς', '中', 'ﬁ'] {
            assert_eq!(up(c), c, "{c}");
        }
        assert_eq!(upper(0xFFFF), 0xFFFF);
        assert_eq!(upper(0), 0);
        assert!(same("Ä.TXT", "ä.txt"));
        assert!(same("Привет", "ПРИВЕТ"));
        assert!(same("Ωμέγα", "ΩΜΈΓΑ"));
        assert!(!same("straße", "STRASSE"), "ß is not SS: one unit to one");
        assert!(same("straße", "STRAßE"));
        assert!(!same("ä", "a"));
        assert!(!same("ab", "a"));
        assert_eq!(fold("Mixed Ä.txt"), "MIXED Ä.TXT");
        // A pair (an emoji) is two units, each its own capital.
        assert!(same("😀a", "😀A"));
    }

    #[test]
    fn the_table_is_ordered_and_its_runs_apart() {
        let runs = &crate::upcase::RUNS;
        for pair in runs.windows(2) {
            let (first, count, _, step) = pair[0];
            let last = u32::from(first) + (u32::from(count) - 1) * u32::from(step);
            assert!(last < u32::from(pair[1].0), "{pair:?}");
        }
        // Every capital is a unit; nothing maps to a surrogate.
        for unit in 0..=u16::MAX {
            let capital = upper(unit);
            assert!(!(0xD800..0xE000).contains(&capital) || capital == unit, "{unit:#x}");
        }
    }

    #[test]
    fn exact_short_names_need_no_long_name() {
        assert_eq!(&exact_short("README.TXT").unwrap(), b"README  TXT");
        assert_eq!(&exact_short("A").unwrap(), b"A          ");
        assert_eq!(&exact_short("KERNEL").unwrap(), b"KERNEL     ");
        for name in ["readme.txt", "README.TEXT", "TOOLONGNAME", "A B", ".X", "X.", "A.B.C", "Ä"] {
            assert!(exact_short(name).is_none(), "{name}");
        }
    }

    #[test]
    fn short_names_made_of_long_ones() {
        let (base, ext) = short_basis("Read Me.txt");
        assert_eq!((&base[..], &ext[..]), (&b"README"[..], &b"TXT"[..]));
        assert_eq!(&numbered(&base, &ext, 1), b"README~1TXT");
        let (base, ext) = short_basis("a very long name.tar.gz");
        assert_eq!(&numbered(&base, &ext, 1), b"AVERYL~1GZ ");
        assert_eq!(&numbered(&base, &ext, 12), b"AVERY~12GZ ");
        let (base, ext) = short_basis(".profile");
        assert_eq!(&numbered(&base, &ext, 1), b"PROFIL~1   ");
        let (base, _) = short_basis("café+x");
        assert_eq!(&base, b"CAF__X");
    }

    #[test]
    fn checksums() {
        // Worked by hand from the specification's rotate-and-add; that
        // other systems agree, tools/fat-check.sh shows (mtools reads
        // the long names written here, and these read theirs).
        assert_eq!(checksum(b"README~1TXT"), 0x6B);
        assert_eq!(checksum(b"           "), 0xF7);
    }

    #[test]
    fn long_names() {
        assert!(valid_long("Read Me.txt"));
        assert!(valid_long("ünïcødé"));
        for name in ["", ".", "..", "a/b", "a:b", "a*", "end.", "end ", "tab\t"] {
            assert!(!valid_long(name), "{name:?}");
        }
        assert!(!valid_long(&"x".repeat(256)));
        assert!(valid_long(&"x".repeat(255)));
        assert_eq!(from_utf16(&utf16("ünïcødé 🙂")), "ünïcødé 🙂");
        assert!(same("Read Me.TXT", "read me.txt"));
        // One name to Windows, so one to this too (fat-case-1).
        assert!(same("Ä", "ä"));
        assert_eq!(short_text(b"README  TXT", 0), "README.TXT");
        assert_eq!(short_text(b"README  TXT", 0x18), "readme.txt");
        assert_eq!(short_text(b"NOEXT      ", 0), "NOEXT");
        assert_eq!(short_text(b"\x9AN\x8BC    TXT", 0), "ÜNïC.TXT");
    }
}
