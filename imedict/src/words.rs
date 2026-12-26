//! Words (K234, k234-k232-rest-1): a Japanese word dictionary with the
//! costs a sentence is cut into words by, and the cut itself.
//!
//! The kana method converted a word at a time (ime-6, k234-ime-2): a
//! word whose reading is the whole composition, or its longest first
//! part. A sentence typed whole, "watashihagakkouniikimasu", needs it
//! cut into words first - 私 は 学校 に 行き ます - and that cut is
//! chosen as MeCab chooses it: of every way the kana can be read as a
//! row of dictionary words, the one whose words' costs and the costs of
//! each word following the one before (the connection matrix) add up
//! least (Viterbi's algorithm over the lattice of words).
//!
//! The words and the costs are IPAdic's (mecab-ipadic 2.7.0-20070801,
//! the Nara Institute of Science and Technology's, from ICOT's; its
//! licence is data/LICENSE-ipadic), cut down by `tools/mkimewords`: no
//! proper names (people, places, organisations: a third of IPAdic), no
//! symbols, kanji only of the Jōyō list, and the connection matrix's
//! 1316 contexts each side grouped into fewer by k-means (the classes
//! below). What it keeps, and why, is that tool's doc.
//!
//! The format, UTF-8 text as `unihan.imedict` is:
//!
//! ```text
//! imewords 1
//! # comments
//! @matrix RIGHTS LEFTS
//! <RIGHTS lines of LEFTS costs: the cost of a word of left class l
//!  after a word of right class r is line r's l-th>
//! @unknown LEFT RIGHT COST
//! @words
//! わたし<TAB>私 412 388 2965<TAB>渡し 120 133 5813
//! は<TAB>は 30 41 3865 a<TAB>...
//! ```
//!
//! Right class 0 is the sentence's start and left class 0 its end
//! (MeCab's BOS/EOS context, alone in its class). Each word is its
//! surface, its left and right classes and its cost, and `a` if it
//! attaches to the word before it in a phrase (a particle, an auxiliary
//! verb, a suffix, a verb or adjective that is not independent: いる of
//! 食べている). `@unknown` is what a kana no word covers counts as, one
//! kana at a time. The `@words` lines are sorted by their readings'
//! bytes, each reading once, so a lookup is a binary search; the reader
//! refuses a file out of order, a class out of range, a matrix of the
//! wrong size - nothing half used.

use alloc::vec::Vec;

/// The first line.
pub const MAGIC: &str = "imewords 1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not "imewords 1" first.
    NotWords,
    /// Line `n` (from 1) is not what its place needs.
    Malformed(usize),
    /// Line `n`'s reading is not after the one before it.
    OutOfOrder(usize),
    /// No `@matrix`, `@unknown` or `@words`, or the matrix short.
    Missing,
}

/// One word of a reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Word<'a> {
    pub surface: &'a str,
    pub left: u16,
    pub right: u16,
    pub cost: i32,
    /// Attaches to the word before it (a particle, an auxiliary...).
    pub attaches: bool,
}

/// A piece of a sentence cut into words: the reading's bytes `start..
/// end`, and the word read there - None for a kana no word covers
/// (written as typed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece<'a> {
    pub start: usize,
    pub end: usize,
    pub word: Option<Word<'a>>,
}

pub struct Words<'a> {
    rights: usize,
    lefts: usize,
    matrix: Vec<i16>,
    unknown: (u16, u16, i32),
    entries: Vec<(&'a str, &'a str)>,
    /// The longest reading, in bytes: no lookup is longer.
    longest: usize,
}

/// The most a preferred word costs (`Words::cut_preferring`): a common
/// word's cost (私 3480, 学校 1624, 東京 3003).
pub const PREFERRED: i32 = 3000;

/// The most words one reading may have in a sentence's lattice: a
/// reading's commonest, by cost (IPAdic's longest list, こう, has 90).
pub const PER_READING: usize = 24;

/// The most words one `@words` line may hold (IPAdic's longest, こう,
/// has 90): a longer line is refused, and `get` never reads past it -
/// a replaced or damaged file cannot make each key read the whole file.
pub const LINE_WORDS_MAX: usize = 128;

/// The most word classes a side of `@matrix` may have: IPAdic has 1316
/// contexts (the file's 500 classes are them clustered), with room to
/// spare; a replaced file cannot ask for a matrix of gigabytes.
pub const CLASSES_MAX: usize = 2048;

