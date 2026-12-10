//! Syntax errors shown as the line is typed (shell-12, K268's errors):
//! where in a line the language first refuses it.
//!
//! The editor does not know the language; the shell does (sh-1's
//! `sh::parse`). The shell gives a `verdict` for any text - right,
//! unfinished (more is to come: an open `if`, a quote), or wrong - and
//! `first_error` finds the word where a wrong line goes wrong, by trying
//! its beginnings.
//!
//! **Its cost is bounded**: nothing is looked at in a line longer than
//! `CHECK_MAX` bytes, a right or unfinished line is one verdict, and a
//! wrong one a binary search over its word boundaries - at most
//! `1 + log2(words) + 1` verdicts, each one parse of at most `CHECK_MAX`
//! bytes. The editor keeps the last answer, so a redraw of the same line
//! asks nothing.

/// What the language makes of some text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// It can be run.
    Right,
    /// It is the start of something that can be: more lines will come
    /// (PS2), it is not an error.
    Unfinished,
    /// It cannot be run, whatever comes after it.
    Wrong,
}

/// The longest line checked: past it, nothing is marked (a pasted
/// script of many KiB is not parsed again at every key).
pub const CHECK_MAX: usize = 2048;

/// Whether sh-1's message for a refused script (`sh::Refused::Syntax`)
/// says only that it ends too soon - more lines would finish it. The one
/// place that knows the messages' wording, for the shell's PS2 and for
/// the highlighting alike.
pub fn ends_too_soon(message: &str) -> bool {
    // "echo >" ends too soon as well, but a file name is not what a next
    // line is for: said at once, as bash does.
    (message.starts_with("the end ") && !message.contains("where a file"))
        || message == "a \\ at the end"
        || message.starts_with("a here-document")
        || (message.contains(" with no ") && message.ends_with(" after it"))
}

/// Where `line` first goes wrong: the byte where the word (or operator)
/// the language refuses starts. None if it is right, unfinished, longer
/// than `CHECK_MAX`, or no beginning of it is wrong on its own.
pub fn first_error(line: &str, verdict: impl Fn(&str) -> Verdict) -> Option<usize> {
    if line.len() > CHECK_MAX || verdict(line) != Verdict::Wrong {
        return None;
    }
    // The places a beginning can end: before a blank, after an operator,
    // and the end. Quotes are not looked at: a beginning cut inside one
    // is unfinished, so never the answer.
    let operator = |c: char| matches!(c, ';' | '|' | '&' | '<' | '>' | '(' | ')');
    let mut ends: alloc::vec::Vec<usize> = alloc::vec::Vec::new();
    for (at, c) in line.char_indices() {
        if c.is_whitespace() || operator(c) {
            ends.push(at);
        }
        if operator(c) {
            ends.push(at + c.len_utf8());
        }
    }
    ends.push(line.len());
    ends.dedup();
    ends.retain(|&end| end > 0);
    // The first wrong beginning: the line's are wrong from somewhere on
    // (a beginning that is wrong stays so as more is added - nearly
    // always; where not, this finds a wrong beginning, if not the first).
    let (mut low, mut high) = (0, ends.len() - 1);
    while low < high {
        let middle = (low + high) / 2;
        if verdict(&line[..ends[middle]]) == Verdict::Wrong {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let end = ends[low];
    // That beginning's last word: back over blanks, then over the word
    // (or the operators) before them.
    let text = &line[..end];
    let trimmed = text.trim_end();
    let last = trimmed.chars().next_back()?;
    let start = if operator(last) {
        trimmed.char_indices().rev().take_while(|&(_, c)| operator(c)).last().map_or(0, |(at, _)| at)
    } else {
        trimmed.char_indices().rev().take_while(|&(_, c)| !c.is_whitespace() && !operator(c)).last().map_or(0, |(at, _)| at)
    };
    Some(start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    /// A small language for the tests: `(` must be closed by `)`, a `)`
    /// with none open is wrong, and `;;` is wrong.
    fn pretend(text: &str) -> Verdict {
        let mut depth = 0i32;
        if text.contains(";;") {
            return Verdict::Wrong;
        }
        for c in text.chars() {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => return Verdict::Wrong,
                ')' => depth -= 1,
                _ => {}
            }
        }
        if depth > 0 { Verdict::Unfinished } else { Verdict::Right }
    }

    #[test]
    fn the_word_where_it_goes_wrong() {
        assert_eq!(first_error("echo a b", pretend), None);
        assert_eq!(first_error("echo (a", pretend), None, "unfinished is no error");
        assert_eq!(first_error("echo a ) b c", pretend), Some(7));
        assert_eq!(first_error("ls;; echo", pretend), Some(2), "the operators");
        assert_eq!(first_error(")", pretend), Some(0));
        assert_eq!(first_error("été ) x", pretend), Some(6), "bytes, not characters");
    }

    #[test]
    fn its_cost_is_bounded() {
        let asked = Cell::new(0);
        let counting = |text: &str| {
            asked.set(asked.get() + 1);
            pretend(text)
        };
        // A wrong line of 2000 bytes, 400 words: a binary search.
        let mut line: String = (0..399).map(|n| alloc::format!("w{n:03} ")).collect();
        line.push_str(")");
        assert!(line.len() <= CHECK_MAX);
        assert_eq!(first_error(&line, counting), Some(line.len() - 1));
        assert!(asked.get() <= 2 + 10, "{} verdicts for 400 words", asked.get());
        // A right one: one verdict. A longer one: none.
        asked.set(0);
        assert_eq!(first_error("echo a b", counting), None);
        assert_eq!(asked.get(), 1);
        asked.set(0);
        let long = "x ".repeat(CHECK_MAX);
        assert_eq!(first_error(&long, counting), None);
        assert_eq!(asked.get(), 0);
    }

    #[test]
    fn what_ends_too_soon() {
        assert!(ends_too_soon("the end where 'fi' should be"));
        assert!(!ends_too_soon("the end after '>', where a file should be"));
        assert!(ends_too_soon("a \\ at the end"));
        assert!(!ends_too_soon("'fi' where a command should be"));
    }
}
