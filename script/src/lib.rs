//! Writing systems (K117): what a character is to the drawing of text,
//! from the Unicode Character Database - with no machine in it.
//!
//! - How many cells a character takes (`cells`): Chinese, Japanese and
//!   Korean characters two, marks none; and whether it extends the
//!   cluster before it (`extends`) - an accent on its letter, a vowel
//!   sign on its consonant.
//! - `cluster`: text cut into the pieces drawn as one, each its cells.
//! - `bidi`: the Unicode Bidirectional Algorithm (UAX #9), so Hebrew and
//!   Arabic run right to left among text that runs left to right.
//! - `arabic`: Arabic's letters joined - each takes its initial, medial,
//!   final or isolated form from its neighbours, lam and alef one sign.
//! - The Indic categories (`indic`), for the shaper in `ttf::shape`.
//! - `properties`: general category, script, White_Space, Alphabetic -
//!   for the editor's patterns (`pattern`, edit-9).
//!
//! The tables (`tables.rs`) are written by tools/make-script-tables.py
//! from Unicode 16.0's own files.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod arabic;
pub mod bidi;
pub mod cluster;
pub mod properties;
pub mod words;
mod tables;

/// A character's class in the bidirectional algorithm (UAX #9, table 4).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Bidi {
    L, R, AL, EN, ES, ET, AN, CS, NSM, BN, B, S, WS, ON, LRE, LRO, RLE, RLO, PDF, LRI, RLI, FSI, PDI,
}

const BIDI_ALL: [Bidi; 23] = [
    Bidi::L, Bidi::R, Bidi::AL, Bidi::EN, Bidi::ES, Bidi::ET, Bidi::AN, Bidi::CS, Bidi::NSM, Bidi::BN, Bidi::B, Bidi::S,
    Bidi::WS, Bidi::ON, Bidi::LRE, Bidi::LRO, Bidi::RLE, Bidi::RLO, Bidi::PDF, Bidi::LRI, Bidi::RLI, Bidi::FSI, Bidi::PDI,
];

/// The value of `c` in a table of (first, last, value) ranges.
fn find(table: &[(u32, u32, u8)], c: u32) -> Option<u8> {
    let at = table.partition_point(|&(_, last, _)| last < c);
    table.get(at).filter(|&&(first, _, _)| first <= c).map(|&(_, _, value)| value)
}

/// `c`'s bidirectional class.
pub fn bidi_class(c: char) -> Bidi {
    find(tables::BIDI, c as u32).map_or(Bidi::L, |n| BIDI_ALL[n as usize])
}

fn kind(c: char) -> u8 {
    find(tables::KINDS, c as u32).unwrap_or(1)
}

/// How many cells of a grid `c` takes: 2 for East Asian Wide and
/// Fullwidth characters, 0 for marks that do not space and for format
/// characters, else 1. A control character is 0 (it is not drawn).
pub fn cells(c: char) -> usize {
    if (c as u32) < 0x20 || (0x7F..0xA0).contains(&(c as u32)) {
        return 0;
    }
    usize::from(kind(c) & 3)
}

/// Whether `c` belongs to the cluster before it: a mark, spacing or not
/// (an accent; Devanagari's vowel signs), a joiner, a variation selector.
pub fn extends(c: char) -> bool {
    kind(c) & 4 != 0
}

/// The character whose glyph is `c`'s mirrored ('(' for ')'), drawn in
/// text that runs right to left; `c` itself if it has none.
pub fn mirror(c: char) -> char {
    let table = tables::MIRROR;
    match table.binary_search_by_key(&(c as u32), |&(from, _)| from) {
        Ok(at) => char::from_u32(table[at].1).unwrap_or(c),
        Err(_) => c,
    }
}

/// A paired bracket: its pair, and whether it opens (rule N0).
pub fn bracket(c: char) -> Option<(char, bool)> {
    let table = tables::BRACKETS;
    let at = table.binary_search_by_key(&(c as u32), |&(from, _, _)| from).ok()?;
    Some((char::from_u32(table[at].1)?, table[at].2 == 1))
}

