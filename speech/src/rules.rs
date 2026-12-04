//! Words to phonemes: a short list of exceptions, then the letter-to-
//! sound rules of NRL report 7948 (Elovitz, Johnson, McHugh and Shore,
//! "Automatic translation of English text to phonetics by means of
//! letter-to-sound rules", US Naval Research Laboratory, 1976). A US
//! government work, in the public domain; the table below is written out
//! again from the report's, in ARPAbet.
//!
//! Each rule is (left context, letters, right context, phonemes). The
//! word is read left to right; at each place the first rule for the
//! letter there whose letters match, and whose contexts match around
//! them, gives the phonemes, and the reading moves past its letters.
//! In a context:
//!
//!   ' '  not a letter (the word's start or end)
//!   '#'  one or more vowels (A E I O U)
//!   ':'  zero or more consonants
//!   '^'  one consonant
//!   '.'  one voiced consonant: B D V G J L M N R W Z
//!   '+'  one front vowel: E I Y
//!   '%'  (right only) a suffix: ER, E, ES, ED, ING, ELY
//!   '&'  (left only) a sibilant: S C G Z X J, or CH, SH
//!   '@'  (left only) T S R D L Z N J, or TH, CH, SH
//!   other characters are themselves.
//!
//! A left context is matched from right to left, starting at the letter
//! before the rule's letters.

use alloc::vec::Vec;

use crate::phoneme::{by_name, Phoneme};

type Rule = (&'static str, &'static str, &'static str, &'static str);

/// Words the rules say wrongly, and that a screen reader says often.
const EXCEPTIONS: &[(&str, &str)] = &[
    ("A", "AX"),
    ("ARE", "AA R"),
    ("WAS", "W AA Z"),
    ("WERE", "W ER"),
    ("HAVE", "HH AE V"),
    ("GIVE", "G IH V"),
    ("LIVE", "L IH V"),
    ("ONE", "W AH N"),
    ("TWO", "T UW"),
    ("FOUR", "F AO R"),
    ("EIGHT", "EY T"),
    ("NINE", "N AY N"),
    ("ZERO", "Z IY R OW"),
    ("THIRTEEN", "TH ER T IY N"),
    ("FOURTEEN", "F AO R T IY N"),
    ("FORTY", "F AO R T IY"),
    ("HUNDRED", "HH AH N D R IH D"),
    ("THOUSAND", "TH AW Z AX N D"),
    ("MILLION", "M IH L Y AX N"),
    ("BILLION", "B IH L Y AX N"),
    ("WINDOW", "W IH N D OW"),
    ("WINDOWS", "W IH N D OW Z"),
    ("MENU", "M EH N Y UW"),
    ("FOCUS", "F OW K AX S"),
    ("CLOSED", "K L OW Z D"),
    ("OPENED", "OW P AX N D"),
    ("SCREEN", "S K R IY N"),
    ("READER", "R IY D ER"),
    ("SETTINGS", "S EH T IH NG Z"),
    ("TERMINAL", "T ER M IH N AX L"),
    ("CALC", "K AE L K"),
    ("FILEMAN", "F AY L M AE N"),
    ("FILE", "F AY L"),
    ("COUNTER", "K AW N T ER"),
    ("DISPLAY", "D IH S P L EY"),
    ("CONTRAST", "K AA N T R AE S T"),
    ("ZOOM", "Z UW M"),
    ("LOCKED", "L AA K T"),
    ("SYSTEM", "S IH S T AX M"),
    ("TAAJ", "T AA JH"),
    ("THETAAJ", "DH AX T AA JH"),
    ("SLASH", "S L AE SH"),
    ("BACKSLASH", "B AE K S L AE SH"),
    ("UNDERSCORE", "AH N D ER S K AO R"),
    ("PAREN", "P AX R EH N"),
    ("CARET", "K EH R AX T"),
    ("TILDE", "T IH L D AX"),
    ("SEMICOLON", "S EH M IY K OW L AX N"),
    ("COLON", "K OW L AX N"),
    ("PERCENT", "P ER S EH N T"),
    ("QUOTE", "K W OW T"),
    ("DOUBLE", "D AH B AX L"),
    ("BACKTICK", "B AE K T IH K"),
    ("EQUALS", "IY K W AX L Z"),
    ("POINT", "P OY N T"),
    ("MINUS", "M AY N AX S"),
    ("HELLO", "HH AX L OW"),
    ("WORLD", "W ER L D"),
    ("YOU", "Y UW"),
    ("YOUR", "Y AO R"),
    ("TO", "T UW"),
    ("DO", "D UW"),
    ("OF", "AH V"),
    ("THE", "DH AX"),
    ("IS", "IH Z"),
    ("AS", "AE Z"),
    ("HAS", "HH AE Z"),
    ("BEEN", "B IH N"),
    ("SAYS", "S EH Z"),
    ("SAID", "S EH D"),
    ("OK", "OW K EY"),
];

