//! Words, for the keys that move and delete by them (edit-6, lineedit-
//! words): one rule for the editor (`gui::text`) and the shell's line
//! editor (`lineedit`), so Ctrl+Left, Ctrl+Right, Ctrl+Delete and their
//! like stop at the same places in both.
//!
//! A character is a blank, a word's (a letter, a digit, '_'), or
//! anything else - a run of punctuation is a word of its own, as in
//! other editors: `foo(bar);` is `foo`, `(`, `bar`, `);`. The steps go
//! cluster by cluster, a cluster being what its first character is, so
//! an accent or a vowel sign never parts from its letter.

use crate::cluster;

/// What `c` is to the word keys: 0 a blank, 1 a word's, 2 anything else.
pub fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// Where the cluster that ends at `at` starts (`at` > 0).
fn cluster_start(line: &[char], at: usize) -> usize {
    let mut start = at - 1;
    while start > 0 && cluster::continues(line[start - 1], line[start]) {
        start -= 1;
    }
    start
}

/// Where a word back from `at` starts (Ctrl+Left): back over blanks,
/// then over the run of one class before them. 0 at most.
pub fn before(line: &[char], at: usize) -> usize {
    let mut at = at.min(line.len());
    let class_before = |at: usize| class(line[cluster_start(line, at)]);
    while at > 0 && class_before(at) == 0 {
        at = cluster_start(line, at);
    }
    if at > 0 {
        let run = class_before(at);
        while at > 0 && class_before(at) == run {
            at = cluster_start(line, at);
        }
    }
    at
}

/// Where a word forward from `at` ends (Ctrl+Right): over blanks, then
/// to the end of the run of one class after them. The line's length at
/// most.
pub fn after(line: &[char], at: usize) -> usize {
    let mut at = at.min(line.len());
    while at < line.len() && class(line[at]) == 0 {
        at = cluster::end(line, at);
    }
    if at < line.len() {
        let run = class(line[at]);
        while at < line.len() && class(line[at]) == run {
            at = cluster::end(line, at);
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    /// Every stop going forward from 0, and going back from the end.
    fn stops(text: &str) -> (Vec<usize>, Vec<usize>) {
        let line = chars(text);
        let (mut forward, mut back) = (Vec::new(), Vec::new());
        let mut at = 0;
        while at < line.len() {
            at = after(&line, at);
            forward.push(at);
        }
        let mut at = line.len();
        while at > 0 {
            at = before(&line, at);
            back.push(at);
        }
        (forward, back)
    }

    #[test]
    fn words_are_runs_of_one_class_between_blanks() {
        assert_eq!(stops("let x_1 = foo(bar);"), (alloc::vec![3, 7, 9, 13, 14, 17, 19], alloc::vec![17, 14, 13, 10, 8, 4, 0]));
        assert_eq!(stops("cp /bin/old.txt  new"), (alloc::vec![2, 4, 7, 8, 11, 12, 15, 20], alloc::vec![17, 12, 11, 8, 7, 4, 3, 0]));
        // Blanks only, and nothing: to the ends.
        assert_eq!(stops("   "), (alloc::vec![3], alloc::vec![0]));
        assert_eq!(stops(""), (alloc::vec![], alloc::vec![]));
        // Out of range is taken as the end.
        assert_eq!(before(&chars("ab"), 9), 0);
        assert_eq!(after(&chars("ab"), 9), 2);
    }

    #[test]
    fn a_cluster_is_never_cut() {
        // A decomposed é, a Greek accent, a Devanagari conjunct (क्ष)
        // and a vowel sign: each word whole.
        assert_eq!(stops("cafe\u{301} x"), (alloc::vec![5, 7], alloc::vec![6, 0]));
        assert_eq!(stops("ε\u{301}ναι, δύο"), (alloc::vec![5, 6, 10], alloc::vec![7, 5, 0]));
        assert_eq!(stops("क्षमा x"), (alloc::vec![5, 7], alloc::vec![6, 0]));
        // A mark alone at the start has no letter to go with: a cluster
        // of its own, punctuation's class - and never a panic.
        assert_eq!(stops("\u{301}a"), (alloc::vec![1, 2], alloc::vec![1, 0]));
    }
}
