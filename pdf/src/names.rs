//! Glyph names and the simple fonts' encodings (ISO 32000-1, Annex D).
//!
//! `STANDARD_STRINGS` is CFF's table of standard strings 0-228 (Adobe
//! Technical Note #5176, Appendix A) - the ISOAdobe glyph set, the names
//! every Latin encoding uses - each with its Unicode value (from the
//! Adobe Glyph List). The expert strings after it (229-378) name small
//! capitals and old-style figures no PDF encoding uses; a CFF font's
//! charset naming one maps it to no character.

/// (name, Unicode) for SIDs 0 to 228.
pub const STANDARD_STRINGS: [(&str, u16); 229] = [
    (".notdef", 0), ("space", 0x20), ("exclam", 0x21), ("quotedbl", 0x22), ("numbersign", 0x23), ("dollar", 0x24),
    ("percent", 0x25), ("ampersand", 0x26), ("quoteright", 0x2019), ("parenleft", 0x28), ("parenright", 0x29),
    ("asterisk", 0x2A), ("plus", 0x2B), ("comma", 0x2C), ("hyphen", 0x2D), ("period", 0x2E), ("slash", 0x2F),
    ("zero", 0x30), ("one", 0x31), ("two", 0x32), ("three", 0x33), ("four", 0x34), ("five", 0x35), ("six", 0x36),
    ("seven", 0x37), ("eight", 0x38), ("nine", 0x39), ("colon", 0x3A), ("semicolon", 0x3B), ("less", 0x3C),
    ("equal", 0x3D), ("greater", 0x3E), ("question", 0x3F), ("at", 0x40),
    ("A", 0x41), ("B", 0x42), ("C", 0x43), ("D", 0x44), ("E", 0x45), ("F", 0x46), ("G", 0x47), ("H", 0x48), ("I", 0x49),
    ("J", 0x4A), ("K", 0x4B), ("L", 0x4C), ("M", 0x4D), ("N", 0x4E), ("O", 0x4F), ("P", 0x50), ("Q", 0x51), ("R", 0x52),
    ("S", 0x53), ("T", 0x54), ("U", 0x55), ("V", 0x56), ("W", 0x57), ("X", 0x58), ("Y", 0x59), ("Z", 0x5A),
    ("bracketleft", 0x5B), ("backslash", 0x5C), ("bracketright", 0x5D), ("asciicircum", 0x5E), ("underscore", 0x5F),
    ("quoteleft", 0x2018),
    ("a", 0x61), ("b", 0x62), ("c", 0x63), ("d", 0x64), ("e", 0x65), ("f", 0x66), ("g", 0x67), ("h", 0x68), ("i", 0x69),
    ("j", 0x6A), ("k", 0x6B), ("l", 0x6C), ("m", 0x6D), ("n", 0x6E), ("o", 0x6F), ("p", 0x70), ("q", 0x71), ("r", 0x72),
    ("s", 0x73), ("t", 0x74), ("u", 0x75), ("v", 0x76), ("w", 0x77), ("x", 0x78), ("y", 0x79), ("z", 0x7A),
    ("braceleft", 0x7B), ("bar", 0x7C), ("braceright", 0x7D), ("asciitilde", 0x7E),
    ("exclamdown", 0xA1), ("cent", 0xA2), ("sterling", 0xA3), ("fraction", 0x2044), ("yen", 0xA5), ("florin", 0x192),
    ("section", 0xA7), ("currency", 0xA4), ("quotesingle", 0x27), ("quotedblleft", 0x201C), ("guillemotleft", 0xAB),
    ("guilsinglleft", 0x2039), ("guilsinglright", 0x203A), ("fi", 0xFB01), ("fl", 0xFB02), ("endash", 0x2013),
    ("dagger", 0x2020), ("daggerdbl", 0x2021), ("periodcentered", 0xB7), ("paragraph", 0xB6), ("bullet", 0x2022),
    ("quotesinglbase", 0x201A), ("quotedblbase", 0x201E), ("quotedblright", 0x201D), ("guillemotright", 0xBB),
    ("ellipsis", 0x2026), ("perthousand", 0x2030), ("questiondown", 0xBF), ("grave", 0x60), ("acute", 0xB4),
    ("circumflex", 0x2C6), ("tilde", 0x2DC), ("macron", 0xAF), ("breve", 0x2D8), ("dotaccent", 0x2D9),
    ("dieresis", 0xA8), ("ring", 0x2DA), ("cedilla", 0xB8), ("hungarumlaut", 0x2DD), ("ogonek", 0x2DB),
    ("caron", 0x2C7), ("emdash", 0x2014), ("AE", 0xC6), ("ordfeminine", 0xAA), ("Lslash", 0x141), ("Oslash", 0xD8),
    ("OE", 0x152), ("ordmasculine", 0xBA), ("ae", 0xE6), ("dotlessi", 0x131), ("lslash", 0x142), ("oslash", 0xF8),
    ("oe", 0x153), ("germandbls", 0xDF), ("onesuperior", 0xB9), ("logicalnot", 0xAC), ("mu", 0xB5),
    ("trademark", 0x2122), ("Eth", 0xD0), ("onehalf", 0xBD), ("plusminus", 0xB1), ("Thorn", 0xDE),
    ("onequarter", 0xBC), ("divide", 0xF7), ("brokenbar", 0xA6), ("degree", 0xB0), ("thorn", 0xFE),
    ("threequarters", 0xBE), ("twosuperior", 0xB2), ("registered", 0xAE), ("minus", 0x2212), ("eth", 0xF0),
    ("multiply", 0xD7), ("threesuperior", 0xB3), ("copyright", 0xA9),
    ("Aacute", 0xC1), ("Acircumflex", 0xC2), ("Adieresis", 0xC4), ("Agrave", 0xC0), ("Aring", 0xC5), ("Atilde", 0xC3),
    ("Ccedilla", 0xC7), ("Eacute", 0xC9), ("Ecircumflex", 0xCA), ("Edieresis", 0xCB), ("Egrave", 0xC8),
    ("Iacute", 0xCD), ("Icircumflex", 0xCE), ("Idieresis", 0xCF), ("Igrave", 0xCC), ("Ntilde", 0xD1),
    ("Oacute", 0xD3), ("Ocircumflex", 0xD4), ("Odieresis", 0xD6), ("Ograve", 0xD2), ("Otilde", 0xD5),
    ("Scaron", 0x160), ("Uacute", 0xDA), ("Ucircumflex", 0xDB), ("Udieresis", 0xDC), ("Ugrave", 0xD9),
    ("Yacute", 0xDD), ("Ydieresis", 0x178), ("Zcaron", 0x17D),
    ("aacute", 0xE1), ("acircumflex", 0xE2), ("adieresis", 0xE4), ("agrave", 0xE0), ("aring", 0xE5), ("atilde", 0xE3),
    ("ccedilla", 0xE7), ("eacute", 0xE9), ("ecircumflex", 0xEA), ("edieresis", 0xEB), ("egrave", 0xE8),
    ("iacute", 0xED), ("icircumflex", 0xEE), ("idieresis", 0xEF), ("igrave", 0xEC), ("ntilde", 0xF1),
    ("oacute", 0xF3), ("ocircumflex", 0xF4), ("odieresis", 0xF6), ("ograve", 0xF2), ("otilde", 0xF5),
    ("scaron", 0x161), ("uacute", 0xFA), ("ucircumflex", 0xFB), ("udieresis", 0xFC), ("ugrave", 0xF9),
    ("yacute", 0xFD), ("ydieresis", 0xFF), ("zcaron", 0x17E),
];