/// The phonemes of an exception, if `word` is one.
pub fn exception(word: &str) -> Option<&'static str> {
    EXCEPTIONS.iter().find(|(w, _)| *w == word).map(|(_, p)| *p)
}

/// The rules, by the letter they start with ('A' at 0).
const RULES: [&[Rule]; 26] = [
    &[
        ("", "A", " ", "AX"),
        (" ", "ARE", " ", "AA R"),
        (" ", "AR", "O", "AX R"),
        ("", "AR", "#", "EH R"),
        ("^", "AS", "#", "EY S"),
        ("", "A", "WA", "AX"),
        ("", "AW", "", "AO"),
        (" :", "ANY", "", "EH N IY"),
        ("", "A", "^+#", "EY"),
        ("#:", "ALLY", "", "AX L IY"),
        (" ", "AL", "#", "AX L"),
        ("", "AGAIN", "", "AX G EH N"),
        ("#:", "AG", "E", "IH JH"),
        ("", "A", "^+:#", "AE"),
        (" :", "A", "^+ ", "EY"),
        ("", "A", "^%", "EY"),
        (" ", "ARR", "", "AX R"),
        ("", "ARR", "", "AE R"),
        (" :", "AR", " ", "AA R"),
        ("", "AR", " ", "ER"),
        ("", "AR", "", "AA R"),
        ("", "AIR", "", "EH R"),
        ("", "AI", "", "EY"),
        ("", "AY", "", "EY"),
        ("", "AU", "", "AO"),
        ("#:", "AL", " ", "AX L"),
        ("#:", "ALS", " ", "AX L Z"),
        ("", "ALK", "", "AO K"),
        ("", "AL", "^", "AO L"),
        (" :", "ABLE", "", "EY B AX L"),
        ("", "ABLE", "", "AX B AX L"),
        ("", "ANG", "+", "EY N JH"),
        ("", "A", "", "AE"),
    ],
    &[
        (" ", "BE", "^#", "B IH"),
        ("", "BEING", "", "B IY IH NG"),
        (" ", "BOTH", " ", "B OW TH"),
        (" ", "BUS", "#", "B IH Z"),
        ("", "BUIL", "", "B IH L"),
        ("", "B", "", "B"),
    ],
    &[
        (" ", "CH", "^", "K"),
        ("^E", "CH", "", "K"),
        ("", "CH", "", "CH"),
        (" S", "CI", "#", "S AY"),
        ("", "CI", "A", "SH"),
        ("", "CI", "O", "SH"),
        ("", "CI", "EN", "SH"),
        ("", "C", "+", "S"),
        ("", "CK", "", "K"),
        ("", "COM", "%", "K AH M"),
        ("", "C", "", "K"),
    ],
    &[
        ("#:", "DED", " ", "D IH D"),
        (".E", "D", " ", "D"),
        ("#:^E", "D", " ", "T"),
        (" ", "DE", "^#", "D IH"),
        (" ", "DO", " ", "D UW"),
        (" ", "DOES", "", "D AH Z"),
        (" ", "DOING", "", "D UW IH NG"),
        (" ", "DOW", "", "D AW"),
        ("", "DU", "A", "JH UW"),
        ("", "D", "", "D"),
    ],
    &[
        ("#:", "E", " ", ""),
        ("'^:", "E", " ", ""),
        (" :", "E", " ", "IY"),
        ("#", "ED", " ", "D"),
        ("#:", "E", "D ", ""),
        ("", "EV", "ER", "EH V"),
        ("", "E", "^%", "IY"),
        ("", "ERI", "#", "IY R IY"),
        ("", "ERI", "", "EH R IH"),
        ("#:", "ER", "#", "ER"),
        ("", "ER", "#", "EH R"),
        ("", "ER", "", "ER"),
        (" ", "EVEN", "", "IY V EH N"),
        ("#:", "E", "W", ""),
        ("@", "EW", "", "UW"),
        ("", "EW", "", "Y UW"),
        ("", "E", "O", "IY"),
        ("#:&", "ES", " ", "IH Z"),
        ("#:", "E", "S ", ""),
        ("#:", "ELY", " ", "L IY"),
        ("#:", "EMENT", "", "M EH N T"),
        ("", "EFUL", "", "F UH L"),
        ("", "EE", "", "IY"),
        ("", "EARN", "", "ER N"),
        (" ", "EAR", "^", "ER"),
        ("", "EAD", "", "EH D"),
        ("#:", "EA", " ", "IY AX"),
        ("", "EA", "SU", "EH"),
        ("", "EA", "", "IY"),
        ("", "EIGH", "", "EY"),
        ("", "EI", "", "IY"),
        (" ", "EYE", "", "AY"),
        ("", "EY", "", "IY"),
        ("", "EU", "", "Y UW"),
        ("", "E", "", "EH"),
    ],
    &[("", "FUL", "", "F UH L"), ("", "F", "", "F")],
    &[
        ("", "GIV", "", "G IH V"),
        (" ", "G", "I^", "G"),
        ("", "GE", "T", "G EH"),
        ("SU", "GGES", "", "G JH EH S"),
        ("", "GG", "", "G"),
        (" B#", "G", "", "G"),
        ("", "G", "+", "JH"),
        ("", "GREAT", "", "G R EY T"),
        ("#", "GH", "", ""),
        ("", "G", "", "G"),
    ],
    &[
        (" ", "HAV", "", "HH AE V"),
        (" ", "HERE", "", "HH IY R"),
        (" ", "HOUR", "", "AW ER"),
        ("", "HOW", "", "HH AW"),
        ("", "H", "#", "HH"),
        ("", "H", "", ""),
    ],
    &[
        (" ", "IN", "", "IH N"),
        (" ", "I", " ", "AY"),
        ("", "IN", "D", "AY N"),
        ("", "IER", "", "IY ER"),
        ("#:R", "IED", "", "IY D"),
        ("", "IED", " ", "AY D"),
        ("", "IEN", "", "IY EH N"),
        ("", "IE", "T", "AY EH"),
        (" :", "I", "%", "AY"),
        ("", "I", "%", "IY"),
        ("", "IE", "", "IY"),
        ("", "I", "^+:#", "IH"),
        ("", "IR", "#", "AY R"),
        ("", "IZ", "%", "AY Z"),
        ("", "IS", "%", "AY Z"),
        ("", "I", "D%", "AY"),
        ("+^", "I", "^+", "IH"),
        ("", "I", "T%", "AY"),
        ("#:^", "I", "^+", "IH"),
        ("", "I", "^+", "AY"),
        ("", "IR", "", "ER"),
        ("", "IGH", "", "AY"),
        ("", "ILD", "", "AY L D"),
        ("", "IGN", " ", "AY N"),
        ("", "IGN", "^", "AY N"),
        ("", "IGN", "%", "AY N"),
        ("", "IQUE", "", "IY K"),
        ("", "I", "", "IH"),
    ],
    &[("", "J", "", "JH")],
    &[(" ", "K", "N", ""), ("", "K", "", "K")],
    &[
        ("", "LO", "C#", "L OW"),
        ("L", "L", "", ""),
        ("#:^", "L", "%", "AX L"),
        ("", "LEAD", "", "L IY D"),
        ("", "L", "", "L"),
    ],
    &[("", "MOV", "", "M UW V"), ("", "M", "", "M")],
    &[
        ("E", "NG", "+", "N JH"),
        ("", "NG", "R", "NG G"),
        ("", "NG", "#", "NG G"),
        ("", "NGL", "%", "NG G AX L"),
        ("", "NG", "", "NG"),
        ("", "NK", "", "NG K"),
        (" ", "NOW", " ", "N AW"),
        ("", "N", "", "N"),
    ],
    &[
        ("", "OF", " ", "AX V"),
        ("", "OROUGH", "", "ER OW"),
        ("#:", "OR", " ", "ER"),
        ("#:", "ORS", " ", "ER Z"),
        ("", "OR", "", "AO R"),
        (" ", "ONE", "", "W AH N"),
        ("", "OW", "", "OW"),
        (" ", "OVER", "", "OW V ER"),
        ("", "OV", "", "AH V"),
        ("", "O", "^%", "OW"),
        ("", "O", "^EN", "OW"),
        ("", "O", "^I#", "OW"),
        ("", "OL", "D", "OW L"),
        ("", "OUGHT", "", "AO T"),
        ("", "OUGH", "", "AH F"),
        (" ", "OU", "", "AW"),
        ("H", "OU", "S#", "AW"),
        ("", "OUS", "", "AX S"),
        ("", "OUR", "", "AO R"),
        ("", "OULD", "", "UH D"),
        ("^", "OU", "^L", "AH"),
        ("", "OUP", "", "UW P"),
        ("", "OU", "", "AW"),
        ("", "OY", "", "OY"),
        ("", "OING", "", "OW IH NG"),
        ("", "OI", "", "OY"),
        ("", "OOR", "", "AO R"),
        ("", "OOK", "", "UH K"),
        ("", "OOD", "", "UH D"),
        ("", "OO", "", "UW"),
        ("", "O", "E", "OW"),
        ("", "O", " ", "OW"),
        ("", "OA", "", "OW"),
        (" ", "ONLY", "", "OW N L IY"),
        (" ", "ONCE", "", "W AH N S"),
        ("", "ON'T", "", "OW N T"),
        ("C", "O", "N", "AA"),
        ("", "O", "NG", "AO"),
        (" :^", "O", "N", "AH"),
        ("I", "ON", "", "AX N"),
        ("#:", "ON", " ", "AX N"),
        ("#^", "ON", "", "AX N"),
        ("", "O", "ST ", "OW"),
        ("", "OF", "^", "AO F"),
        ("", "OTHER", "", "AH DH ER"),
        ("", "OSS", " ", "AO S"),
        ("#:^", "OM", "", "AH M"),
        ("", "O", "", "AA"),
    ],
    &[
        ("", "PH", "", "F"),
        ("", "PEOP", "", "P IY P"),
        ("", "POW", "", "P AW"),
        ("", "PUT", " ", "P UH T"),
        ("", "P", "", "P"),
    ],
    &[("", "QUAR", "", "K W AO R"), ("", "QU", "", "K W"), ("", "Q", "", "K")],
    &[(" ", "RE", "^#", "R IY"), ("", "R", "", "R")],
    &[
        ("", "SH", "", "SH"),
        ("#", "SION", "", "ZH AX N"),
        ("", "SOME", "", "S AH M"),
        ("#", "SUR", "#", "ZH ER"),
        ("", "SUR", "#", "SH ER"),
        ("#", "SU", "#", "ZH UW"),
        ("#", "SSU", "#", "SH UW"),
        ("#", "SED", " ", "Z D"),
        ("#", "S", "#", "Z"),
        ("", "SAID", "", "S EH D"),
        ("^", "SION", "", "SH AX N"),
        ("", "S", "S", ""),
        (".", "S", " ", "Z"),
        ("#:.E", "S", " ", "Z"),
        ("#:^##", "S", " ", "Z"),
        ("#:^#", "S", " ", "S"),
        ("U", "S", " ", "S"),
        (" :#", "S", " ", "Z"),
        (" ", "SCH", "", "S K"),
        ("", "S", "C+", ""),
        ("#", "SM", "", "Z M"),
        ("#", "SN", "'", "Z AX N"),
        ("", "S", "", "S"),
    ],
    &[
        (" ", "THE", " ", "DH AX"),
        ("", "TO", " ", "T UW"),
        ("", "THAT", " ", "DH AE T"),
        (" ", "THIS", " ", "DH IH S"),
        (" ", "THEY", "", "DH EY"),
        (" ", "THERE", "", "DH EH R"),
        ("", "THER", "", "DH ER"),
        ("", "THEIR", "", "DH EH R"),
        (" ", "THAN", " ", "DH AE N"),
        (" ", "THEM", " ", "DH EH M"),
        ("", "THESE", " ", "DH IY Z"),
        (" ", "THEN", "", "DH EH N"),
        ("", "THROUGH", "", "TH R UW"),
        ("", "THOSE", "", "DH OW Z"),
        ("", "THOUGH", " ", "DH OW"),
        (" ", "THUS", "", "DH AH S"),
        ("", "TH", "", "TH"),
        ("#:", "TED", " ", "T IH D"),
        ("S", "TI", "#N", "CH"),
        ("", "TI", "O", "SH"),
        ("", "TI", "A", "SH"),
        ("", "TIEN", "", "SH AX N"),
        ("", "TUR", "#", "CH ER"),
        ("", "TU", "A", "CH UW"),
        (" ", "TWO", "", "T UW"),
        ("", "T", "", "T"),
    ],
    &[
        (" ", "UN", "I", "Y UW N"),
        (" ", "UN", "", "AH N"),
        (" ", "UPON", "", "AX P AO N"),
        ("@", "UR", "#", "UH R"),
        ("", "UR", "#", "Y UH R"),
        ("", "UR", "", "ER"),
        ("", "U", "^ ", "AH"),
        ("", "U", "^^", "AH"),
        ("", "UY", "", "AY"),
        (" G", "U", "#", ""),
        ("G", "U", "%", ""),
        ("G", "U", "#", "W"),
        ("#N", "U", "", "Y UW"),
        ("@", "U", "", "UW"),
        ("", "U", "", "Y UW"),
    ],
    &[("", "VIEW", "", "V Y UW"), ("", "V", "", "V")],
    &[
        (" ", "WERE", "", "W ER"),
        ("", "WA", "S", "W AA"),
        ("", "WA", "T", "W AA"),
        ("", "WHERE", "", "W EH R"),
        ("", "WHAT", "", "W AA T"),
        ("", "WHOL", "", "HH OW L"),
        ("", "WHO", "", "HH UW"),
        ("", "WH", "", "W"),
        ("", "WAR", "", "W AO R"),
        ("", "WOR", "^", "W ER"),
        ("", "WR", "", "R"),
        ("", "W", "", "W"),
    ],
    &[("", "X", "", "K S")],
    &[
        ("", "YOUNG", "", "Y AH NG"),
        (" ", "YOU", "", "Y UW"),
        (" ", "YES", "", "Y EH S"),
        (" ", "Y", "", "Y"),
        ("#:^", "Y", " ", "IY"),
        ("#:^", "Y", "I", "IY"),
        (" :", "Y", " ", "AY"),
        (" :", "Y", "#", "AY"),
        (" :", "Y", "^+:#", "IH"),
        (" :", "Y", "^#", "AY"),
        ("", "Y", "", "IH"),
    ],
    &[("", "Z", "", "Z")],
];

