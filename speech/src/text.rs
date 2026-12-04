//! Text into words the rules can say: numbers written out, symbols
//! named, short words in capitals spelled, punctuation made pauses.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// What the text is said as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    /// A word in capitals, for the letter-to-sound rules.
    Word(String),
    /// Letters to be said one by one, in capitals ("CPU", a lone "x").
    Spell(String),
    /// Silence, ms.
    Pause(u16),
    /// The phrase just ended was a question.
    Question,
}

/// Pauses: between phrases (a comma), after a sentence.
pub const PHRASE_PAUSE: u16 = 160;
pub const SENTENCE_PAUSE: u16 = 320;

/// The tokens of `text`.
pub fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_alphabetic() || (c == '\'' && i > 0 && chars[i - 1].is_ascii_alphabetic()) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphabetic() || chars[i] == '\'') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            word_tokens(word.trim_end_matches('\''), &mut out);
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let digits: String = chars[start..i].iter().collect();
            number(&digits, &mut out);
            // A decimal point between digits: "point", then each digit.
            if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
                out.push(Token::Word("POINT".to_string()));
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    out.push(Token::Word(ONES[chars[i] as usize - '0' as usize].to_string()));
                    i += 1;
                }
            }
            continue;
        }
        i += 1;
        match c {
            ' ' | '\t' => {}
            '\n' | '\r' => pause(&mut out, PHRASE_PAUSE),
            ',' | ';' | ':' => pause(&mut out, PHRASE_PAUSE),
            '.' | '!' => {
                // "..." or a full stop: the end of a sentence. A dot inside
                // a name ("main.rs") is said.
                let inside = i < chars.len() && chars[i].is_ascii_alphanumeric() && i >= 2 && chars[i - 2].is_ascii_alphanumeric();
                if inside {
                    out.push(Token::Word("DOT".to_string()));
                } else {
                    pause(&mut out, SENTENCE_PAUSE);
                }
            }
            '?' => {
                out.push(Token::Question);
                pause(&mut out, SENTENCE_PAUSE);
            }
            '-' => {
                // A minus before a number; a dash between words is a pause.
                if i < chars.len() && chars[i].is_ascii_digit() && (i < 2 || !chars[i - 2].is_ascii_alphanumeric()) {
                    out.push(Token::Word("MINUS".to_string()));
                } else if i < chars.len() && chars[i].is_ascii_alphanumeric() && i >= 2 && chars[i - 2].is_ascii_alphanumeric() {
                    // "self-test": joined, no pause.
                } else {
                    pause(&mut out, PHRASE_PAUSE);
                }
            }
            '\'' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | '`' => {}
            other => {
                if let Some(name) = symbol(other) {
                    for word in name.split(' ') {
                        out.push(Token::Word(word.to_string()));
                    }
                }
            }
        }
    }
    out
}

/// The name a symbol is said by, if it has one.
pub fn symbol(c: char) -> Option<&'static str> {
    Some(match c {
        '/' => "SLASH",
        '\\' => "BACKSLASH",
        '_' => "UNDERSCORE",
        '@' => "AT",
        '#' => "HASH",
        '$' => "DOLLAR",
        '%' => "PERCENT",
        '&' => "AND",
        '*' => "STAR",
        '+' => "PLUS",
        '=' => "EQUALS",
        '<' => "LESS THAN",
        '>' => "GREATER THAN",
        '|' => "BAR",
        '~' => "TILDE",
        '^' => "CARET",
        '.' => "DOT",
        ',' => "COMMA",
        ';' => "SEMICOLON",
        ':' => "COLON",
        '!' => "BANG",
        '?' => "QUESTION",
        '-' => "DASH",
        '\'' => "QUOTE",
        '"' => "DOUBLE QUOTE",
        '(' => "OPEN PAREN",
        ')' => "CLOSE PAREN",
        '[' => "OPEN BRACKET",
        ']' => "CLOSE BRACKET",
        '{' => "OPEN BRACE",
        '}' => "CLOSE BRACE",
        '`' => "BACKTICK",
        ' ' => "SPACE",
        _ => return None,
    })
}

/// One character, as a screen reader says it when the cursor moves over
/// it: a letter by its name, a digit, a symbol by its name.
pub fn character(c: char) -> Vec<Token> {
    let mut out = Vec::new();
    if c.is_ascii_alphabetic() {
        out.push(Token::Spell(c.to_ascii_uppercase().to_string()));
    } else if c.is_ascii_digit() {
        out.push(Token::Word(ONES[c as usize - '0' as usize].to_string()));
    } else if let Some(name) = symbol(c) {
        for word in name.split(' ') {
            out.push(Token::Word(word.to_string()));
        }
    }
    out
}

fn pause(out: &mut Vec<Token>, ms: u16) {
    match out.last_mut() {
        Some(Token::Pause(last)) => *last = (*last).max(ms),
        None => {}
        _ => out.push(Token::Pause(ms)),
    }
}

/// A word as written: "TheTaaJ" and "camelCase" in their parts; capitals
/// of up to four letters, or a word with no vowel, spelled.
fn word_tokens(word: &str, out: &mut Vec<Token>) {
    if word.is_empty() {
        return;
    }
    // Split at a small letter followed by a capital: "fileMan" -> file, Man.
    let chars: Vec<char> = word.chars().collect();
    let mut start = 0;
    for i in 1..chars.len() {
        if chars[i].is_ascii_uppercase() && chars[i - 1].is_ascii_lowercase() {
            one_word(&chars[start..i], out);
            start = i;
        }
    }
    one_word(&chars[start..], out);
}

