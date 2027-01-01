//! imedict (K234): the input methods' big dictionary, read from the
//! disk - readings to the characters written for them.
//!
//! ime-1's pinyin offers a few characters for a few hundred syllables,
//! ime-6's kanji a few hundred words, both written into the program
//! (`input::ime`, `input::kanji`); "the big dictionary, on the disk and
//! read by `ime`, is a later step" (ime-6). This is that step's data
//! and its reader. The file is made from Unicode's Unihan database by
//! `tools/mkimedict` (data/unihan.imedict, Unicode License V3):
//!
//! - **pinyin**: every character of the Table of General Standard
//!   Chinese Characters (2013, 8105 of them: Unihan's kTGHZ2013) by its
//!   readings without tones, as typed ("lü" as "lv"); the commonest
//!   first, by Unihan's kHanyuPinlu counts for that reading, then by
//!   strokes;
//! - **kana**: the Jōyō kanji (kJoyoKanji, 2136) by their readings
//!   (kJapanese), on readings too in hiragana - as the kana method
//!   composes them; by strokes;
//! - **hangul**: the hanja for education (kKoreanEducationHanja, 1800)
//!   by their readings (kHangul); by strokes.
//!
//! Each kept only if the disk's CJK font has it (the generator checks).
//! One character a reading, not words: Unihan has no words. Turning a
//! whole phrase into kanji needs a word dictionary (SKK's, Mozc's) with
//! grammar; that is not here.
//!
//! The format, UTF-8 text, so that it can be read and diffed:
//!
//! ```text
//! imedict 1
//! # comments
//! @pinyin
//! zhong<TAB>中种重众钟…
//! @kana
//! …
//! ```
//!
//! A section's lines are sorted by their readings' bytes, each reading
//! once: `Section::get` is a binary search. The reader takes nothing on
//! trust: a line out of order, a reading twice, a line with no tab or
//! no characters, a section twice - the file is refused, not half used.

#![no_std]

extern crate alloc;

/// The Japanese word dictionary and the sentence's cut into words
/// (k234-k232-rest-1).
pub mod words;

use alloc::vec::Vec;

/// The first line.
pub const MAGIC: &str = "imedict 1";

/// The sections there are, by the methods that read them.
pub const PINYIN: &str = "pinyin";
pub const KANA: &str = "kana";
pub const HANGUL: &str = "hangul";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not "imedict 1" first.
    NotADictionary,
    /// Line `n` (from 1) is not a reading, a tab and characters.
    Malformed(usize),
    /// Line `n`'s reading is not after the one before it.
    OutOfOrder(usize),
    /// Line `n` names a section there already was.
    SectionTwice(usize),
    /// Line `n` is an entry before any section.
    NoSection(usize),
}

/// One method's readings.
pub struct Section<'a> {
    pub name: &'a str,
    entries: Vec<(&'a str, &'a str)>,
}

impl<'a> Section<'a> {
    /// The characters written for `reading`, commonest first.
    pub fn get(&self, reading: &str) -> Option<&'a str> {
        self.entries.binary_search_by(|(r, _)| r.as_bytes().cmp(reading.as_bytes())).ok().map(|n| self.entries[n].1)
    }

    /// The longest reading `letters` begins with, its length in bytes
    /// and its characters: what pinyin offers for a syllable typed with
    /// more after it.
    pub fn longest_prefix(&self, letters: &str) -> Option<(usize, &'a str)> {
        (1..=letters.len()).rev().filter(|&n| letters.is_char_boundary(n)).find_map(|n| self.get(&letters[..n]).map(|found| (n, found)))
    }

    /// Whether some reading begins with `letters` (so typing more may
    /// find one).
    pub fn has_prefix(&self, letters: &str) -> bool {
        let n = self.entries.partition_point(|(r, _)| r.as_bytes() < letters.as_bytes());
        self.entries.get(n).is_some_and(|(r, _)| r.starts_with(letters))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> impl Iterator<Item = (&'a str, &'a str)> + '_ {
        self.entries.iter().copied()
    }
}

