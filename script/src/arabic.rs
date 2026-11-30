//! Arabic's letters joined (Unicode's chapter 9.2): each letter takes
//! the form its neighbours ask for - initial, medial, final or isolated
//! - as one of the presentation forms of U+FB50-FEFF, which a font that
//! has them draws joined with no shaping tables of its own. Lam then
//! alef is one sign, the lam-alef ligature.
//!
//! Marks (fatha, shadda, ...) are transparent: the joining looks through
//! them. The text is in memory order; the forms do not depend on the
//! direction it is shown in.

use crate::{forms, joining, lam_alef, Joining};
use alloc::vec::Vec;

/// A character as drawn: its form, and whether it went into the one
/// before it (an alef in a lam-alef: drawn with the lam, nothing alone).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shaped {
    pub c: char,
    pub joined: bool,
}

fn joins_after(j: Joining) -> bool {
    matches!(j, Joining::Dual | Joining::Left | Joining::Causing)
}

fn joins_before(j: Joining) -> bool {
    matches!(j, Joining::Dual | Joining::Right | Joining::Causing)
}

const LAM: char = '\u{0644}';

/// `text`'s characters in their joined forms, one for one.
pub fn shape(text: &[char]) -> Vec<Shaped> {
    let types: Vec<Joining> = text.iter().map(|&c| joining(c)).collect();
    let mut out: Vec<Shaped> = text.iter().map(|&c| Shaped { c, joined: false }).collect();
    // The letter before and after each, looking through marks.
    let neighbour = |from: usize, forward: bool| -> Option<usize> {
        let mut n = from;
        loop {
            n = if forward { n.checked_add(1).filter(|&n| n < text.len())? } else { n.checked_sub(1)? };
            if types[n] != Joining::Transparent {
                return Some(n);
            }
        }
    };
    let mut n = 0;
    while n < text.len() {
        let here = types[n];
        if matches!(here, Joining::None | Joining::Transparent) {
            n += 1;
            continue;
        }
        let before = neighbour(n, false).is_some_and(|p| joins_after(types[p]) && !out[p].joined) && joins_before(here);
        let next = neighbour(n, true);
        // Lam and an alef after it: the ligature, final if the lam is
        // joined to what is before it.
        if text[n] == LAM {
            if let Some(alef) = next.and_then(|a| lam_alef(text[a], before).map(|l| (a, l))) {
                out[n].c = alef.1;
                out[alef.0].joined = true;
                n += 1;
                continue;
            }
        }
        let after = joins_after(here) && next.is_some_and(|a| joins_before(types[a]));
        if let Some(forms) = forms(text[n]) {
            // isolated, final, initial, medial; a form the letter has not
            // falls back to one with fewer joins.
            let want = match (before, after) {
                (true, true) => [3, 1, 0],
                (true, false) => [1, 0, 0],
                (false, true) => [2, 0, 0],
                (false, false) => [0, 0, 0],
            };
            if let Some(&form) = want.iter().find(|&&w| forms[w] != 0) {
                out[n].c = char::from_u32(u32::from(forms[form])).unwrap_or(text[n]);
            }
        }
        n += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forms_of(text: &str) -> Vec<u32> {
        let chars: Vec<char> = text.chars().collect();
        shape(&chars).iter().map(|s| s.c as u32).collect()
    }

    #[test]
    fn letters_take_the_forms_their_neighbours_ask_for() {
        // beh alone; beh beh beh: initial, medial, final.
        assert_eq!(forms_of("ب"), vec![0xFE8F]);
        assert_eq!(forms_of("ببب"), vec![0xFE91, 0xFE92, 0xFE90]);
        // alef joins only what is before it: beh alef beh = initial,
        // final, isolated.
        assert_eq!(forms_of("باب"), vec![0xFE91, 0xFE8E, 0xFE8F]);
        // A space breaks the joining.
        assert_eq!(forms_of("ب ب"), vec![0xFE8F, 0x20, 0xFE8F]);
    }

    #[test]
    fn marks_are_looked_through() {
        // beh, fatha, beh: initial, the mark, final.
        assert_eq!(forms_of("ب\u{064E}ب"), vec![0xFE91, 0x064E, 0xFE90]);
    }

    #[test]
    fn lam_alef_is_one_sign() {
        let chars: Vec<char> = "لا".chars().collect();
        let shaped = shape(&chars);
        assert_eq!(shaped[0].c, '\u{FEFB}', "isolated lam-alef");
        assert!(shaped[1].joined);
        // After a joining letter: the final form.
        assert_eq!(forms_of("بلا")[..2], [0xFE91, 0xFEFC]);
    }

    #[test]
    fn persian_letters_too() {
        // peh (U+067E) in Forms-A, between two behs.
        assert_eq!(forms_of("بپب")[1], 0xFB59);
    }
}