fn is_vowel(c: u8) -> bool {
    matches!(c, b'A' | b'E' | b'I' | b'O' | b'U')
}

fn is_consonant(c: u8) -> bool {
    c.is_ascii_uppercase() && !is_vowel(c)
}

fn is_voiced(c: u8) -> bool {
    matches!(c, b'B' | b'D' | b'V' | b'G' | b'J' | b'L' | b'M' | b'N' | b'R' | b'W' | b'Z')
}

fn is_front(c: u8) -> bool {
    matches!(c, b'E' | b'I' | b'Y')
}

/// Whether `pattern`, read right to left, matches the letters of `word`
/// ending just before `end` (exclusive). The word is padded with spaces.
fn left_matches(pattern: &[u8], word: &[u8], end: usize) -> bool {
    let mut at = end as isize - 1; // the letter being looked at
    let char_at = |i: isize| if i < 0 { b' ' } else { word[i as usize] };
    for &p in pattern.iter().rev() {
        match p {
            b' ' => {
                if char_at(at).is_ascii_alphabetic() {
                    return false;
                }
                at -= 1;
            }
            b'#' => {
                if !is_vowel(char_at(at)) {
                    return false;
                }
                at -= 1;
                while is_vowel(char_at(at)) {
                    at -= 1;
                }
            }
            b':' => {
                while is_consonant(char_at(at)) {
                    at -= 1;
                }
            }
            b'^' => {
                if !is_consonant(char_at(at)) {
                    return false;
                }
                at -= 1;
            }
            b'.' => {
                if !is_voiced(char_at(at)) {
                    return false;
                }
                at -= 1;
            }
            b'+' => {
                if !is_front(char_at(at)) {
                    return false;
                }
                at -= 1;
            }
            b'&' => {
                let c = char_at(at);
                if c == b'H' && matches!(char_at(at - 1), b'C' | b'S') {
                    at -= 2;
                } else if matches!(c, b'S' | b'C' | b'G' | b'Z' | b'X' | b'J') {
                    at -= 1;
                } else {
                    return false;
                }
            }
            b'@' => {
                let c = char_at(at);
                if c == b'H' && matches!(char_at(at - 1), b'T' | b'C' | b'S') {
                    at -= 2;
                } else if matches!(c, b'T' | b'S' | b'R' | b'D' | b'L' | b'Z' | b'N' | b'J') {
                    at -= 1;
                } else {
                    return false;
                }
            }
            literal => {
                if char_at(at) != literal {
                    return false;
                }
                at -= 1;
            }
        }
    }
    true
}

