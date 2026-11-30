//! Text cut into clusters: what is drawn as one, in one place - a letter
//! and its accents, a consonant and its vowel signs, a whole Indic
//! syllable (consonants joined by a virama are one conjunct), a Hangul
//! syllable's jamo. Each takes the cells its characters take (a wide
//! character two, a mark none), and at least one.

use crate::{cells, extends, indic, indic_script, Syllabic};
use alloc::vec::Vec;

/// Characters `start..end` of a text, and the cells they take.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cluster {
    pub start: usize,
    pub end: usize,
    pub cells: usize,
}

/// Whether `c`, after `before`, is in the same cluster.
pub fn continues(before: char, c: char) -> bool {
    if extends(c) || before == '\u{200D}' {
        return true;
    }
    // A consonant after a virama: one syllable, of one script.
    let consonant = matches!(indic(c).0, Syllabic::Consonant | Syllabic::ConsonantDead | Syllabic::Repha | Syllabic::ConsonantSubjoined);
    consonant && indic(before).0 == Syllabic::Virama && indic_script(before) == indic_script(c)
}

/// Where the cluster that starts at `start` ends.
pub fn end(text: &[char], start: usize) -> usize {
    let mut end = start + 1;
    while end < text.len() && continues(text[end - 1], text[end]) {
        end += 1;
    }
    end.min(text.len())
}

/// The cells `text[start..end]` take: at least one.
pub fn width(text: &[char]) -> usize {
    text.iter().map(|&c| cells(c)).sum::<usize>().max(1)
}

/// All of `text`'s clusters, in order.
pub fn clusters(text: &[char]) -> Vec<Cluster> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let end = end(text, start);
        out.push(Cluster { start, end, cells: width(&text[start..end]) });
        start = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str) -> Vec<(String, usize)> {
        let chars: Vec<char> = text.chars().collect();
        clusters(&chars).iter().map(|c| (chars[c.start..c.end].iter().collect(), c.cells)).collect()
    }

    #[test]
    fn letters_and_their_marks() {
        assert_eq!(cut("ab"), vec![("a".into(), 1), ("b".into(), 1)]);
        assert_eq!(cut("e\u{301}x"), vec![("e\u{301}".into(), 1), ("x".into(), 1)]);
        assert_eq!(cut("中a"), vec![("中".into(), 2), ("a".into(), 1)]);
    }

    #[test]
    fn indic_syllables_are_one() {
        // क्षि: ka, virama, ssa, i - one syllable of three cells (ka, ssa
        // and the spacing i).
        assert_eq!(cut("क्षि"), vec![("क्षि".into(), 3)]);
        assert_eq!(cut("नमस्ते"), vec![("न".into(), 1), ("म".into(), 1), ("स्ते".into(), 2)]);
        // A virama then a letter of another script: two.
        assert_eq!(cut("क्a").len(), 2);
        // Tamil: a consonant and its vowel sign.
        assert_eq!(cut("தமிழ்"), vec![("த".into(), 1), ("மி".into(), 2), ("ழ்".into(), 1)]);
    }

    #[test]
    fn a_lone_mark_still_takes_a_cell() {
        assert_eq!(cut("\u{301}"), vec![("\u{301}".into(), 1)]);
    }
}
