//! A character's Unicode properties, for patterns (pattern/, edit-9):
//! its general category, its script, White_Space and Alphabetic - from
//! the same generated tables as the rest of this crate (`tables.rs`,
//! tools/make-script-tables.py, Unicode 16.0), so there is one copy of
//! the data and one version of Unicode.

use crate::tables;

/// The value of `c` in a table of (first, last, value) ranges.
fn find(table: &[(u32, u32, u8)], c: char) -> Option<u8> {
    let c = c as u32;
    let at = table.partition_point(|&(_, last, _)| last < c);
    table.get(at).filter(|&&(first, _, _)| first <= c).map(|&(_, _, value)| value)
}

fn within(table: &[(u32, u32)], c: char) -> bool {
    let c = c as u32;
    let at = table.partition_point(|&(_, last)| last < c);
    table.get(at).is_some_and(|&(first, _)| first <= c)
}

/// `c`'s general category: an index of `CATEGORIES` (0, Cn, if it is
/// not assigned).
pub fn category(c: char) -> u8 {
    find(tables::CATEGORY, c).unwrap_or(0)
}

/// The general categories' short names ("Lu", "Nd", ...), by index.
pub fn category_name(index: u8) -> &'static str {
    tables::CATEGORIES.get(usize::from(index)).copied().unwrap_or("Cn")
}

/// The categories a name stands for, a bit per category index: a
/// category ("Lu"), a group of them by its letter ("L") or its long name
/// ("Letter"), "LC" (cased letters). Short names as the UCD writes them;
/// long ones in any case, '_', '-' and ' ' left out.
pub fn categories_named(name: &str) -> Option<u32> {
    let mut mask = 0u32;
    if let Some(index) = tables::CATEGORIES.iter().position(|&n| n == name) {
        return Some(1 << index);
    }
    let group = match name {
        "L" | "M" | "N" | "P" | "S" | "Z" | "C" => name.as_bytes()[0],
        "LC" => {
            for n in ["Lu", "Ll", "Lt"] {
                mask |= categories_named(n)?;
            }
            return Some(mask);
        }
        _ => {
            const LONG: [(&str, u8); 7] = [("letter", b'L'), ("mark", b'M'), ("number", b'N'), ("punctuation", b'P'), ("symbol", b'S'), ("separator", b'Z'), ("other", b'C')];
            LONG.iter().find(|(long, _)| loose_eq(long, name))?.1
        }
    };
    for (index, n) in tables::CATEGORIES.iter().enumerate() {
        if n.as_bytes()[0] == group {
            mask |= 1 << index;
        }
    }
    Some(mask)
}

/// `c`'s script: an index of the script names (0, Unknown, if none).
pub fn script(c: char) -> u8 {
    find(tables::SCRIPT, c).unwrap_or(0)
}

/// The script's name ("Latin", "Devanagari", ...), by index.
pub fn script_name(index: u8) -> &'static str {
    tables::SCRIPT_NAMES.get(usize::from(index)).copied().unwrap_or("Unknown")
}

/// A script by its name (Scripts.txt's: "Latin", "Old_Italic"), in any
/// case, '_', '-' and ' ' left out ("old italic").
pub fn script_named(name: &str) -> Option<u8> {
    tables::SCRIPT_NAMES.iter().position(|n| loose_eq(n, name)).map(|at| at as u8)
}

/// White_Space (PropList.txt): what `\s` matches.
pub fn is_white_space(c: char) -> bool {
    within(tables::WHITE_SPACE, c)
}

/// Alphabetic (letters, letter numbers, and the vowel signs and other
/// marks that are part of a word in their script).
pub fn is_alphabetic(c: char) -> bool {
    within(tables::ALPHABETIC, c)
}

/// A decimal digit, of any script (Nd): what `\d` matches.
pub fn is_digit(c: char) -> bool {
    category_name(category(c)) == "Nd"
}