/// A few names outside the standard strings that encodings and
/// `/Differences` use.
const MORE: [(&str, u16); 14] = [
    ("Euro", 0x20AC), ("nbspace", 0xA0), ("sfthyphen", 0xAD), ("ff", 0xFB00), ("ffi", 0xFB03), ("ffl", 0xFB04),
    ("dotlessj", 0x237), ("Delta", 0x2206), ("Omega", 0x2126), ("pi", 0x3C0), ("lozenge", 0x25CA),
    ("notequal", 0x2260), ("lessequal", 0x2264), ("greaterequal", 0x2265),
];

/// The Unicode value a glyph's name stands for: a standard name,
/// `uniXXXX`, `uXXXX[XX]`, or a name with a suffix (`a.sc`, `f_i` is
/// taken as its first part). None if unknown.
pub fn unicode_of(name: &[u8]) -> Option<char> {
    let name = core::str::from_utf8(name).ok()?;
    let base = name.split('.').next().unwrap_or(name);
    let base = base.split('_').next().unwrap_or(base);
    if let Some(&(_, u)) = STANDARD_STRINGS.iter().skip(1).chain(MORE.iter()).find(|(n, _)| *n == base) {
        return char::from_u32(u32::from(u));
    }
    let hex = |s: &str| u32::from_str_radix(s, 16).ok().and_then(char::from_u32);
    if let Some(h) = base.strip_prefix("uni") {
        if h.len() >= 4 {
            return hex(&h[..4]);
        }
    }
    if let Some(h) = base.strip_prefix('u') {
        if (4..=6).contains(&h.len()) {
            return hex(h);
        }
    }
    None
}