impl<'a> Words<'a> {
    pub fn parse(text: &'a str) -> Result<Words<'a>, Error> {
        let mut lines = text.split('\n').enumerate().map(|(n, l)| (n + 1, l.trim_end_matches('\r')));
        if lines.next().map(|(_, l)| l) != Some(MAGIC) {
            return Err(Error::NotWords);
        }
        let mut words = Words { rights: 0, lefts: 0, matrix: Vec::new(), unknown: (0, 0, 0), entries: Vec::new(), longest: 0 };
        let (mut matrix_rows, mut have_unknown, mut in_words) = (None::<usize>, false, false);
        for (number, line) in lines {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rows) = matrix_rows {
                if rows < words.rights {
                    for cost in line.split(' ') {
                        words.matrix.push(cost.parse::<i16>().map_err(|_| Error::Malformed(number))?);
                    }
                    if words.matrix.len() != (rows + 1) * words.lefts {
                        return Err(Error::Malformed(number));
                    }
                    matrix_rows = Some(rows + 1);
                    continue;
                }
            }
            if let Some(size) = line.strip_prefix("@matrix ") {
                let mut size = size.split(' ').map(|n| n.parse::<usize>());
                let (Some(Ok(rights)), Some(Ok(lefts)), None) = (size.next(), size.next(), size.next()) else { return Err(Error::Malformed(number)) };
                if matrix_rows.is_some() || rights == 0 || lefts == 0 || rights > CLASSES_MAX || lefts > CLASSES_MAX {
                    return Err(Error::Malformed(number));
                }
                (words.rights, words.lefts, matrix_rows) = (rights, lefts, Some(0));
                // Its whole size once (at most 8 MiB of costs), not grown
                // row by row.
                words.matrix.reserve_exact(rights * lefts);
                continue;
            }
            if let Some(unknown) = line.strip_prefix("@unknown ") {
                let mut parts = unknown.split(' ');
                let (Some(Ok(left)), Some(Ok(right)), Some(Ok(cost)), None) = (parts.next().map(str::parse), parts.next().map(str::parse), parts.next().map(str::parse::<i32>), parts.next()) else {
                    return Err(Error::Malformed(number));
                };
                if usize::from(left) >= words.lefts || usize::from(right) >= words.rights {
                    return Err(Error::Malformed(number));
                }
                (words.unknown, have_unknown) = ((left, right, cost), true);
                continue;
            }
            if line == "@words" {
                if matrix_rows != Some(words.rights) || !have_unknown || in_words {
                    return Err(Error::Missing);
                }
                in_words = true;
                continue;
            }
            if !in_words {
                return Err(Error::Malformed(number));
            }
            let Some((reading, rest)) = line.split_once('\t') else { return Err(Error::Malformed(number)) };
            if reading.is_empty() || reading.contains(' ') || rest.is_empty() {
                return Err(Error::Malformed(number));
            }
            if words.entries.last().is_some_and(|(before, _)| before.as_bytes() >= reading.as_bytes()) {
                return Err(Error::OutOfOrder(number));
            }
            for (n, word) in rest.split('\t').enumerate() {
                if n >= LINE_WORDS_MAX || words.word(word).is_none() {
                    return Err(Error::Malformed(number));
                }
            }
            words.longest = words.longest.max(reading.len());
            words.entries.push((reading, rest));
        }
        if !in_words {
            return Err(Error::Missing);
        }
        Ok(words)
    }

