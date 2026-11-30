//! The Unicode Bidirectional Algorithm (UAX #9, Unicode 16.0), for one
//! paragraph: each character's embedding level - even runs left to
//! right, odd right to left - and the order a line of them is shown in.
//!
//! All of it: the explicit embeddings, overrides and isolates (X1-X10),
//! the weak types (W1-W7), paired brackets (N0), the neutrals (N1, N2),
//! the implicit levels (I1, I2), and a line's reordering (L1, L2). It is
//! checked against Unicode's own BidiCharacterTest.txt (tests/).
//!
//! The characters X9 removes - embedding controls and boundary neutrals
//! - get the level of the character before them (or the paragraph's),
//! so a caller can treat every character alike; `removed` says which.

use crate::{bidi_class, bracket, Bidi};
use alloc::vec;
use alloc::vec::Vec;

/// Deepest embedding (BD2).
const MAX_DEPTH: u8 = 125;

/// One paragraph's levels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Levels {
    /// The paragraph's level: 0 left to right, 1 right to left.
    pub paragraph: u8,
    /// Each character's level.
    pub levels: Vec<u8>,
    /// The characters rule X9 took out (they are not shown, and have
    /// the level of the character before them).
    pub removed: Vec<bool>,
    classes: Vec<Bidi>,
}

/// The paragraph's direction: from its first strong character (P2, P3)
/// if `direction` is None, else 0 (left to right) or 1.
pub fn levels(text: &[char], direction: Option<u8>) -> Levels {
    let original: Vec<Bidi> = text.iter().map(|&c| bidi_class(c)).collect();
    let paragraph = direction.unwrap_or_else(|| first_strong(&original, 0, original.len()).unwrap_or(0));
    let mut run = Run { text, original: &original, classes: original.clone(), levels: vec![paragraph; text.len()], removed: vec![false; text.len()] };
    run.explicit(paragraph);
    for sequence in run.sequences(paragraph) {
        run.resolve(&sequence);
    }
    // Removed characters take the level before them (or the paragraph's).
    let mut last = paragraph;
    for n in 0..text.len() {
        if run.removed[n] {
            run.levels[n] = last;
        } else {
            last = run.levels[n];
        }
    }
    Levels { paragraph, levels: run.levels, removed: run.removed, classes: original }
}

/// P2: the first L, R or AL, skipping what is between an isolate
/// initiator and its matching PDI; Some(0) for L, Some(1) for R or AL.
fn first_strong(classes: &[Bidi], from: usize, to: usize) -> Option<u8> {
    let mut isolates = 0usize;
    for &class in &classes[from..to] {
        match class {
            Bidi::LRI | Bidi::RLI | Bidi::FSI => isolates += 1,
            Bidi::PDI if isolates > 0 => isolates -= 1,
            Bidi::PDI => {}
            Bidi::L if isolates == 0 => return Some(0),
            Bidi::R | Bidi::AL if isolates == 0 => return Some(1),
            _ => {}
        }
    }
    None
}

/// Where the isolate initiator at `at` is matched by a PDI (BD9).
fn matching_pdi(classes: &[Bidi], at: usize) -> Option<usize> {
    let mut depth = 1usize;
    for (n, &class) in classes.iter().enumerate().skip(at + 1) {
        match class {
            Bidi::LRI | Bidi::RLI | Bidi::FSI => depth += 1,
            Bidi::PDI => {
                depth -= 1;
                if depth == 0 {
                    return Some(n);
                }
            }
            Bidi::B => return None,
            _ => {}
        }
    }
    None
}

struct Run<'a> {
    text: &'a [char],
    original: &'a [Bidi],
    classes: Vec<Bidi>,
    levels: Vec<u8>,
    removed: Vec<bool>,
}

#[derive(Clone, Copy)]
struct Status {
    level: u8,
    override_: Option<Bidi>,
    isolate: bool,
}

/// An isolating run sequence (BD13): the characters' places, in order,
/// and the types before and after it.
struct Sequence {
    places: Vec<usize>,
    sos: Bidi,
    eos: Bidi,
    level: u8,
}

fn strong_of(level: u8) -> Bidi {
    if level % 2 == 0 { Bidi::L } else { Bidi::R }
}

