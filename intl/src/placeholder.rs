//! A translation may not change what is formatted (design section 4).
//! Checked at each lookup against the caller's own strings, in the
//! syntax of the API that looked - a `.mo` does not say which a
//! message is in, and its plural original is the catalogue's to say, so
//! neither can be taken from the file (the review's findings 9 and 10):
//!
//! - **C's printf** (`printf_matches`, for gettext in libc): parsed as
//!   TheTaaJ's printf parses (libc/c/format.c): flags `- 0 + space #`,
//!   a width or `*`, a precision or `.*`, a length `hh h l ll z j t L`,
//!   a conversion `d i u x X o c s p f F e E g G a A`. Each directive
//!   is reduced to what it takes from the arguments (its `*`s, its
//!   length, its conversion's class) and the translation's list must
//!   equal the original's, in order - for a plural form, a leading
//!   part of it: C ignores arguments past the format's last ("one file"
//!   for "%d files"), where one left out before another shifts the rest.
//!   In a translation, every `%` must be `%%` or a whole directive: an
//!   unknown conversion, `%n`, a position `n$`, or a `%` at the end is
//!   refused - libc's printf would still take a `*`'s argument for an
//!   unknown conversion, and what it does with the rest is not this
//!   check's to guess (finding 11).
//! - **Rust's braces** (`braces_match`, for `tr!` and the rest):
//!   `{name}` and `{}` are placeholders, `{{` and `}}` plain braces.
//!   The translation must use the same set of names (a plural form: a
//!   part of it), each at most as many times as the original does - a
//!   4096-byte `{x}{x}{x}...` filled with a long value would ask for
//!   megabytes (finding 14). Any other brace is text, and there must be
//!   as many of each kind as in the original. `fill` substitutes by
//!   name, so the order is free.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{Display, Write};

/// What a printf directive takes: its `*`s, its length, its class.
type Takes<'a> = (u8, &'a str, u8);

/// The directives of `text`, in order; None if any `%` in it is not
/// `%%` or a whole directive TheTaaJ's printf knows, or is `%n`.
fn directives(text: &str) -> Option<Vec<Takes<'_>>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = bytes.get(at..)?.iter().position(|&b| b == b'%') {
        let mut i = at + found + 1;
        if bytes.get(i) == Some(&b'%') {
            at = i + 1;
            continue;
        }
        while matches!(bytes.get(i), Some(b'-' | b'0' | b'+' | b' ' | b'#')) {
            i += 1;
        }
        let mut stars = 0u8;
        if bytes.get(i) == Some(&b'*') {
            stars += 1;
            i += 1;
        } else {
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        if bytes.get(i) == Some(&b'.') {
            i += 1;
            if bytes.get(i) == Some(&b'*') {
                stars += 1;
                i += 1;
            } else {
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
        }
        let length_start = i;
        for modifier in ["hh", "ll", "h", "l", "z", "j", "t", "L"] {
            if bytes.get(i..)?.starts_with(modifier.as_bytes()) {
                i += modifier.len();
                break;
            }
        }
        let length = text.get(length_start..i)?;
        let class = match bytes.get(i)? {
            b'd' | b'i' => 0,
            b'u' | b'o' | b'x' | b'X' => 1,
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => 2,
            b'c' => 3,
            b's' => 4,
            b'p' => 5,
            _ => return None,
        };
        out.push((stars, length, class));
        at = i + 1;
    }
    Some(out)
}

/// Whether `translation` may be given to printf where the caller gives
/// `original`. `part`: a plural form, which may leave out trailing
/// arguments.
pub fn printf_matches(original: &str, translation: &str, part: bool) -> bool {
    let (Some(theirs), Some(ours)) = (directives(original), directives(translation)) else { return false };
    if part { theirs.starts_with(&ours) } else { theirs == ours }
}

