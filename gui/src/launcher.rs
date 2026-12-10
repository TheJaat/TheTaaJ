//! The panel menu's search (K233's search launcher): letters typed while
//! the menu is open narrow its programs to those that match, best first;
//! Up and Down choose among them, and Enter starts the chosen one.
//!
//! Pure logic, tested on the host: the display keeps one `Search`, draws
//! `results` in the menu's rows, and turns a row - clicked, its digit
//! pressed, or chosen and Enter - back into the program it shows. The
//! window manager keeps the menu's rows as they always were (it decides
//! the clicks and digits by row); only what a row shows changes.
//!
//! The ranking, as launchers commonly rank (and as a person scanning a
//! list would): a name that starts with what was typed, then one with a
//! word that does ("file" finds "fileman", "man" finds "file-man"), then
//! one that has it anywhere, then one that has its letters in order with
//! others between ("fm" finds "fileman"). Ties keep the list's order, so
//! the menu stays where the user expects it. Case is ignored.

use alloc::vec::Vec;

/// The most letters a search holds: more than any program's name.
pub const QUERY_MAX: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Search {
    query: [u8; QUERY_MAX],
    length: usize,
    /// The chosen row among the results (Up, Down; Enter starts it).
    selected: usize,
}

impl Default for Search {
    fn default() -> Search {
        Search::new()
    }
}

/// How well a name matches: lower is better, None not at all.
fn rank(name: &[u8], query: &[u8]) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let lower = |b: &u8| b.to_ascii_lowercase();
    let name: Vec<u8> = name.iter().map(lower).collect();
    if name.starts_with(query) {
        return Some(0);
    }
    // The start of a word: after anything not a letter or a digit.
    let word = (1..name.len()).any(|i| !name[i - 1].is_ascii_alphanumeric() && name[i..].starts_with(query));
    if word {
        return Some(1);
    }
    if name.windows(query.len()).any(|w| w == query) {
        return Some(2);
    }
    // Its letters in order, others between.
    let mut letters = query.iter().peekable();
    for b in &name {
        if letters.peek() == Some(&b) {
            letters.next();
        }
    }
    letters.peek().is_none().then_some(3)
}

impl Search {
    pub const fn new() -> Search {
        Search { query: [0; QUERY_MAX], length: 0, selected: 0 }
    }

    /// What was typed, lowercase.
    pub fn query(&self) -> &[u8] {
        &self.query[..self.length]
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// Back to nothing typed, the first row chosen (the menu opened).
    pub fn clear(&mut self) {
        *self = Search::new();
    }

    /// A typed character: a letter, a digit after the first character,
    /// a space, '-', '_' or '.'. False (nothing changed) for anything
    /// else, or when full. A digit first is not taken: the digits 1 to 9
    /// choose a row, as they always have.
    pub fn type_char(&mut self, byte: u8) -> bool {
        let taken = byte.is_ascii_alphabetic() || (byte.is_ascii_digit() && self.length > 0) || matches!(byte, b' ' | b'-' | b'_' | b'.');
        if !taken || self.length == QUERY_MAX || (byte == b' ' && self.length == 0) {
            return false;
        }
        self.query[self.length] = byte.to_ascii_lowercase();
        self.length += 1;
        self.selected = 0;
        true
    }

    /// Backspace: the last character off. False if there was none.
    pub fn backspace(&mut self) -> bool {
        if self.length == 0 {
            return false;
        }
        self.length -= 1;
        self.selected = 0;
        true
    }

    /// The programs that match, best first: their places in `names`.
    /// All of them, in order, when nothing is typed.
    pub fn results(&self, names: &[&str]) -> Vec<usize> {
        let mut ranked: Vec<(u8, usize)> = names.iter().enumerate().filter_map(|(n, name)| rank(name.as_bytes(), self.query()).map(|r| (r, n))).collect();
        // Stable: equal ranks keep the list's order.
        ranked.sort_by_key(|&(r, _)| r);
        ranked.into_iter().map(|(_, n)| n).collect()
    }

    /// The chosen row, within `count` results (0 when there are none).
    pub fn selected(&self, count: usize) -> usize {
        self.selected.min(count.saturating_sub(1))
    }

    /// Down (1) or Up (-1) among `count` results, round from the last to
    /// the first and back. False if nothing moved.
    pub fn step(&mut self, by: i32, count: usize) -> bool {
        if count < 2 {
            return false;
        }
        let at = self.selected(count) as i64;
        self.selected = (at + i64::from(by)).rem_euclid(count as i64) as usize;
        true
    }

    /// The program in row `row` of the results: a click, a digit, or
    /// Enter on the chosen row. None for a row that shows nothing.
    pub fn program(&self, names: &[&str], row: usize) -> Option<usize> {
        self.results(names).get(row).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 7] = ["terminal", "counter", "calc", "fileman", "settings", "calendar", "clock"];

    fn typed(text: &str) -> Search {
        let mut search = Search::new();
        for b in text.bytes() {
            search.type_char(b);
        }
        search
    }

    fn found(text: &str) -> Vec<&'static str> {
        typed(text).results(&NAMES).into_iter().map(|n| NAMES[n]).collect()
    }