/// Arabic joining types (ArabicShaping.txt).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Joining {
    /// Joins neither side (most characters).
    None,
    /// Joins the character before it only (alef, dal, reh, waw).
    Right,
    /// Joins both sides.
    Dual,
    /// Joins both sides and does not change (tatweel, ZWJ).
    Causing,
    /// Joins the character after it only.
    Left,
    /// Transparent: marks, which the joining looks through.
    Transparent,
}

/// `c`'s joining type.
pub fn joining(c: char) -> Joining {
    match find(tables::JOINING, c as u32) {
        Some(1) => Joining::Right,
        Some(2) => Joining::Dual,
        Some(3) => Joining::Causing,
        Some(4) => Joining::Left,
        Some(5) => Joining::Transparent,
        _ => Joining::None,
    }
}

/// The Indic syllabic categories the shaper uses (IndicSyllabicCategory.txt).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Syllabic {
    Other,
    Avagraha,
    Bindu,
    Consonant,
    /// A consonant with no vowel of its own (Bengali's khanda ta).
    ConsonantDead,
    /// A consonant written as a mark after the base (Gurmukhi's yakash).
    ConsonantMedial,
    /// Where a consonant goes: the dotted circle, NBSP, a dash.
    Placeholder,
    /// A repha written before or after the base, as a letter of its own.
    Repha,
    /// A consonant written below or after the base (subjoined).
    ConsonantSubjoined,
    Joiner,
    NonJoiner,
    Nukta,
    Number,
    /// A killer: a virama, or a pure killer (Tamil's pulli is a virama).
    Virama,
    Visarga,
    VowelDependent,
    VowelIndependent,
    /// Marks that modify the syllable: tone marks, cantillation, ...
    Modifier,
}

/// Where a dependent vowel or a mark is written (IndicPositionalCategory.txt).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Position {
    None,
    Right,
    /// Before the consonant it follows in memory (Devanagari's i matra):
    /// the shaper moves it.
    Left,
    /// In two parts, one before and one after (Bengali's o).
    LeftAndRight,
    Top,
    Bottom,
    /// Any other combination of places; drawn where the font puts it.
    Other,
}

/// `c`'s Indic syllabic and positional categories; (Other, None) outside
/// U+0900-0DFF (Devanagari to Sinhala).
pub fn indic(c: char) -> (Syllabic, Position) {
    let code = c as u32;
    // ZWJ and ZWNJ, the dotted circle and NBSP take part in syllables.
    match code {
        0x200D => return (Syllabic::Joiner, Position::None),
        0x200C => return (Syllabic::NonJoiner, Position::None),
        0x25CC | 0x00A0 => return (Syllabic::Placeholder, Position::None),
        _ => {}
    }
    if !(tables::INDIC_FIRST..=tables::INDIC_LAST).contains(&code) {
        return (Syllabic::Other, Position::None);
    }
    let (syllabic, position) = tables::INDIC[(code - tables::INDIC_FIRST) as usize];
    // The generator's names (tools/make-script-tables.py, SYLLABIC and
    // POSITIONAL), folded into the ones the shaper tells apart.
    let syllabic = match syllabic {
        1 => Syllabic::Avagraha,
        2 => Syllabic::Bindu,
        5 | 8 | 17 => Syllabic::Consonant,
        6 => Syllabic::ConsonantDead,
        11 | 9 => Syllabic::ConsonantMedial,
        12 => Syllabic::Placeholder,
        13 | 16 => Syllabic::Repha,
        15 | 14 => Syllabic::ConsonantSubjoined,
        20 => Syllabic::Joiner,
        22 => Syllabic::NonJoiner,
        23 => Syllabic::Nukta,
        24 | 3 => Syllabic::Number,
        31 | 26 | 19 | 36 => Syllabic::Virama,
        32 => Syllabic::Visarga,
        34 => Syllabic::VowelDependent,
        35 | 33 => Syllabic::VowelIndependent,
        4 | 18 | 21 | 27 | 28 | 29 | 30 => Syllabic::Modifier,
        _ => Syllabic::Other,
    };
    let position = match position {
        0 => Position::None,
        1 => Position::Right,
        2 | 3 => Position::Left,
        4 => Position::LeftAndRight,
        5 => Position::Top,
        6 => Position::Bottom,
        _ => Position::Other,
    };
    (syllabic, position)
}