/// The placeholders of `text` ("" for `{}`), sorted, each as often as
/// it is there; and how many other `{` and `}` it has.
fn names(text: &str) -> (Vec<&str>, usize, usize) {
    let bytes = text.as_bytes();
    let (mut out, mut open, mut close) = (Vec::new(), 0, 0);
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'{' if bytes.get(at + 1) == Some(&b'{') => at += 2,
            b'}' if bytes.get(at + 1) == Some(&b'}') => at += 2,
            b'{' => {
                let length = bytes[at + 1..].iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'_').count();
                if bytes.get(at + 1 + length) == Some(&b'}') {
                    out.push(&text[at + 1..at + 1 + length]);
                    at += length + 2;
                } else {
                    open += 1;
                    at += 1;
                }
            }
            b'}' => {
                close += 1;
                at += 1;
            }
            _ => at += 1,
        }
    }
    out.sort_unstable();
    (out, open, close)
}

/// Whether `translation` may stand for `original` in a Rust message.
/// `part`: a plural form, which may leave out names.
pub fn braces_match(original: &str, translation: &str, part: bool) -> bool {
    let (theirs, open, close) = names(original);
    let (ours, our_open, our_close) = names(translation);
    if (open, close) != (our_open, our_close) {
        return false;
    }
    let count = |list: &[&str], name: &str| list.iter().filter(|n| **n == name).count();
    let mut distinct = ours.clone();
    distinct.dedup();
    let within = distinct.iter().all(|name| (1..=count(&theirs, name)).contains(&count(&ours, name)));
    if part {
        return within;
    }
    let mut wanted = theirs.clone();
    wanted.dedup();
    within && wanted == distinct
}

/// `template` with each `{name}` replaced by the argument of that name
/// (`{}` by the one named ""), `{{` and `}}` by a brace. A placeholder
/// with no argument, and a lone brace, are left as written. Never reads
/// anything but `arguments`.
///
/// What is written stops at FILLED_MAX bytes (a char boundary): a
/// value is the program's, but a translation decides how often it is
/// put.
pub fn fill(template: &str, arguments: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let bytes = template.as_bytes();
    let mut at = 0;
    let mut plain = 0;
    while at < bytes.len() {
        let (skip, put): (usize, Option<&dyn Display>) = match bytes[at] {
            b'{' if bytes.get(at + 1) == Some(&b'{') => (2, None),
            b'}' if bytes.get(at + 1) == Some(&b'}') => (2, None),
            b'{' => {
                let length = bytes[at + 1..].iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'_').count();
                let name = &template[at + 1..at + 1 + length];
                match (bytes.get(at + 1 + length), arguments.iter().find(|(n, _)| *n == name)) {
                    (Some(b'}'), Some((_, value))) => (length + 2, Some(*value)),
                    _ => {
                        at += 1;
                        continue;
                    }
                }
            }
            _ => {
                at += 1;
                continue;
            }
        };
        out.push_str(&template[plain..at]);
        match put {
            Some(value) => {
                let _ = write!(Capped(&mut out), "{value}");
            }
            // `{{` or `}}`: one brace.
            None => out.push(char::from(bytes[at])),
        }
        at += skip;
        plain = at;
    }
    out.push_str(&template[plain..]);
    if out.len() > FILLED_MAX {
        let mut end = FILLED_MAX;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    out
}

/// The most bytes `fill` gives.
pub const FILLED_MAX: usize = 64 * 1024;

/// A String written to no further than FILLED_MAX.
struct Capped<'a>(&'a mut String);