pub struct Dictionary<'a> {
    sections: Vec<Section<'a>>,
}

impl<'a> Dictionary<'a> {
    pub fn parse(text: &'a str) -> Result<Dictionary<'a>, Error> {
        let mut lines = text.split('\n');
        if lines.next().map(|l| l.trim_end_matches('\r')) != Some(MAGIC) {
            return Err(Error::NotADictionary);
        }
        let mut sections: Vec<Section<'a>> = Vec::new();
        for (index, line) in lines.enumerate() {
            let number = index + 2;
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('@') {
                if name.is_empty() || name.contains(char::is_whitespace) {
                    return Err(Error::Malformed(number));
                }
                if sections.iter().any(|s| s.name == name) {
                    return Err(Error::SectionTwice(number));
                }
                sections.push(Section { name, entries: Vec::new() });
                continue;
            }
            let Some(section) = sections.last_mut() else { return Err(Error::NoSection(number)) };
            let Some((reading, characters)) = line.split_once('\t') else { return Err(Error::Malformed(number)) };
            if reading.is_empty() || characters.is_empty() || characters.contains('\t') || reading.contains(char::is_whitespace) {
                return Err(Error::Malformed(number));
            }
            if section.entries.last().is_some_and(|(before, _)| before.as_bytes() >= reading.as_bytes()) {
                return Err(Error::OutOfOrder(number));
            }
            section.entries.push((reading, characters));
        }
        Ok(Dictionary { sections })
    }

    pub fn section(&self, name: &str) -> Option<&Section<'a>> {
        self.sections.iter().find(|s| s.name == name)
    }
}

/// A pinyin reading as typed: tones taken off, "ü" as "v" (as pinyin
/// keyboards type it), lower case. None if it has anything else.
pub fn toneless(reading: &str) -> Option<alloc::string::String> {
    let mut out = alloc::string::String::with_capacity(reading.len());
    for c in reading.chars() {
        let plain = match c {
            'a'..='z' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            'ā' | 'á' | 'ǎ' | 'à' => 'a',
            'ē' | 'é' | 'ě' | 'è' | 'ê' | 'ế' | 'ề' => 'e',
            'ī' | 'í' | 'ǐ' | 'ì' => 'i',
            'ō' | 'ó' | 'ǒ' | 'ò' => 'o',
            'ū' | 'ú' | 'ǔ' | 'ù' => 'u',
            'ü' | 'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' => 'v',
            'ń' | 'ň' | 'ǹ' => 'n',
            'ḿ' => 'm',
            // Combining marks (a tone on ê, m or n written so).
            '\u{300}'..='\u{36f}' => continue,
            _ => return None,
        };
        out.push(plain);
    }
    (!out.is_empty()).then_some(out)
}