    /// One word of a `@words` line, checked.
    fn word(&self, text: &'a str) -> Option<Word<'a>> {
        let mut parts = text.split(' ');
        // No control character (C0, DEL, C1): a surface is committed as
        // typed text, and a replaced dictionary must not type escapes.
        let surface = parts.next().filter(|s| !s.is_empty() && !s.chars().any(char::is_control))?;
        let left: u16 = parts.next()?.parse().ok()?;
        let right: u16 = parts.next()?.parse().ok()?;
        let cost: i32 = parts.next()?.parse().ok()?;
        let attaches = match parts.next() {
            None => false,
            Some("a") => true,
            Some(_) => return None,
        };
        if parts.next().is_some() || usize::from(left) >= self.lefts || usize::from(right) >= self.rights || !(-32768..=32767).contains(&cost) {
            return None;
        }
        Some(Word { surface, left, right, cost, attaches })
    }

    /// The words read `reading`, in the file's order (commonest first).
    pub fn get(&self, reading: &str) -> impl Iterator<Item = Word<'a>> + '_ {
        let found = self.entries.binary_search_by(|(r, _)| r.as_bytes().cmp(reading.as_bytes())).ok().map(|n| self.entries[n].1);
        found.into_iter().flat_map(|rest| rest.split('\t').take(LINE_WORDS_MAX)).filter_map(|w| self.word(w))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The cost of a word of left class `left` after one of right class
    /// `right`.
    pub fn connection(&self, right: u16, left: u16) -> i32 {
        i32::from(self.matrix[usize::from(right) * self.lefts + usize::from(left)])
    }

    /// `reading` (hiragana) cut into words: the cheapest row of words
    /// and unknown kana from its start to its end, each beginning and
    /// ending at one of `stops` (byte offsets, rising, 0 and the end
    /// among them - where a kana the method composed ends). Empty if
    /// `reading` is, or if `stops` do not rise.
    pub fn cut(&self, reading: &str, stops: &[usize]) -> Vec<Piece<'a>> {
        self.cut_preferring(reading, stops, &|_, _| false)
    }

    /// `cut`, a word `preferred(reading, surface)` says is wanted costing
    /// at most PREFERRED: the kana method's own everyday words (ime-6's
    /// list), so that にほん is 日本 and not 二本, which IPAdic's costs
    /// for reading text make cheaper (its 日本 read ニホン costs 11395,
    /// read ニッポン 3490). A word that attaches (a suffix: 本 counting
    /// in 二本) is never preferred.
    pub fn cut_preferring(&self, reading: &str, stops: &[usize], preferred: &dyn Fn(&str, &str) -> bool) -> Vec<Piece<'a>> {
        // Nodes: (start stop, end stop, word, cost of the best path to
        // it ending with it, the node before on that path).
        struct Node<'w> {
            start: usize,
            end: usize,
            word: Option<Word<'w>>,
            best: i64,
            before: usize,
        }
        const NONE: usize = usize::MAX;
        let last = match stops.len() {
            0 | 1 => return Vec::new(),
            n => n - 1,
        };
        // Stops that do not rise are no cut (`to - from` below would
        // wrap): the caller's mistake, answered with none.
        if stops.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Vec::new();
        }
        let mut nodes: Vec<Node<'a>> = Vec::new();
        // ending[s]: the nodes ending at stop s.
        let mut ending: Vec<Vec<usize>> = (0..=last).map(|_| Vec::new()).collect();
        for start in 0..last {
            if start > 0 && ending[start].is_empty() {
                continue;
            }
            let mut new = Vec::new();
            for end in start + 1..=last {
                let (from, to) = (stops[start], stops[end]);
                if to - from > self.longest || to > reading.len() || !reading.is_char_boundary(from) || !reading.is_char_boundary(to) {
                    break;
                }
                let mut costs: Vec<Word<'a>> = self.get(&reading[from..to]).collect();
                for word in costs.iter_mut() {
                    // Only a word that stands alone: ime-6's 本 is the
                    // book, not the counter of 二本.
                    if !word.attaches && preferred(&reading[from..to], word.surface) {
                        word.cost = word.cost.min(PREFERRED);
                    }
                }
                costs.sort_by_key(|w| w.cost);
                costs.truncate(PER_READING);
                for word in costs {
                    new.push((end, Some(word)));
                }
            }
            // A kana no word covers, one stop on.
            new.push((start + 1, None));
            for (end, word) in new {
                let (left, cost) = match word {
                    Some(w) => (w.left, w.cost),
                    None => (self.unknown.0, self.unknown.2),
                };
                let mut best = (i64::MAX, NONE);
                if start == 0 {
                    best = (i64::from(self.connection(0, left)), NONE);
                }
                for &m in &ending[start] {
                    let right = nodes[m].word.map_or(self.unknown.1, |w| w.right);
                    let total = nodes[m].best + i64::from(self.connection(right, left));
                    if total < best.0 {
                        best = (total, m);
                    }
                }
                ending[end].push(nodes.len());
                nodes.push(Node { start, end, word, best: best.0 + i64::from(cost), before: best.1 });
            }
        }
        let mut best = (i64::MAX, NONE);
        for &m in &ending[last] {
            let right = nodes[m].word.map_or(self.unknown.1, |w| w.right);
            let total = nodes[m].best + i64::from(self.connection(right, 0));
            if total < best.0 {
                best = (total, m);
            }
        }
        let mut path = Vec::new();
        let mut at = best.1;
        while at != NONE {
            let node = &nodes[at];
            path.push(Piece { start: stops[node.start], end: stops[node.end], word: node.word });
            at = node.before;
        }
        path.reverse();
        path
    }
}