    #[test]
    fn nothing_typed_shows_the_whole_list_in_order() {
        assert_eq!(found(""), NAMES.to_vec());
    }

    #[test]
    fn a_start_beats_a_word_beats_inside_beats_letters_in_order() {
        // "cal": calc and calendar start with it, in the list's order.
        assert_eq!(found("cal"), ["calc", "calendar"]);
        // "c": the starts first (counter, calc, calendar, clock), then
        // the names with a c inside (none start a word here).
        assert_eq!(found("c"), ["counter", "calc", "calendar", "clock"]);
        // Inside: "man" is in fileman, not at a start.
        assert_eq!(found("man"), ["fileman"]);
        // Letters in order: f, m in fileman; s, t, g in settings.
        assert_eq!(found("fm"), ["fileman"]);
        assert_eq!(found("stg"), ["settings"]);
        // A start beats inside: terminal starts with "te", counter has
        // it inside; settings has neither, nor its letters in order.
        assert_eq!(found("te"), ["terminal", "counter"]);
        assert_eq!(found("zz"), Vec::<&str>::new());
    }

    #[test]
    fn a_word_inside_a_name_counts_as_a_start() {
        let names = ["filemanager", "file-man", "batman"];
        let search = typed("man");
        let order: Vec<&str> = search.results(&names).into_iter().map(|n| names[n]).collect();
        // "file-man" has a word starting "man"; the others have it inside.
        assert_eq!(order, ["file-man", "filemanager", "batman"]);
    }

    #[test]
    fn case_is_ignored() {
        assert_eq!(found("CAL"), ["calc", "calendar"]);
        assert_eq!(typed("CAL").query(), b"cal");
    }

    #[test]
    fn what_is_typed_and_what_is_not() {
        let mut search = Search::new();
        // A digit first chooses a row: not typed.
        assert!(!search.type_char(b'1'));
        assert!(!search.type_char(b' '));
        assert!(!search.type_char(b'\n'));
        assert!(search.type_char(b'x'));
        assert!(search.type_char(b'2'));
        assert!(search.type_char(b'-'));
        assert_eq!(search.query(), b"x2-");
        assert!(search.backspace() && search.backspace() && search.backspace());
        assert!(!search.backspace());
        // Full at QUERY_MAX.
        for _ in 0..QUERY_MAX {
            assert!(search.type_char(b'a'));
        }
        assert!(!search.type_char(b'a'));
        assert_eq!(search.query().len(), QUERY_MAX);
        search.clear();
        assert!(search.is_empty());
    }

    #[test]
    fn up_and_down_choose_a_row_and_go_round() {
        let mut search = typed("c");
        let count = search.results(&NAMES).len();
        assert_eq!(search.selected(count), 0);
        assert!(search.step(1, count));
        assert_eq!(search.selected(count), 1);
        assert!(search.step(-1, count) && search.step(-1, count));
        assert_eq!(search.selected(count), count - 1, "Up from the first goes to the last");
        assert!(search.step(1, count));
        assert_eq!(search.selected(count), 0, "Down from the last goes to the first");
        // Typing chooses the first row again.
        search.step(1, count);
        search.type_char(b'a');
        assert_eq!(search.selected(2), 0);
        // One result or none: nothing to move.
        assert!(!typed("fm").step(1, 1));
        assert_eq!(typed("zz").selected(0), 0);
    }

    #[test]
    fn a_row_gives_the_program_it_shows() {
        let search = typed("cal");
        assert_eq!(search.program(&NAMES, 0), Some(2), "calc");
        assert_eq!(search.program(&NAMES, 1), Some(5), "calendar");
        assert_eq!(search.program(&NAMES, 2), None, "a row that shows nothing starts nothing");
        // Nothing typed: row n is program n, as before the search.
        let none = Search::new();
        for n in 0..NAMES.len() {
            assert_eq!(none.program(&NAMES, n), Some(n));
        }
    }
}