/// A word's character, as UTS #18 (Unicode regular expressions, annex C)
/// has `\w`: Alphabetic, marks, decimal digits, connector punctuation
/// ('_'), and the joiners.
pub fn is_word(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    is_alphabetic(c) || matches!(category_name(category(c)), "Mn" | "Mc" | "Me" | "Nd" | "Pc") || c == '\u{200C}' || c == '\u{200D}'
}

/// Equal names, case, '_', '-' and ' ' aside (UAX #44's loose matching).
fn loose_eq(a: &str, b: &str) -> bool {
    let keep = |c: &char| !matches!(c, '_' | '-' | ' ');
    a.chars().filter(keep).map(|c| c.to_ascii_lowercase()).eq(b.chars().filter(keep).map(|c| c.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_and_scripts_from_the_tables() {
        assert_eq!(category_name(category('A')), "Lu");
        assert_eq!(category_name(category('é')), "Ll");
        assert_eq!(category_name(category('\u{0915}')), "Lo"); // Devanagari KA
        assert_eq!(category_name(category('\u{093F}')), "Mc"); // its vowel sign I
        assert_eq!(category_name(category('\u{0967}')), "Nd"); // Devanagari 1
        assert_eq!(category_name(category('\u{0378}')), "Cn"); // unassigned
        assert_eq!(category_name(category('\u{4E00}')), "Lo"); // in a First/Last range
        assert_eq!(script_name(script('a')), "Latin");
        assert_eq!(script_name(script('\u{0915}')), "Devanagari");
        assert_eq!(script_name(script('\u{4E00}')), "Han");
        assert_eq!(script_name(script('1')), "Common");
        assert_eq!(script_name(script('\u{0301}')), "Inherited");
        assert_eq!(script_name(script('\u{0378}')), "Unknown");
        assert_eq!(script_named("old italic").map(script_name), Some("Old_Italic"));
        assert_eq!(script_named("DEVANAGARI").map(script_name), Some("Devanagari"));
        assert_eq!(script_named("Klingon"), None);
        let letters = categories_named("L").unwrap();
        assert_eq!(letters.count_ones(), 5);
        assert_eq!(categories_named("Letter"), Some(letters));
        assert_eq!(categories_named("LC").unwrap().count_ones(), 3);
        assert_eq!(categories_named("Nd"), Some(1 << category('7')));
        assert_eq!(categories_named("Q"), None);
    }

    #[test]
    fn properties_for_patterns() {
        for c in [' ', '\t', '\u{A0}', '\u{2003}', '\u{3000}', '\u{2028}'] {
            assert!(is_white_space(c), "{c:?}");
        }
        assert!(!is_white_space('\u{200B}'));
        assert!(is_alphabetic('é') && is_alphabetic('\u{093F}') && is_alphabetic('\u{2160}'));
        assert!(!is_alphabetic('1') && !is_alphabetic('_'));
        assert!(is_digit('\u{0967}') && is_digit('٣') && !is_digit('\u{2160}') && !is_digit('½'));
        for c in ['a', 'Z', '_', '9', 'é', '\u{0915}', '\u{094D}', '\u{0967}', '\u{0301}', '\u{200D}', '\u{4E00}'] {
            assert!(is_word(c), "{c:?}");
        }
        for c in [' ', '-', '.', '\u{A0}', '€', '½'] {
            assert!(!is_word(c), "{c:?}");
        }
    }

    /// Every table is sorted, its ranges apart and not empty: what the
    /// binary searches need.
    #[test]
    fn the_tables_are_sorted() {
        for table in [tables::CATEGORY, tables::SCRIPT] {
            assert!(table.windows(2).all(|w| w[0].1 < w[1].0) && table.iter().all(|r| r.0 <= r.1));
        }
        for table in [tables::WHITE_SPACE, tables::ALPHABETIC] {
            assert!(table.windows(2).all(|w| w[0].1 < w[1].0) && table.iter().all(|r| r.0 <= r.1));
        }
        assert!(tables::SCRIPT_NAMES.len() <= 256 && tables::CATEGORIES.len() <= 32);
    }
}