/// Whether `pattern` matches the letters of `word` from `start` on.
fn right_matches(pattern: &[u8], word: &[u8], start: usize) -> bool {
    let mut at = start;
    let char_at = |i: usize| word.get(i).copied().unwrap_or(b' ');
    let mut p = 0;
    while p < pattern.len() {
        match pattern[p] {
            b' ' => {
                if char_at(at).is_ascii_alphabetic() {
                    return false;
                }
                at += 1;
            }
            b'#' => {
                if !is_vowel(char_at(at)) {
                    return false;
                }
                at += 1;
                while is_vowel(char_at(at)) {
                    at += 1;
                }
            }
            b':' => {
                while is_consonant(char_at(at)) {
                    at += 1;
                }
            }
            b'^' => {
                if !is_consonant(char_at(at)) {
                    return false;
                }
                at += 1;
            }
            b'.' => {
                if !is_voiced(char_at(at)) {
                    return false;
                }
                at += 1;
            }
            b'+' => {
                if !is_front(char_at(at)) {
                    return false;
                }
                at += 1;
            }
            b'%' => {
                // The longest suffix that is there: ING, ELY, then ER, ES,
                // ED, then E.
                let rest = &word[at.min(word.len())..];
                let len = if rest.starts_with(b"ING") || rest.starts_with(b"ELY") {
                    3
                } else if rest.starts_with(b"ER") || rest.starts_with(b"ES") || rest.starts_with(b"ED") {
                    2
                } else if rest.starts_with(b"E") {
                    1
                } else {
                    return false;
                };
                at += len;
            }
            literal => {
                if char_at(at) != literal {
                    return false;
                }
                at += 1;
            }
        }
        p += 1;
    }
    true
}