/// The pieces of a cut grouped into phrases (bunsetsu): each begins at
/// a word that does not attach to the one before (a noun, a verb, an
/// adverb...) and takes the words after it that do (は, に, ます, いる),
/// and kana no word covers. The phrases' piece ranges.
pub fn phrases(pieces: &[Piece<'_>]) -> Vec<core::ops::Range<usize>> {
    let mut out: Vec<core::ops::Range<usize>> = Vec::new();
    for (n, piece) in pieces.iter().enumerate() {
        let attaches = piece.word.is_none_or(|w| w.attaches);
        match out.last_mut() {
            Some(phrase) if attaches => phrase.end = n + 1,
            _ => out.push(n..n + 1),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    // Two classes each side: 0 the sentence's ends, 1 everything else.
    // Particles cheap after a noun, a noun after a particle.
    const SMALL_HEAD: &str = "imewords 1\n# a test\n@matrix 2 2\n0 10\n10 50\n@unknown 1 1 9000\n@words\n";
    const SMALL: &str = "imewords 1\n# a test\n@matrix 2 2\n0 10\n10 50\n@unknown 1 1 9000\n@words\nが\tが 1 1 100 a\nき\t木 1 1 3000\nきた\t北 1 1 2000\t来た 1 1 2500\nた\t田 1 1 3000\nわたし\t私 1 1 1000\n";

    fn stops(s: &str) -> std::vec::Vec<usize> {
        s.char_indices().map(|(n, _)| n).chain([s.len()]).collect()
    }

    #[test]
    fn a_file_is_read_and_its_words_found() {
        let w = Words::parse(SMALL).unwrap();
        assert_eq!(w.len(), 5);
        let kita: Vec<&str> = w.get("きた").map(|w| w.surface).collect();
        assert_eq!(kita, ["北", "来た"]);
        assert!(w.get("が").next().unwrap().attaches);
        assert!(!w.get("わたし").next().unwrap().attaches);
        assert_eq!(w.get("な").count(), 0);
        assert_eq!(w.connection(1, 1), 50);
    }

    #[test]
    fn the_cheapest_cut_wins() {
        let w = Words::parse(SMALL).unwrap();
        // きた: one word (北, 2000) is cheaper than 木 + 田 (3000 + 3000).
        let s = "わたしがきた";
        let pieces = w.cut(s, &stops(s));
        let surfaces: Vec<&str> = pieces.iter().map(|p| p.word.map_or("?", |w| w.surface)).collect();
        assert_eq!(surfaces, ["私", "が", "北"]);
        assert_eq!(pieces[2].start, "わたしが".len());
        // A kana no word covers is a piece of its own.
        let s = "わたしぬ";
        let pieces = w.cut(s, &stops(s));
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[1].word, None);
        assert_eq!(&s[pieces[1].start..pieces[1].end], "ぬ");
        // Only at the stops given: with none inside きた, it is whole.
        let s = "きた";
        assert_eq!(w.cut(s, &[0, s.len()]).len(), 1);
        assert_eq!(w.cut("", &[0]), []);
    }

    #[test]
    fn a_preferred_word_wins_its_reading() {
        let w = Words::parse(SMALL).unwrap();
        // 来た (2500) is under PREFERRED: unchanged, and 北 (2000) wins.
        let s = "きた";
        let pieces = w.cut_preferring(s, &stops(s), &|r, surface| r == "きた" && surface == "来た");
        assert_eq!(pieces[0].word.unwrap().surface, "北");
        let s = "わたしぬ";
        let pieces = w.cut_preferring(s, &stops(s), &|_, surface| surface == "私");
        assert_eq!(pieces[0].word.unwrap().cost, 1000, "a cost under PREFERRED is kept");
        // 来た at 9000 preferred costs PREFERRED, under 北's 4000.
        let costly = SMALL.replace("北 1 1 2000\t来た 1 1 2500", "北 1 1 4000\t来た 1 1 9000");
        let w = Words::parse(&costly).unwrap();
        let s = "きた";
        let pieces = w.cut_preferring(s, &stops(s), &|r, surface| r == "きた" && surface == "来た");
        assert_eq!(pieces[0].word.unwrap().surface, "来た");
        assert_eq!(pieces[0].word.unwrap().cost, PREFERRED);
        assert_eq!(w.cut(s, &stops(s))[0].word.unwrap().surface, "北");
    }

    #[test]
    fn stops_that_do_not_rise_cut_nothing() {
        let words = Words::parse(SMALL).unwrap();
        assert!(words.cut("きたが", &[0, 6, 3, 9]).is_empty());
        assert!(words.cut("きたが", &[0, 3, 3, 9]).is_empty());
        assert!(!words.cut("きたが", &[0, 3, 6, 9]).is_empty());
    }

    #[test]
    fn a_matrix_past_classes_max_is_refused() {
        let file = |rights: usize, lefts: usize| std::format!("imewords 1\n@matrix {rights} {lefts}\n");
        assert_eq!(Words::parse(&file(CLASSES_MAX + 1, 2)).err(), Some(Error::Malformed(2)));
        assert_eq!(Words::parse(&file(2, CLASSES_MAX + 1)).err(), Some(Error::Malformed(2)));
        // At the bound the size is taken (the rows are then missing).
        assert_eq!(Words::parse(&file(CLASSES_MAX, CLASSES_MAX)).err(), Some(Error::Missing));
    }

    #[test]
    fn a_surface_with_a_control_character_is_refused() {
        for bad in ["\u{1b}[2J", "a\u{7}", "\u{7f}", "x\u{9b}31m", "\u{0}"] {
            let mut text = std::string::String::from(SMALL_HEAD);
            text.push_str("か\t");
            text.push_str(bad);
            text.push_str(" 1 1 100\n");
            assert_eq!(Words::parse(&text).err(), Some(Error::Malformed(8)), "{bad:?}");
        }
        let mut text = std::string::String::from(SMALL_HEAD);
        text.push_str("か\t可 1 1 100\n");
        assert!(Words::parse(&text).is_ok());
    }

    #[test]
    fn a_line_of_too_many_words_is_refused() {
        let line = |n: usize| {
            let mut text = std::string::String::from(SMALL_HEAD);
            text.push_str("か\t");
            for i in 0..n {
                if i > 0 {
                    text.push('\t');
                }
                text.push_str("可 1 1 100");
            }
            text.push('\n');
            text
        };
        let ok = line(LINE_WORDS_MAX);
        let words = Words::parse(&ok).unwrap();
        assert_eq!(words.get("か").count(), LINE_WORDS_MAX);
        assert_eq!(Words::parse(&line(LINE_WORDS_MAX + 1)).err(), Some(Error::Malformed(8)));
    }

    #[test]
    fn phrases_take_the_words_that_attach() {
        let w = Words::parse(SMALL).unwrap();
        let s = "わたしがきたぬ";
        let pieces = w.cut(s, &stops(s));
        assert_eq!(phrases(&pieces), [0..2, 2..4]);
    }

    #[test]
    fn a_damaged_file_is_refused() {
        assert_eq!(Words::parse("imedict 1\n").err(), Some(Error::NotWords));
        // Out of order, a class out of range, a short matrix, no words.
        let swapped = SMALL.replace("き\t木", "ん\t木");
        assert!(matches!(Words::parse(&swapped), Err(Error::OutOfOrder(_))));
        let class = SMALL.replace("田 1 1", "田 2 1");
        assert!(matches!(Words::parse(&class), Err(Error::Malformed(_))));
        let short = SMALL.replace("10 50\n", "");
        assert!(Words::parse(&short).is_err());
        let wide = SMALL.replace("10 50\n", "10 50 7\n");
        assert!(matches!(Words::parse(&wide), Err(Error::Malformed(_))));
        let none = std::string::String::from(SMALL.split("@words").next().unwrap());
        assert_eq!(Words::parse(&none).err(), Some(Error::Missing));
        let flag = SMALL.replace("100 a", "100 b");
        assert!(matches!(Words::parse(&flag), Err(Error::Malformed(_))));
        let unknown = SMALL.replace("@unknown 1 1", "@unknown 5 1");
        assert!(matches!(Words::parse(&unknown), Err(Error::Malformed(_))));
    }
}