/// A dependent vowel that is written in two parts, as its two
/// (canonical decomposition: Bengali U+09CB is U+09C7 then U+09BE).
pub fn indic_split(c: char) -> Option<(char, char)> {
    let table = tables::INDIC_SPLIT;
    let at = table.binary_search_by_key(&(c as u32), |&(from, _, _)| from).ok()?;
    Some((char::from_u32(table[at].1)?, char::from_u32(table[at].2)?))
}

/// Which Indic script `c` is of, as the index of its 128-character
/// block from U+0900 (0 Devanagari, 1 Bengali, 2 Gurmukhi, 3 Gujarati,
/// 4 Oriya, 5 Tamil, 6 Telugu, 7 Kannada, 8 Malayalam, 9 Sinhala).
pub fn indic_script(c: char) -> Option<usize> {
    let code = c as u32;
    (tables::INDIC_FIRST..=tables::INDIC_LAST).contains(&code).then(|| ((code - tables::INDIC_FIRST) / 0x80) as usize)
}

/// An Arabic letter's presentation forms: isolated, final, initial,
/// medial (U+FB50-FEFF), 0 where there is none.
pub(crate) fn forms(c: char) -> Option<[u16; 4]> {
    let table = tables::FORMS;
    let at = table.binary_search_by_key(&(c as u32), |&(from, _)| from).ok()?;
    Some(table[at].1)
}

/// Which sides an Arabic presentation form (as `arabic::shape` gives)
/// joins: (the letter before it, the letter after it). Arabic is shown
/// right to left, so the first is its right side and the second its
/// left. None for anything else. A terminal's cell is wider than a
/// monospaced font's Arabic letter; the stroke that joins them is drawn
/// across the gap on these sides (K117).
pub fn joining_sides(c: char) -> Option<(bool, bool)> {
    let code = c as u32;
    if !(0xFB50..=0xFEFF).contains(&code) {
        return None;
    }
    if let Some(&(_, last, _)) = tables::LAM_ALEF.iter().find(|&&(_, _, l)| l == code) {
        return Some((last == 1, false));
    }
    tables::FORMS.iter().find_map(|(_, forms)| match forms.iter().position(|&f| u32::from(f) == code)? {
        0 => Some((false, false)),
        1 => Some((true, false)),
        2 => Some((false, true)),
        _ => Some((true, true)),
    })
}