/// Katakana as hiragana (on readings as the kana method composes them);
/// other characters as they are.
pub fn hiragana(text: &str) -> alloc::string::String {
    text.chars().map(|c| if ('\u{30A1}'..='\u{30F6}').contains(&c) { char::from_u32(c as u32 - 0x60).unwrap_or(c) } else { c }).collect()
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    const SMALL: &str = "imedict 1\n# a test\n@pinyin\nzhong\t中种重\nzhongguo\tx\nzhou\t周州\n\n@kana\nなか\t中仲\n";

    #[test]
    fn readings_are_found() {
        let d = Dictionary::parse(SMALL).unwrap();
        let p = d.section(PINYIN).unwrap();
        assert_eq!(p.get("zhong"), Some("中种重"));
        assert_eq!(p.get("zho"), None);
        assert_eq!(p.get("zhouu"), None);
        assert_eq!(p.longest_prefix("zhongwen"), Some((5, "中种重")));
        assert_eq!(p.longest_prefix("zhongguoren"), Some((8, "x")));
        assert_eq!(p.longest_prefix("ab"), None);
        assert!(p.has_prefix("zho") && p.has_prefix("zhou") && !p.has_prefix("zhu"));
        assert_eq!(p.len(), 3);
        assert_eq!(d.section(KANA).unwrap().get("なか"), Some("中仲"));
        assert!(d.section(HANGUL).is_none());
        // Not on a character boundary: no panic.
        assert_eq!(d.section(KANA).unwrap().longest_prefix("なかま"), Some(("なか".len(), "中仲")));
    }

    #[test]
    fn a_wrong_file_is_refused() {
        assert_eq!(Dictionary::parse("imedict 2\n").err(), Some(Error::NotADictionary));
        assert_eq!(Dictionary::parse("").err(), Some(Error::NotADictionary));
        assert_eq!(Dictionary::parse("imedict 1\nzhong\t中\n").err(), Some(Error::NoSection(2)));
        assert_eq!(Dictionary::parse("imedict 1\n@pinyin\nzhou\t周\nzhong\t中\n").err(), Some(Error::OutOfOrder(4)));
        assert_eq!(Dictionary::parse("imedict 1\n@pinyin\nzhong\t周\nzhong\t中\n").err(), Some(Error::OutOfOrder(4)));
        assert_eq!(Dictionary::parse("imedict 1\n@pinyin\nzhong 中\n").err(), Some(Error::Malformed(3)));
        assert_eq!(Dictionary::parse("imedict 1\n@pinyin\nzhong\t\n").err(), Some(Error::Malformed(3)));
        assert_eq!(Dictionary::parse("imedict 1\n@pinyin\n@pinyin\n").err(), Some(Error::SectionTwice(3)));
        assert_eq!(Dictionary::parse("imedict 1\n@\n").err(), Some(Error::Malformed(2)));
        // Windows line ends read as well.
        assert!(Dictionary::parse("imedict 1\r\n@pinyin\r\nzhong\t中\r\n").unwrap().section(PINYIN).unwrap().get("zhong") == Some("中"));
    }

    #[test]
    fn pinyin_loses_its_tones_and_kana_its_katakana() {
        assert_eq!(toneless("zhōng").as_deref(), Some("zhong"));
        assert_eq!(toneless("lǚ").as_deref(), Some("lv"));
        assert_eq!(toneless("nǚ").as_deref(), Some("nv"));
        assert_eq!(toneless("ê̄").as_deref(), Some("e"));
        assert_eq!(toneless("ḿ").as_deref(), Some("m"));
        assert_eq!(toneless("zhōng guó"), None);
        assert_eq!(toneless(""), None);
        assert_eq!(hiragana("チュウ"), "ちゅう");
        assert_eq!(hiragana("なか"), "なか");
        assert_eq!(hiragana("ヴ"), "ゔ");
    }

    /// The dictionary the tree carries, if made: it parses, has the
    /// three sections, and the commonest characters come first.
    #[test]
    fn the_trees_dictionary_reads() {
        let text = include_str!("../data/unihan.imedict");
        let d = Dictionary::parse(text).unwrap();
        let p = d.section(PINYIN).unwrap();
        // Toneless syllables: about 400 in all.
        assert!(p.len() > 380, "{} pinyin readings", p.len());
        assert!(p.get("zhong").unwrap().starts_with('中'));
        assert!(p.get("de").unwrap().starts_with('的'));
        assert!(p.get("shi").unwrap().starts_with('是'));
        assert!(p.get("lv").unwrap().contains('绿'));
        assert!(p.get("ni").unwrap().contains('你'));
        let k = d.section(KANA).unwrap();
        assert!(k.get("なか").unwrap().contains('中'));
        assert!(k.get("ちゅう").unwrap().contains('中'));
        assert!(k.get("にち").unwrap().contains('日'));
        let h = d.section(HANGUL).unwrap();
        assert!(h.get("중").unwrap().contains('中'));
        assert!(h.get("국").unwrap().contains('國'));
        // Each character once a reading.
        for name in [PINYIN, KANA, HANGUL] {
            for (reading, characters) in d.section(name).unwrap().entries() {
                let mut seen: std::vec::Vec<char> = characters.chars().collect();
                let all = seen.len();
                seen.sort_unstable();
                seen.dedup();
                assert_eq!(seen.len(), all, "{name} {reading}: a character twice");
            }
        }
    }
}