impl Write for Capped<'_> {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let room = FILLED_MAX.saturating_sub(self.0.len());
        let mut end = text.len().min(room);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.0.push_str(&text[..end]);
        if end < text.len() { Err(core::fmt::Error) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printf_must_take_the_same_arguments() {
        let m = |a, b| printf_matches(a, b, false);
        assert!(m("%d files in %s", "%d Dateien in %s"));
        assert!(m("%5.2f%%", "%-8.1f %%"), "flags, width and precision may differ");
        assert!(!m("%s has %d", "%d hat %s"), "types swapped");
        assert!(!m("%d", "%ld") && !m("%d", "%u") && !m("%d", "%c") && !m("%c", "%lc") && !m("%s", "%ls"));
        assert!(!m("%s", "%s %s") && !m("%s %s", "%s"));
        assert!(!m("%*d", "%d"), "a star takes an argument");
        assert!(!m("%s", "%n") && !m("%n", "%n"), "%n is not TheTaaJ's, and writes");
        assert!(!m("%s %d", "%2$d %1$s"), "no positions in TheTaaJ's printf");
        assert!(!m("text", "%s"), "a directive from nowhere");
        assert!(m("%lld and %zu", "%lld und %zu"));
        assert!(!m("%hhd", "%hd"));
        assert!(!m("100%!", "100%'s"), "the ' flag is not libc's: refused, not guessed");
        assert!(!m("50%", "50 %"), "a % at the end is not a directive");
        assert!(!m("%m", "%m") && !m("%q", "%q") && !m("%qd", "%qd") && !m("%C", "%C"), "unknown to libc's printf");
        assert!(m("no percent", "kein Prozent") && m("100%%", "100 %%"));
    }

    #[test]
    fn plural_forms_may_leave_out_trailing_arguments_only() {
        assert!(printf_matches("%d files", "eine Datei", true));
        assert!(printf_matches("%s: %d files", "%s: eine Datei", true));
        assert!(!printf_matches("%d file in %s", "eine Datei in %s", true), "the first left out shifts the rest");
        assert!(!printf_matches("%d files", "eine Datei", false), "not for a singular message");
        assert!(braces_match("{n} files", "eine Datei", true));
        assert!(!braces_match("{n} files", "{count} Dateien", true));
    }

    #[test]
    fn rust_messages_are_not_read_as_printf() {
        // The review's finding 9: a % beside a space in a Rust message.
        assert!(braces_match("70% done", "70 % erledigt", false));
        assert!(braces_match("{n}% of {total}", "{n} % von {total}", false));
        assert!(braces_match("Volume: {level}%, muted", "Lautstärke: {level} %, stumm", false));
    }

    #[test]
    fn names_must_be_the_same_set_and_not_repeated_more() {
        let m = |a, b| braces_match(a, b, false);
        assert!(m("Remove {name}?", "{name} entfernen?"));
        assert!(m("{a} and {b}", "{b} und {a}"));
        assert!(!m("{a} and {b}", "{b} und {a} und {a}"), "more often than the original");
        assert!(m("{a} {a}", "{a}-{a}"));
        assert!(!braces_match("{x}", &"{x}".repeat(1300), false), "the amplification of finding 14");
        assert!(!m("Remove {name}?", "Entfernen?"));
        assert!(!m("Remove {name}?", "{path} entfernen?"));
        assert!(!m("Remove?", "{name} entfernen?"));
        assert!(m("{{literal}}", "{{wörtlich}}"), "escaped braces are text");
        assert!(m("{}", "{}") && !m("{}", "{x}"));
        assert!(m("a { b", "a { b") && !m("a { b", "a } { b"), "other braces as many as in the original");
        assert!(!m("{x:>3}", "{x}"), "a format spec is text, and must stay");
    }

    #[test]
    fn odd_text_never_panics() {
        for text in ["%", "%%%", "%-", "%.", "%*", "%.*", "%l", "%ll", "%99999999999999999999d", "é%é", "%\u{1F600}", "{", "}", "{é}", "{{{", "}}}", "%5$", "%-0+ #*.*hhd"] {
            let _ = directives(text);
            let _ = names(text);
            let _ = fill(text, &[("", &1)]);
            let _ = printf_matches(text, text, false);
            let _ = braces_match(text, text, true);
        }
    }

    #[test]
    fn fill_puts_the_arguments_by_name() {
        let name = "notes.txt";
        assert_eq!(fill("Remove {name}?", &[("name", &name)]), "Remove notes.txt?");
        assert_eq!(fill("{b}-{a}-{b}", &[("a", &1), ("b", &"x")]), "x-1-x");
        assert_eq!(fill("{{not}} {x}", &[("x", &7)]), "{not} 7");
        assert_eq!(fill("{missing} and {", &[]), "{missing} and {");
        assert_eq!(fill("{}%", &[("", &70)]), "70%");
        assert_eq!(fill("ä{a}ö", &[("a", &"ü")]), "äüö");
        let long = "x".repeat(FILLED_MAX);
        assert!(fill("{a}{a}{a}", &[("a", &long.as_str())]).len() <= FILLED_MAX + 3, "cut at FILLED_MAX");
    }
}