/// Lam then `alef`: the ligature, isolated (`final` false) or final.
pub(crate) fn lam_alef(alef: char, last: bool) -> Option<char> {
    let form = u8::from(last);
    tables::LAM_ALEF.iter().find(|&&(a, f, _)| a == alef as u32 && f == form).and_then(|&(_, _, l)| char::from_u32(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sides_a_presentation_form_joins() {
        // Beh: isolated, final, initial, medial.
        assert_eq!(['\u{FE8F}', '\u{FE90}', '\u{FE91}', '\u{FE92}'].map(joining_sides), [Some((false, false)), Some((true, false)), Some((false, true)), Some((true, true))]);
        // Lam-alef, isolated and final; a letter not in a form; Latin.
        assert_eq!((joining_sides('\u{FEFB}'), joining_sides('\u{FEFC}')), (Some((false, false)), Some((true, false))));
        assert_eq!((joining_sides('\u{628}'), joining_sides('a')), (None, None));
    }

    #[test]
    fn cells_of_every_kind() {
        assert_eq!(cells('a'), 1);
        assert_eq!(cells('中'), 2, "a Han character is wide");
        assert_eq!(cells('あ'), 2);
        assert_eq!(cells('한'), 2, "a Hangul syllable");
        assert_eq!(cells('Ａ'), 2, "fullwidth");
        assert_eq!(cells('\u{0301}'), 0, "a combining accent");
        assert_eq!(cells('\u{094D}'), 0, "Devanagari's virama");
        assert_eq!(cells('\u{093F}'), 1, "a spacing vowel sign");
        assert_eq!(cells('\u{200D}'), 0, "ZWJ");
        assert_eq!(cells('\n'), 0);
        assert_eq!(cells('\u{9FFF}'), 2, "the Han block's unassigned are wide too");
        assert!(extends('\u{0301}') && extends('\u{093F}') && extends('\u{200D}') && !extends('a') && !extends('क'));
    }

    #[test]
    fn bidi_classes() {
        assert_eq!(bidi_class('a'), Bidi::L);
        assert_eq!(bidi_class('א'), Bidi::R);
        assert_eq!(bidi_class('ب'), Bidi::AL);
        assert_eq!(bidi_class('1'), Bidi::EN);
        assert_eq!(bidi_class('٣'), Bidi::AN);
        assert_eq!(bidi_class(' '), Bidi::WS);
        assert_eq!(bidi_class('\u{2067}'), Bidi::RLI);
        assert_eq!(bidi_class('\u{05FF}'), Bidi::R, "unassigned in Hebrew's block: R");
        assert_eq!(bidi_class('$'), Bidi::ET);
        assert_eq!(bidi_class('\u{20C5}'), Bidi::ET, "unassigned currency: ET");
    }

    #[test]
    fn joining_mirrors_and_brackets() {
        assert_eq!(joining('ب'), Joining::Dual);
        assert_eq!(joining('ا'), Joining::Right);
        assert_eq!(joining('\u{064E}'), Joining::Transparent, "fatha");
        assert_eq!(joining('a'), Joining::None);
        assert_eq!(mirror('('), ')');
        assert_eq!(mirror('a'), 'a');
        assert_eq!(bracket('['), Some((']', true)));
        assert_eq!(bracket(')'), Some(('(', false)));
    }

    #[test]
    fn indic_categories() {
        assert_eq!(indic('क'), (Syllabic::Consonant, Position::None));
        assert_eq!(indic('\u{094D}').0, Syllabic::Virama);
        assert_eq!(indic('\u{093F}'), (Syllabic::VowelDependent, Position::Left), "i matra, before");
        assert_eq!(indic('\u{093E}'), (Syllabic::VowelDependent, Position::Right));
        assert_eq!(indic('\u{093C}').0, Syllabic::Nukta);
        assert_eq!(indic('\u{0902}').0, Syllabic::Bindu);
        assert_eq!(indic('अ').0, Syllabic::VowelIndependent);
        assert_eq!(indic('\u{09CB}').1, Position::LeftAndRight);
        assert_eq!(indic_split('\u{09CB}'), Some(('\u{09C7}', '\u{09BE}')));
        assert_eq!(indic_split('\u{0BCA}'), Some(('\u{0BC6}', '\u{0BBE}')), "Tamil's o");
        assert_eq!(indic_script('த'), Some(5));
        assert_eq!(indic('a'), (Syllabic::Other, Position::None));
    }
}

/// Unicode's own tests, a sample of them (tests/), read here.
#[cfg(test)]
mod tests_data {
    use crate::bidi;
    use alloc::vec::Vec;

    const SAMPLE: &str = include_str!("../tests/bidi-character-sample.txt");

    /// BidiCharacterTest's fields: the characters; the paragraph's
    /// direction asked for (0 left to right, 1 right to left, 2 found);
    /// its level; each character's level (x if removed); the order shown.
    pub fn run_character_tests() -> (usize, usize) {
        let (mut passed, mut total) = (0, 0);
        // Under Miri (the big-endian tests), every 25th: it is slow there.
        let every = if cfg!(miri) { 25 } else { 1 };
        for line in SAMPLE.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).step_by(every) {
            let fields: Vec<&str> = line.split(';').collect();
            let chars: Vec<char> = fields[0].split_whitespace().map(|h| char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap()).collect();
            let direction = match fields[1] {
                "0" => Some(0),
                "1" => Some(1),
                _ => None,
            };
            let levels = bidi::levels(&chars, direction);
            let line_levels = levels.line(0, chars.len());
            let got: Vec<String> = (0..chars.len()).map(|n| if levels.removed[n] { "x".into() } else { line_levels[n].to_string() }).collect();
            let want: Vec<&str> = fields[3].split_whitespace().collect();
            let order: Vec<String> = levels.visual(0, chars.len()).iter().map(|n| n.to_string()).collect();
            let want_order: Vec<&str> = fields[4].split_whitespace().collect();
            total += 1;
            if levels.paragraph.to_string() == fields[2] && got == want && order == want_order {
                passed += 1;
            } else if total - passed <= 5 {
                eprintln!("failed: {line}\n  got level {} levels {:?} order {:?}", levels.paragraph, got, order);
            }
        }
        (passed, total)
    }
}