fn one_word(chars: &[char], out: &mut Vec<Token>) {
    let upper: String = chars.iter().map(|c| c.to_ascii_uppercase()).collect();
    let all_capitals = chars.len() > 1 && chars.iter().all(|c| c.is_ascii_uppercase());
    let has_vowel = upper.chars().any(|c| "AEIOUY".contains(c));
    let known = crate::rules::exception(&upper).is_some();
    if !known && ((all_capitals && chars.len() <= 4) || !has_vowel || (chars.len() == 1 && upper != "A" && upper != "I")) {
        out.push(Token::Spell(upper));
    } else {
        out.push(Token::Word(upper));
    }
}

const ONES: [&str; 20] = [
    "ZERO", "ONE", "TWO", "THREE", "FOUR", "FIVE", "SIX", "SEVEN", "EIGHT", "NINE", "TEN", "ELEVEN", "TWELVE",
    "THIRTEEN", "FOURTEEN", "FIFTEEN", "SIXTEEN", "SEVENTEEN", "EIGHTEEN", "NINETEEN",
];
const TENS: [&str; 10] = ["", "", "TWENTY", "THIRTY", "FORTY", "FIFTY", "SIXTY", "SEVENTY", "EIGHTY", "NINETY"];
const GROUPS: [&str; 5] = ["", "THOUSAND", "MILLION", "BILLION", "TRILLION"];

/// A run of digits, written out: up to 15 digits as a number ("1024" is
/// "one thousand twenty four"); a longer one, or one with a leading
/// zero, digit by digit.
fn number(digits: &str, out: &mut Vec<Token>) {
    let word = |out: &mut Vec<Token>, w: &str| out.push(Token::Word(w.to_string()));
    if digits.len() > 15 || (digits.len() > 1 && digits.starts_with('0')) {
        for d in digits.bytes() {
            word(out, ONES[(d - b'0') as usize]);
        }
        return;
    }
    let mut value: u64 = 0;
    for d in digits.bytes() {
        value = value * 10 + u64::from(d - b'0');
    }
    if value == 0 {
        word(out, "ZERO");
        return;
    }
    // Groups of three digits, the highest first.
    let mut groups = Vec::new();
    while value > 0 {
        groups.push((value % 1000) as usize);
        value /= 1000;
    }
    for (g, &part) in groups.iter().enumerate().rev() {
        if part == 0 {
            continue;
        }
        if part >= 100 {
            word(out, ONES[part / 100]);
            word(out, "HUNDRED");
        }
        let rest = part % 100;
        if rest >= 20 {
            word(out, TENS[rest / 10]);
            if rest % 10 != 0 {
                word(out, ONES[rest % 10]);
            }
        } else if rest > 0 {
            word(out, ONES[rest]);
        }
        if g > 0 {
            word(out, GROUPS[g]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str) -> std::string::String {
        let mut out = std::string::String::new();
        for t in tokens(text) {
            if !out.is_empty() {
                out.push(' ');
            }
            match t {
                Token::Word(w) => out.push_str(&w),
                Token::Spell(w) => {
                    out.push('<');
                    out.push_str(&w);
                    out.push('>');
                }
                Token::Pause(ms) => out.push_str(&std::format!("_{ms}")),
                Token::Question => out.push('?'),
            }
        }
        out
    }

    #[test]
    fn numbers_are_written_out() {
        assert_eq!(said("0"), "ZERO");
        assert_eq!(said("7"), "SEVEN");
        assert_eq!(said("13"), "THIRTEEN");
        assert_eq!(said("64"), "SIXTY FOUR");
        assert_eq!(said("100"), "ONE HUNDRED");
        assert_eq!(said("1024"), "ONE THOUSAND TWENTY FOUR");
        assert_eq!(said("2026"), "TWO THOUSAND TWENTY SIX");
        assert_eq!(said("1000000"), "ONE MILLION");
        assert_eq!(said("3.14"), "THREE POINT ONE FOUR");
        assert_eq!(said("-5"), "MINUS FIVE");
        assert_eq!(said("007"), "ZERO ZERO SEVEN");
    }

    #[test]
    fn words_capitals_and_parts() {
        assert_eq!(said("Hello, world."), "HELLO _160 WORLD _320");
        assert_eq!(said("the CPU"), "THE <CPU>");
        assert_eq!(said("fileMan"), "FILE MAN");
        assert_eq!(said("test64"), "TEST SIXTY FOUR");
        assert_eq!(said("Is it?"), "IS IT ? _320");
        assert_eq!(said("x"), "<X>");
        assert_eq!(said("a cat"), "A CAT");
    }

    #[test]
    fn symbols_in_names_are_said() {
        assert_eq!(said("/bin/sh"), "SLASH BIN SLASH <SH>");
        assert_eq!(said("main.rs"), "MAIN DOT <RS>");
        assert_eq!(said("a+b"), "A PLUS <B>");
        assert_eq!(said("self-test"), "SELF TEST");
    }

    #[test]
    fn single_characters() {
        assert_eq!(character('q'), [Token::Spell("Q".into())]);
        assert_eq!(character('4'), [Token::Word("FOUR".into())]);
        assert_eq!(character('('), [Token::Word("OPEN".into()), Token::Word("PAREN".into())]);
    }
}
