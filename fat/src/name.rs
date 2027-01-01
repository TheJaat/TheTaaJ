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

/// A character as a short name's byte, in capitals: ASCII's capitals,
/// digits and signs, and code page 437's upper half - the OEM code page
/// Windows writes short names in by default (fat-short-1: "Ä" is 0x8E).
/// None for what a short name cannot hold.
pub fn oem(c: char) -> Option<u8> {
    let c = if (c as u32) < 0x10000 { char::from_u32(u32::from(upper(c as u16))).unwrap_or(c) } else { c };
    if c.is_ascii() {
        return short_char(c as u8).then_some(c as u8);
    }
    CP437.iter().position(|&x| x == c).map(|at| 0x80 + at as u8)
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

/// A short name with Windows NT's case flags (byte 12 of the entry:
/// 0x08 the base in small letters, 0x10 the extension), if `name` is one
/// that way and so needs no long name: "kernel.elf" is `KERNEL  ELF`
/// with 0x18, "EFI" `EFI` with 0. Each part all small letters or all
/// capitals (and ASCII): "Kernel" is neither, and needs a long name.
/// What mtools and Windows write (selfbuild-6: the EFI partition made
/// on TheTaaJ is the host's mkfs.fat and mcopy, byte for byte); the
/// file service asks for it with `Volume::set_case_flags`.
pub fn cased_short(name: &str) -> Option<([u8; 11], u8)> {
    if !name.is_ascii() {
        return None;
    }
    let short = exact_short(&name.to_ascii_uppercase())?;
    let (base, ext) = match name.rfind('.') {
        Some(dot) => (&name[..dot], &name[dot + 1..]),
        None => (name, ""),
    };
    let case = |part: &str, flag: u8| -> Option<u8> {
        let small = part.bytes().any(|c| c.is_ascii_lowercase());
        let capital = part.bytes().any(|c| c.is_ascii_uppercase());
        match (small, capital) {
            (true, true) => None,
            (true, false) => Some(flag),
            _ => Some(0),
        }
    };
    Some((short, case(base, 0x08)? | case(ext, 0x10)?))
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
        // In capitals by the table long names are compared by, then in
        // code page 437; what is in neither, an underscore.
        part.chars().filter(|&c| c != ' ' && c != '.').map(|c| oem(c).unwrap_or(b'_')).take(most).collect()
    };
    let mut base = convert(base, 8);
    if base.is_empty() {
        base.push(b'_');
    }
    // 0xE5 first means "deleted": 0x05 stands for it.
    if base[0] == 0xE5 {
        base[0] = 0x05;
    }
    (base, convert(ext, 3))
}