impl Run<'_> {
    /// X1-X8: the explicit levels.
    fn explicit(&mut self, paragraph: u8) {
        let mut stack: Vec<Status> = vec![Status { level: paragraph, override_: None, isolate: false }];
        let (mut overflow_isolates, mut overflow_embeddings, mut valid_isolates) = (0usize, 0usize, 0usize);
        for n in 0..self.text.len() {
            let class = self.original[n];
            let top = *stack.last().unwrap();
            let next_level = |odd: bool| if odd { (top.level + 1) | 1 } else { (top.level + 2) & !1 };
            match class {
                Bidi::RLE | Bidi::LRE | Bidi::RLO | Bidi::LRO => {
                    let level = next_level(matches!(class, Bidi::RLE | Bidi::RLO));
                    self.levels[n] = top.level;
                    if level <= MAX_DEPTH && overflow_isolates == 0 && overflow_embeddings == 0 {
                        let override_ = match class {
                            Bidi::RLO => Some(Bidi::R),
                            Bidi::LRO => Some(Bidi::L),
                            _ => None,
                        };
                        stack.push(Status { level, override_, isolate: false });
                    } else if overflow_isolates == 0 {
                        overflow_embeddings += 1;
                    }
                    self.removed[n] = true;
                }
                Bidi::RLI | Bidi::LRI | Bidi::FSI => {
                    self.levels[n] = top.level;
                    if let Some(over) = top.override_ {
                        self.classes[n] = over;
                    }
                    let odd = match class {
                        Bidi::RLI => true,
                        Bidi::LRI => false,
                        _ => {
                            let end = matching_pdi(self.original, n).unwrap_or(self.text.len());
                            first_strong(self.original, n + 1, end) == Some(1)
                        }
                    };
                    let level = next_level(odd);
                    if level <= MAX_DEPTH && overflow_isolates == 0 && overflow_embeddings == 0 {
                        valid_isolates += 1;
                        stack.push(Status { level, override_: None, isolate: true });
                    } else {
                        overflow_isolates += 1;
                    }
                }
                Bidi::PDI => {
                    if overflow_isolates > 0 {
                        overflow_isolates -= 1;
                    } else if valid_isolates > 0 {
                        overflow_embeddings = 0;
                        while !stack.last().unwrap().isolate {
                            stack.pop();
                        }
                        stack.pop();
                        valid_isolates -= 1;
                    }
                    let top = *stack.last().unwrap();
                    self.levels[n] = top.level;
                    if let Some(over) = top.override_ {
                        self.classes[n] = over;
                    }
                }
                Bidi::PDF => {
                    if overflow_isolates > 0 {
                    } else if overflow_embeddings > 0 {
                        overflow_embeddings -= 1;
                    } else if !top.isolate && stack.len() >= 2 {
                        stack.pop();
                    }
                    self.levels[n] = top.level;
                    self.removed[n] = true;
                }
                Bidi::B => {
                    self.levels[n] = paragraph;
                }
                Bidi::BN => {
                    self.levels[n] = top.level;
                    self.removed[n] = true;
                }
                _ => {
                    self.levels[n] = top.level;
                    if let Some(over) = top.override_ {
                        self.classes[n] = over;
                    }
                }
            }
        }
    }

    /// X10: the isolating run sequences, from the level runs of what X9
    /// left.
    fn sequences(&self, paragraph: u8) -> Vec<Sequence> {
        // Level runs, over the characters not removed.
        let mut runs: Vec<Vec<usize>> = Vec::new();
        let mut last_level = None;
        for n in 0..self.text.len() {
            if self.removed[n] {
                continue;
            }
            if last_level == Some(self.levels[n]) {
                runs.last_mut().unwrap().push(n);
            } else {
                runs.push(vec![n]);
                last_level = Some(self.levels[n]);
            }
        }
        // Join a run that ends with an isolate initiator to the one that
        // starts with its matching PDI.
        let is_initiator = |n: usize| matches!(self.original[n], Bidi::LRI | Bidi::RLI | Bidi::FSI);
        let mut used = vec![false; runs.len()];
        let mut sequences = Vec::new();
        for start in 0..runs.len() {
            if used[start] {
                continue;
            }
            // A run that starts with a PDI matched to an initiator is
            // joined from that initiator's sequence.
            let first = runs[start][0];
            if self.original[first] == Bidi::PDI && self.matched_initiator(first).is_some() {
                continue;
            }
            let mut places = Vec::new();
            let mut at = start;
            loop {
                used[at] = true;
                places.extend_from_slice(&runs[at]);
                let last = *runs[at].last().unwrap();
                if !is_initiator(last) {
                    break;
                }
                let Some(pdi) = matching_pdi(self.original, last) else { break };
                match runs.iter().position(|run| run[0] == pdi) {
                    Some(next) => at = next,
                    None => break,
                }
            }
            let (first, last) = (places[0], *places.last().unwrap());
            let level = self.levels[first];
            // sos and eos: the higher of this level and the one beside
            // it (the paragraph's past the ends, and after an isolate
            // initiator with no match).
            let before = (0..first).rev().find(|&n| !self.removed[n]).map_or(paragraph, |n| self.levels[n]);
            let after = if is_initiator(last) && matching_pdi(self.original, last).is_none() {
                paragraph
            } else if is_initiator(last) {
                paragraph
            } else {
                (last + 1..self.text.len()).find(|&n| !self.removed[n]).map_or(paragraph, |n| self.levels[n])
            };
            sequences.push(Sequence { places, sos: strong_of(level.max(before)), eos: strong_of(level.max(after)), level });
        }
        sequences
    }

    /// The isolate initiator a PDI at `at` matches, if any.
    fn matched_initiator(&self, at: usize) -> Option<usize> {
        (0..at).rev().find(|&n| matches!(self.original[n], Bidi::LRI | Bidi::RLI | Bidi::FSI) && matching_pdi(self.original, n) == Some(at))
    }

    /// W1-W7, N0-N2, I1-I2 on one sequence.
    fn resolve(&mut self, sequence: &Sequence) {
        let places = &sequence.places;
        let mut types: Vec<Bidi> = places.iter().map(|&n| self.classes[n]).collect();
        let count = types.len();
        let is_isolate = |t: Bidi| matches!(t, Bidi::LRI | Bidi::RLI | Bidi::FSI | Bidi::PDI);
        // W1: NSM takes the type before it (ON after an isolate mark).
        for i in 0..count {
            if types[i] == Bidi::NSM {
                types[i] = if i == 0 {
                    sequence.sos
                } else if is_isolate(types[i - 1]) {
                    Bidi::ON
                } else {
                    types[i - 1]
                };
            }
        }
        // W2: EN after AL is AN. W3: AL is R.
        let mut last_strong = sequence.sos;
        for t in types.iter_mut() {
            match *t {
                Bidi::L | Bidi::R | Bidi::AL => last_strong = *t,
                Bidi::EN if last_strong == Bidi::AL => *t = Bidi::AN,
                _ => {}
            }
        }
        for t in types.iter_mut() {
            if *t == Bidi::AL {
                *t = Bidi::R;
            }
        }
        // W4: a single ES between ENs is EN; a single CS between two of
        // one number type is that type.
        for i in 1..count.saturating_sub(1) {
            let (before, here, after) = (types[i - 1], types[i], types[i + 1]);
            if here == Bidi::ES && before == Bidi::EN && after == Bidi::EN {
                types[i] = Bidi::EN;
            } else if here == Bidi::CS && before == after && matches!(before, Bidi::EN | Bidi::AN) {
                types[i] = before;
            }
        }
        // W5: ETs next to EN are EN.
        let mut i = 0;
        while i < count {
            if types[i] == Bidi::ET {
                let start = i;
                while i < count && types[i] == Bidi::ET {
                    i += 1;
                }
                let next_en = i < count && types[i] == Bidi::EN;
                let before_en = start > 0 && types[start - 1] == Bidi::EN;
                if next_en || before_en {
                    for t in &mut types[start..i] {
                        *t = Bidi::EN;
                    }
                }
            } else {
                i += 1;
            }
        }
        // W6: separators and terminators left are ON.
        for t in types.iter_mut() {
            if matches!(*t, Bidi::ET | Bidi::ES | Bidi::CS) {
                *t = Bidi::ON;
            }
        }
        // W7: EN after L (or sos L) is L.
        let mut last_strong = sequence.sos;
        for t in types.iter_mut() {
            match *t {
                Bidi::L | Bidi::R => last_strong = *t,
                Bidi::EN if last_strong == Bidi::L => *t = Bidi::L,
                _ => {}
            }
        }
        self.brackets(sequence, &mut types);
        // N1, N2: a run of neutrals between two strong types of one
        // direction takes it (numbers count as R); else the embedding's.
        let embedding = strong_of(sequence.level);
        let neutral = |t: Bidi| matches!(t, Bidi::B | Bidi::S | Bidi::WS | Bidi::ON | Bidi::LRI | Bidi::RLI | Bidi::FSI | Bidi::PDI);
        let direction = |t: Bidi| match t {
            Bidi::L => Some(Bidi::L),
            Bidi::R | Bidi::EN | Bidi::AN => Some(Bidi::R),
            _ => None,
        };
        let mut i = 0;
        while i < count {
            if neutral(types[i]) {
                let start = i;
                while i < count && neutral(types[i]) {
                    i += 1;
                }
                let before = if start == 0 { Some(sequence.sos) } else { direction(types[start - 1]) };
                let after = if i == count { Some(sequence.eos) } else { direction(types[i]) };
                let resolved = if before.is_some() && before == after { before.unwrap() } else { embedding };
                for t in &mut types[start..i] {
                    *t = resolved;
                }
            } else {
                i += 1;
            }
        }
        // I1, I2.
        for (k, &n) in places.iter().enumerate() {
            let level = self.levels[n];
            self.levels[n] = match (level % 2, types[k]) {
                (0, Bidi::R) => level + 1,
                (0, Bidi::AN | Bidi::EN) => level + 2,
                (1, Bidi::L | Bidi::EN | Bidi::AN) => level + 1,
                _ => level,
            };
        }
    }

    /// N0: paired brackets take the direction of the strong text inside
    /// them, or around them (BD16 finds the pairs, at most 63 deep).
    fn brackets(&self, sequence: &Sequence, types: &mut [Bidi]) {
        let places = &sequence.places;
        let mut stack: Vec<(char, usize)> = Vec::new();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        let canonical = |c: char| match c {
            '\u{2329}' => '\u{3008}',
            '\u{232A}' => '\u{3009}',
            c => c,
        };
        'scan: for (k, &n) in places.iter().enumerate() {
            if types[k] != Bidi::ON {
                continue;
            }
            let c = canonical(self.text[n]);
            match bracket(c) {
                Some((pair, true)) => {
                    if stack.len() == 63 {
                        break 'scan;
                    }
                    stack.push((canonical(pair), k));
                }
                Some((_, false)) => {
                    if let Some(depth) = stack.iter().rposition(|&(closing, _)| closing == c) {
                        pairs.push((stack[depth].1, k));
                        stack.truncate(depth);
                    }
                }
                None => {}
            }
        }
        pairs.sort_unstable();
        let embedding = strong_of(sequence.level);
        let strong = |t: Bidi| match t {
            Bidi::L => Some(Bidi::L),
            Bidi::R | Bidi::EN | Bidi::AN => Some(Bidi::R),
            _ => None,
        };
        for (open, close) in pairs {
            let inside: Vec<Bidi> = types[open + 1..close].iter().filter_map(|&t| strong(t)).collect();
            let resolved = if inside.contains(&embedding) {
                Some(embedding)
            } else if let Some(&other) = inside.first() {
                // Only the opposite direction inside: what is before the
                // bracket decides (N0 c).
                let before = types[..open].iter().rev().find_map(|&t| strong(t)).unwrap_or(sequence.sos);
                Some(if before == other { other } else { embedding })
            } else {
                None
            };
            if let Some(direction) = resolved {
                types[open] = direction;
                types[close] = direction;
                // NSMs after a bracket take its new type (N0's note).
                for at in [open, close] {
                    let mut k = at + 1;
                    while k < types.len() && self.original[places[k]] == Bidi::NSM {
                        types[k] = direction;
                        k += 1;
                    }
                }
            }
        }
    }
}