/// The standard name of a Unicode value, if it has one (for finding a
/// glyph by name in a CFF font).
pub fn name_of(c: char) -> Option<&'static str> {
    let u = c as u32;
    STANDARD_STRINGS.iter().skip(1).chain(MORE.iter()).find(|(_, v)| u32::from(*v) == u).map(|(n, _)| *n)
}

/// Which encoding a simple font starts from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Base {
    Standard,
    WinAnsi,
    MacRoman,
    /// The font program's own (a symbolic font's).
    Builtin,
}

/// Adobe's StandardEncoding: codes 0x80-0xFF as SIDs (0: none). Codes
/// below 0x80 are ASCII's but 0x27 (quoteright) and 0x60 (quoteleft).
const STANDARD_HIGH: [u8; 128] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, //
    0, 111, 112, 113, 114, 0, 115, 116, 117, 118, 119, 120, 121, 122, 0, 123, //
    0, 124, 125, 126, 127, 128, 129, 130, 131, 0, 132, 133, 0, 134, 135, 136, //
    137, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 138, 0, 139, 0, 0, 0, 0, 140, 141, 142, 143, 0, 0, 0, 0, //
    0, 144, 0, 0, 0, 145, 0, 0, 146, 147, 148, 149, 0, 0, 0, 0, //
];

/// Windows-1252's 0x80-0x9F (WinAnsiEncoding); 0: none.
const WIN_ANSI_80: [u16; 32] = [
    0x20AC, 0, 0x201A, 0x192, 0x201E, 0x2026, 0x2020, 0x2021, 0x2C6, 0x2030, 0x160, 0x2039, 0x152, 0, 0x17D, 0, //
    0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x2DC, 0x2122, 0x161, 0x203A, 0x153, 0, 0x17E, 0x178,
];

/// MacRomanEncoding's 0x80-0xFF.
const MAC_ROMAN_HIGH: [u16; 128] = [
    0xC4, 0xC5, 0xC7, 0xC9, 0xD1, 0xD6, 0xDC, 0xE1, 0xE0, 0xE2, 0xE4, 0xE3, 0xE5, 0xE7, 0xE9, 0xE8, //
    0xEA, 0xEB, 0xED, 0xEC, 0xEE, 0xEF, 0xF1, 0xF3, 0xF2, 0xF4, 0xF6, 0xF5, 0xFA, 0xF9, 0xFB, 0xFC, //
    0x2020, 0xB0, 0xA2, 0xA3, 0xA7, 0x2022, 0xB6, 0xDF, 0xAE, 0xA9, 0x2122, 0xB4, 0xA8, 0x2260, 0xC6, 0xD8, //
    0x221E, 0xB1, 0x2264, 0x2265, 0xA5, 0xB5, 0x2202, 0x2211, 0x220F, 0x3C0, 0x222B, 0xAA, 0xBA, 0x3A9, 0xE6, 0xF8, //
    0xBF, 0xA1, 0xAC, 0x221A, 0x192, 0x2248, 0x2206, 0xAB, 0xBB, 0x2026, 0xA0, 0xC0, 0xC3, 0xD5, 0x152, 0x153, //
    0x2013, 0x2014, 0x201C, 0x201D, 0x2018, 0x2019, 0xF7, 0x25CA, 0xFF, 0x178, 0x2044, 0x20AC, 0x2039, 0x203A, 0xFB01, 0xFB02, //
    0x2021, 0xB7, 0x201A, 0x201E, 0x2030, 0xC2, 0xCA, 0xC1, 0xCB, 0xC8, 0xCD, 0xCE, 0xCF, 0xCC, 0xD3, 0xD4, //
    0xF8FF, 0xD2, 0xDA, 0xDB, 0xD9, 0x131, 0x2C6, 0x2DC, 0xAF, 0x2D8, 0x2D9, 0x2DA, 0xB8, 0x2DD, 0x2DB, 0x2C7,
];