fn push_names(names: &str, out: &mut Vec<Phoneme>) {
    for name in names.split(' ').filter(|n| !n.is_empty()) {
        if let Some(p) = by_name(name) {
            out.push(p);
        }
    }
}

/// The phonemes of `word` (capitals, maybe an apostrophe), appended to
/// `out`.
pub fn word(word: &str, out: &mut Vec<Phoneme>) {
    if let Some(names) = exception(word) {
        push_names(names, out);
        return;
    }
    let letters = word.as_bytes();
    let mut at = 0;
    while at < letters.len() {
        let c = letters[at];
        if !c.is_ascii_uppercase() {
            at += 1; // an apostrophe: no sound of its own
            continue;
        }
        let rules = RULES[(c - b'A') as usize];
        let mut matched = false;
        for &(left, middle, right, names) in rules {
            let m = middle.as_bytes();
            if letters[at..].starts_with(m)
                && left_matches(left.as_bytes(), letters, at)
                && right_matches(right.as_bytes(), letters, at + m.len())
            {
                push_names(names, out);
                at += m.len();
                matched = true;
                break;
            }
        }
        if !matched {
            at += 1; // every letter's last rule matches alone; never here
        }
    }
}

/// The name of a letter, as said when spelling ("CPU": "see pee you").
pub fn letter(letter: char, out: &mut Vec<Phoneme>) {
    const NAMES: [&str; 26] = [
        "EY", "B IY", "S IY", "D IY", "IY", "EH F", "JH IY", "EY CH", "AY", "JH EY", "K EY", "EH L", "EH M", "EH N",
        "OW", "P IY", "K Y UW", "AA R", "EH S", "T IY", "Y UW", "V IY", "D AH B AX L Y UW", "EH K S", "W AY", "Z IY",
    ];
    let c = letter.to_ascii_uppercase();
    if c.is_ascii_uppercase() {
        push_names(NAMES[(c as u8 - b'A') as usize], out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phoneme::names;

    fn say(w: &str) -> std::string::String {
        let mut out = Vec::new();
        word(w, &mut out);
        names(&out)
    }

    #[test]
    fn every_letter_has_a_last_rule_that_always_matches() {
        for (i, rules) in RULES.iter().enumerate() {
            let last = rules.last().unwrap();
            let c = (b'A' + i as u8) as char;
            assert_eq!(last.1, c.to_string(), "the last rule for {c}");
            assert!(last.0.is_empty() && last.2.is_empty(), "the last rule for {c} has a context");
            for rule in rules.iter() {
                assert!(rule.1.starts_with(c), "rule {rule:?} under {c}");
                let mut out = Vec::new();
                push_names(rule.3, &mut out);
                assert_eq!(out.len(), rule.3.split(' ').filter(|n| !n.is_empty()).count(), "a phoneme in {rule:?} is not known");
            }
        }
        for (w, p) in EXCEPTIONS {
            let mut out = Vec::new();
            push_names(p, &mut out);
            assert_eq!(out.len(), p.split(' ').count(), "a phoneme in the exception {w} is not known");
        }
    }

    #[test]
    fn common_words() {
        assert_eq!(say("CAT"), "K AE T");
        assert_eq!(say("THE"), "DH AX");
        assert_eq!(say("THIS"), "DH IH S");
        assert_eq!(say("MAKE"), "M EY K");
        assert_eq!(say("TIME"), "T AY M");
        assert_eq!(say("SPEAK"), "S P IY K");
        assert_eq!(say("SHIP"), "SH IH P");
        assert_eq!(say("NIGHT"), "N AY T");
        assert_eq!(say("BOOK"), "B UH K");
        assert_eq!(say("MOON"), "M UW N");
        assert_eq!(say("PHONE"), "F OW N");
        assert_eq!(say("STATION"), "S T EY SH AX N");
        assert_eq!(say("KNOW"), "N OW");
        assert_eq!(say("WRITE"), "R AY T");
        assert_eq!(say("EDIT"), "EH D IH T");
        assert_eq!(say("OPEN"), "OW P EH N");
        assert_eq!(say("CLOSE"), "K L OW Z"); // the verb, as in "close the window"
        assert_eq!(say("SHELL"), "SH EH L");
        assert_eq!(say("WINDOW"), "W IH N D OW");
    }

    #[test]
    fn letters_are_named() {
        let mut out = Vec::new();
        for c in "CPU".chars() {
            letter(c, &mut out);
        }
        assert_eq!(names(&out), "S IY P IY Y UW");
    }
}