impl Levels {
    /// The levels of the characters `from..to`, a line of the paragraph,
    /// with L1 applied: separators, and whitespace before them and at
    /// the line's end, at the paragraph's level.
    pub fn line(&self, from: usize, to: usize) -> Vec<u8> {
        let mut levels = self.levels[from..to].to_vec();
        let whitespace = |n: usize| matches!(self.classes[n], Bidi::WS | Bidi::FSI | Bidi::LRI | Bidi::RLI | Bidi::PDI) || self.removed[n];
        let mut trailing = true;
        for n in (from..to).rev() {
            match self.classes[n] {
                Bidi::S | Bidi::B => {
                    levels[n - from] = self.paragraph;
                    trailing = true;
                }
                _ if trailing && whitespace(n) => levels[n - from] = self.paragraph,
                _ => trailing = false,
            }
        }
        levels
    }

    /// The order the line `from..to` is shown in, left to right: the
    /// places of its characters, the removed ones left out.
    pub fn visual(&self, from: usize, to: usize) -> Vec<usize> {
        let levels = self.line(from, to);
        let mut order = reorder(&levels);
        order.retain(|&k| !self.removed[from + k]);
        order.iter_mut().for_each(|k| *k += from);
        order
    }
}

/// L2: from each level's highest down to the lowest odd one, every run
/// at that level or higher reversed. The places, in the order shown.
pub fn reorder(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let (Some(&highest), Some(lowest_odd)) = (levels.iter().max(), levels.iter().filter(|&&l| l % 2 == 1).min()) else {
        return order;
    };
    let mut level = highest;
    while level >= *lowest_odd {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        if level == 0 {
            break;
        }
        level -= 1;
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let levels = levels(&chars, None);
        levels.visual(0, chars.len()).iter().map(|&n| chars[n]).collect()
    }

    #[test]
    fn hebrew_runs_right_to_left_in_latin() {
        assert_eq!(shown("abc אבג def"), "abc גבא def");
        assert_eq!(shown("אבג abc"), "abc גבא", "a right-to-left paragraph");
        assert_eq!(shown("שלום 123"), "123 םולש", "numbers keep their order");
        let chars: Vec<char> = "אב".chars().collect();
        assert_eq!(levels(&chars, Some(0)).levels, vec![1, 1]);
    }

    #[test]
    fn unicodes_own_tests() {
        let (passed, total) = crate::tests_data::run_character_tests();
        assert_eq!(passed, total, "BidiCharacterTest.txt's sample: {passed} of {total}");
    }
}