/// The character `code` stands for in `base`; None if none.
pub fn decode(base: Base, code: u8) -> Option<char> {
    let u: u32 = match base {
        Base::Standard | Base::Builtin => match code {
            0x27 => 0x2019,
            0x60 => 0x2018,
            0x20..=0x7E => u32::from(code),
            0x80.. => {
                let sid = STANDARD_HIGH[usize::from(code - 0x80)];
                if sid == 0 {
                    return None;
                }
                u32::from(STANDARD_STRINGS[usize::from(sid)].1)
            }
            _ => return None,
        },
        Base::WinAnsi => match code {
            0x80..=0x9F => u32::from(WIN_ANSI_80[usize::from(code - 0x80)]),
            // Unused codes show as bullets in WinAnsi (D.2, note 6).
            0x20..=0x7E | 0xA0..=0xFF => u32::from(code),
            _ => return None,
        },
        Base::MacRoman => match code {
            0x80.. => u32::from(MAC_ROMAN_HIGH[usize::from(code - 0x80)]),
            0x20..=0x7E => u32::from(code),
            _ => return None,
        },
    };
    (u != 0).then(|| char::from_u32(u)).flatten()
}

/// The glyph name of `code` in StandardEncoding (a CFF font's default).
pub fn standard_name(code: u8) -> Option<&'static str> {
    let sid = match code {
        0x20..=0x7E => code - 0x1F,
        0x80.. => STANDARD_HIGH[usize::from(code - 0x80)],
        _ => 0,
    };
    (sid != 0).then(|| STANDARD_STRINGS[usize::from(sid)].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_encodings() {
        assert_eq!(STANDARD_STRINGS[1].0, "space");
        assert_eq!(STANDARD_STRINGS[95].0, "asciitilde");
        assert_eq!(STANDARD_STRINGS[149].0, "germandbls");
        assert_eq!(STANDARD_STRINGS[228].0, "zcaron");
        assert_eq!(unicode_of(b"A"), Some('A'));
        assert_eq!(unicode_of(b"uni00E9"), Some('é'));
        assert_eq!(unicode_of(b"u1F600"), Some('😀'));
        assert_eq!(unicode_of(b"a.sc"), Some('a'));
        assert_eq!(unicode_of(b"fi"), Some('ﬁ'));
        assert_eq!(unicode_of(b"nonesuch"), None);
        assert_eq!(decode(Base::WinAnsi, 0x93), Some('“'));
        assert_eq!(decode(Base::WinAnsi, b'A'), Some('A'));
        assert_eq!(decode(Base::MacRoman, 0x8E), Some('é'));
        assert_eq!(decode(Base::Standard, 0x27), Some('’'));
        assert_eq!(decode(Base::Standard, 0xAE), Some('ﬁ'));
        assert_eq!(decode(Base::Standard, 0xFB), Some('ß'));
        assert_eq!(standard_name(b'A'), Some("A"));
        assert_eq!(standard_name(0xE1), Some("AE"));
        assert_eq!(name_of('é'), Some("eacute"));
    }
}