/// The short name a long one is, with nothing lost: at most 8
/// characters, a dot and at most 3, each one a short name can hold in
/// capitals (code page 437's included) - "äpfel.txt" is ÄPFEL.TXT, with
/// no "~1", as Windows makes it. None if anything would be left out,
/// changed to an underscore or cut.
pub fn lossless_short(name: &str) -> Option<[u8; 11]> {
    let (base, ext) = match name.rfind('.') {
        Some(dot) => (&name[..dot], &name[dot + 1..]),
        None => (name, ""),
    };
    if base.is_empty() || base.contains('.') || (name.contains('.') && ext.is_empty()) {
        return None;
    }
    let (base_bytes, ext_bytes) = short_basis(name);
    if base.chars().count() != base_bytes.len() || ext.chars().count() != ext_bytes.len() || base_bytes.len() > 8 {
        return None;
    }
    if !base.chars().chain(ext.chars()).all(|c| oem(c).is_some()) {
        return None;
    }
    let mut short = [b' '; 11];
    short[..base_bytes.len()].copy_from_slice(&base_bytes);
    short[8..8 + ext_bytes.len()].copy_from_slice(&ext_bytes);
    Some(short)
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
            // Bytes past ASCII are in the code page DOS left: 437's, as
            // Linux reads them unless told otherwise.
            let c = if c < 0x80 { char::from(c) } else { CP437[usize::from(c - 0x80)] };
            // In small letters where the flags say: past ASCII too
            // (fat-short-1: mtools' "äpfel.txt" is ÄPFEL.TXT, so marked),
            // where the small letter is one character.
            let c = if lower {
                let mut small = c.to_lowercase();
                match (small.next(), small.next()) {
                    (Some(one), None) => one,
                    _ => c,
                }
            } else {
                c
            };
            text.push(c);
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
    fn case_flags_as_mtools_writes_them() {
        assert_eq!(cased_short("kernel.elf"), Some((*b"KERNEL  ELF", 0x18)));
        assert_eq!(cased_short("kernel"), Some((*b"KERNEL     ", 0x08)));
        assert_eq!(cased_short("BOOTX64.EFI"), Some((*b"BOOTX64 EFI", 0)));
        assert_eq!(cased_short("README.txt"), Some((*b"README  TXT", 0x10)));
        assert_eq!(cased_short("menu.CFG"), Some((*b"MENU    CFG", 0x08)));
        assert_eq!(cased_short("123.c"), Some((*b"123     C  ", 0x10)));
        for name in ["Kernel", "kernel.Elf", "kernel.elf.sig", "a b", "äpfel", "toolongname"] {
            assert!(cased_short(name).is_none(), "{name}");
        }
        for (name, flags) in [("kernel.elf", 0x18), ("kernel", 0x08), ("README.txt", 0x10)] {
            assert_eq!(short_text(&cased_short(name).unwrap().0, flags), name);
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
        assert_eq!(&base, b"CAF\x90_X", "é is É, 0x90 in 437; + is not a short name's");
    }

    #[test]
    fn short_names_past_ascii_are_in_code_page_437() {
        // In capitals first, then 437: ä Ä 0x8E, é É 0x90, ü Ü 0x9A, ñ Ñ
        // 0xA5; ß (no capital of one unit) 0xE1; Æ 0x92.
        for (c, byte) in [('ä', 0x8E), ('Ä', 0x8E), ('é', 0x90), ('ü', 0x9A), ('ñ', 0xA5), ('ß', 0xE1), ('æ', 0x92), ('Ω', 0xEA), ('ω', 0xEA), ('a', b'A'), ('7', b'7'), ('~', b'~')] {
            assert_eq!(oem(c), Some(byte), "{c}");
        }
        // Not in 437, or not in a short name: none, so an underscore.
        for c in ['â', 'ł', 'Ψ', 'α', 'Я', '中', '😀', '+', ' ', '.'] {
            assert_eq!(oem(c), None, "{c}");
        }
        assert_eq!(&lossless_short("äpfel.txt").unwrap(), b"\x8EPFEL   TXT");
        assert_eq!(&lossless_short("Readme.Txt").unwrap(), b"README  TXT");
        assert_eq!(&lossless_short("ß").unwrap(), b"\xE1          ");
        for name in ["äpfel und birnen.txt", "längername.txt", "a.text", "a.b.c", "x+y", "Ψmega", ".profile", "trail."] {
            assert_eq!(lossless_short(name), None, "{name}");
        }
        let (base, ext) = short_basis("ölgemälde schön.jpeg");
        assert_eq!(&numbered(&base, &ext, 1), b"\x99LGEM\x8E~1JPE");
        // Read back: 437's bytes as their characters.
        assert_eq!(short_text(b"\x8EPFEL   TXT", 0), "ÄPFEL.TXT");
        assert_eq!(short_text(b"\x99LGEM\x8E~1JPE", 0), "ÖLGEMÄ~1.JPE");
        assert_eq!(short_text(b"\x05BC        ", 0), "σBC", "0x05 first is 0xE5");
        // NT's flags for small letters: past ASCII too.
        assert_eq!(short_text(b"\x8EPFEL   TXT", 0x18), "äpfel.txt");
        assert_eq!(short_text(b"\x99L      \x90\x8E ", 0x10), "ÖL.éä");
    }

    /// The table, against Python's own cp437 codec (where python3 is).
    #[test]
    fn the_code_page_is_python_s_cp437() {
        let Ok(out) = std::process::Command::new("python3")
            .args(["-I", "-c", "import sys; sys.stdout.buffer.write(bytes(range(128, 256)).decode('cp437').encode('utf-8'))"])
            .output()
        else {
            std::eprintln!("skipped: python3 is not here (sudo apt install python3): code page 437 not checked against it");
            return;
        };
        let theirs: Vec<char> = String::from_utf8(out.stdout).unwrap().chars().collect();
        assert_eq!(theirs.len(), 128);
        for (n, (&ours, &theirs)) in CP437.iter().zip(&theirs).enumerate() {
            assert_eq!(ours, theirs, "byte {:#x}", 0x80 + n);
        }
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
