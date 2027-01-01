//! Korean typed on the two-set layout (dubeolsik, KS X 5002): the
//! layout every Korean keyboard has, its consonants under the left
//! hand and its vowels under the right (ime-3, K234).
//!
//! Each key is a jamo - a letter of Hangul - and the jamo are put
//! together into syllable blocks as they are typed: an initial
//! consonant, a vowel, and perhaps a final consonant ("dkssud" is
//! ㅇㅏㄴㄴㅕㅇ, 안녕). The rules are those of every two-set input
//! method:
//! - a vowel after a syllable that has a final consonant takes that
//!   consonant as its own initial (ㄱㅏㅂ then ㅏ: 갑 becomes 가바), the
//!   second half of a double final if it was one (ㄱㅏㄹㄱ then ㅏ: 갉
//!   becomes 갈가);
//! - two vowels that make one join (ㅗ ㅏ: ㅘ), as two finals that make
//!   one do (ㄹ ㄱ: ㄺ);
//! - anything else starts a new syllable, and a jamo standing alone is
//!   shown as itself (the compatibility jamo, U+3131 to U+3163).
//!
//! Syllables are made by Unicode's arithmetic (U+AC00 + (initial x 21 +
//! vowel) x 28 + final), so every one of the 11172 can be typed. The
//! disk's Korean font has KS X 1001's 2350, all Korean text in practice
//! (tools/make-fonts.py); a rarer one is typed right but shown as a box.
//!
//! The keys stay the composition (the ime machine's letters); the
//! syllables are worked out from them each time, so Backspace takes back
//! the last jamo typed, as Korean input methods do, not a whole syllable.

/// The jamo on key `key` of a US keyboard, or None. Shift gives the
/// five tense consonants (ㅃ ㅉ ㄸ ㄲ ㅆ) and two vowels (ㅒ ㅖ); any
/// other capital is its small letter's jamo.
pub fn jamo(key: u8) -> Option<char> {
    let jamo = match key {
        b'Q' => 'ㅃ',
        b'W' => 'ㅉ',
        b'E' => 'ㄸ',
        b'R' => 'ㄲ',
        b'T' => 'ㅆ',
        b'O' => 'ㅒ',
        b'P' => 'ㅖ',
        b'A'..=b'Z' => return jamo(key.to_ascii_lowercase()),
        b'q' => 'ㅂ',
        b'w' => 'ㅈ',
        b'e' => 'ㄷ',
        b'r' => 'ㄱ',
        b't' => 'ㅅ',
        b'y' => 'ㅛ',
        b'u' => 'ㅕ',
        b'i' => 'ㅑ',
        b'o' => 'ㅐ',
        b'p' => 'ㅔ',
        b'a' => 'ㅁ',
        b's' => 'ㄴ',
        b'd' => 'ㅇ',
        b'f' => 'ㄹ',
        b'g' => 'ㅎ',
        b'h' => 'ㅗ',
        b'j' => 'ㅓ',
        b'k' => 'ㅏ',
        b'l' => 'ㅣ',
        b'z' => 'ㅋ',
        b'x' => 'ㅌ',
        b'c' => 'ㅊ',
        b'v' => 'ㅍ',
        b'b' => 'ㅠ',
        b'n' => 'ㅜ',
        b'm' => 'ㅡ',
        _ => return None,
    };
    Some(jamo)
}

/// The initial consonants, in Unicode's order.
const INITIALS: &str = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";
/// The vowels, in Unicode's order (also the compatibility jamo's).
const VOWELS: &str = "ㅏㅐㅑㅒㅓㅔㅕㅖㅗㅘㅙㅚㅛㅜㅝㅞㅟㅠㅡㅢㅣ";
/// The final consonants, in Unicode's order (1 to 27; 0 is none).
const FINALS: &str = "ㄱㄲㄳㄴㄵㄶㄷㄹㄺㄻㄼㄽㄾㄿㅀㅁㅂㅄㅅㅆㅇㅈㅊㅋㅌㅍㅎ";

/// Two vowels typed one after the other that are one.
const VOWEL_PAIRS: [(char, char, char); 7] = [('ㅗ', 'ㅏ', 'ㅘ'), ('ㅗ', 'ㅐ', 'ㅙ'), ('ㅗ', 'ㅣ', 'ㅚ'), ('ㅜ', 'ㅓ', 'ㅝ'), ('ㅜ', 'ㅔ', 'ㅞ'), ('ㅜ', 'ㅣ', 'ㅟ'), ('ㅡ', 'ㅣ', 'ㅢ')];
/// Two finals typed one after the other that are one.
const FINAL_PAIRS: [(char, char, char); 11] = [
    ('ㄱ', 'ㅅ', 'ㄳ'),
    ('ㄴ', 'ㅈ', 'ㄵ'),
    ('ㄴ', 'ㅎ', 'ㄶ'),
    ('ㄹ', 'ㄱ', 'ㄺ'),
    ('ㄹ', 'ㅁ', 'ㄻ'),
    ('ㄹ', 'ㅂ', 'ㄼ'),
    ('ㄹ', 'ㅅ', 'ㄽ'),
    ('ㄹ', 'ㅌ', 'ㄾ'),
    ('ㄹ', 'ㅍ', 'ㄿ'),
    ('ㄹ', 'ㅎ', 'ㅀ'),
    ('ㅂ', 'ㅅ', 'ㅄ'),
];

fn place(list: &str, c: char) -> Option<u32> {
    list.chars().position(|x| x == c).map(|n| n as u32)
}

fn is_vowel(c: char) -> bool {
    place(VOWELS, c).is_some()
}

fn pair(pairs: &[(char, char, char)], a: char, b: char) -> Option<char> {
    pairs.iter().find(|&&(x, y, _)| x == a && y == b).map(|&(_, _, joined)| joined)
}

/// One syllable as typed so far, and the keys it began at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Syllable {
    pub initial: Option<char>,
    pub vowel: Option<char>,
    pub last: Option<char>,
    /// The key (its place among the keys) the syllable begins at.
    pub start: usize,
    /// The key that gave the final's last part: where a syllable taking
    /// it as its initial begins.
    last_key: usize,
    /// A double final's first part, kept when its second moves on.
    last_first: Option<char>,
}

impl Syllable {
    /// Nothing yet, beginning at key `start`.
    pub fn new(start: usize) -> Syllable {
        Syllable { initial: None, vowel: None, last: None, start, last_key: start, last_first: None }
    }

    /// As one character: a block if it has an initial and a vowel, a
    /// lone jamo if it has one of them.
    pub fn char(&self) -> Option<char> {
        match (self.initial, self.vowel) {
            (Some(initial), Some(vowel)) => {
                let (l, v) = (place(INITIALS, initial)?, place(VOWELS, vowel)?);
                let t = self.last.and_then(|last| place(FINALS, last)).map_or(0, |t| t + 1);
                char::from_u32(0xAC00 + (l * 21 + v) * 28 + t)
            }
            (Some(alone), None) | (None, Some(alone)) => Some(alone),
            (None, None) => None,
        }
    }
}

/// The most syllables worked out from one composition.
pub const SYLLABLES_MAX: usize = 32;

fn push(out: &mut [Syllable; SYLLABLES_MAX], n: &mut usize, syllable: Syllable) {
    if *n < SYLLABLES_MAX {
        out[*n] = syllable;
        *n += 1;
    }
}

/// The syllables `keys` (each a key of the US layout) make, in order;
/// how many. A key that is no jamo is skipped.
pub fn syllables(keys: &[u8], out: &mut [Syllable; SYLLABLES_MAX]) -> usize {
    let mut n: usize = 0;
    for (at, &key) in keys.iter().enumerate() {
        let Some(j) = jamo(key) else { continue };
        let current = n.checked_sub(1).map(|i| out[i]);
        if is_vowel(j) {
            match current {
                // A vowel after an initial: the syllable's vowel.
                Some(s) if s.initial.is_some() && s.vowel.is_none() => out[n - 1].vowel = Some(j),
                // Two vowels that are one.
                Some(s) if s.last.is_none() && s.vowel.is_some_and(|v| pair(&VOWEL_PAIRS, v, j).is_some()) => {
                    out[n - 1].vowel = pair(&VOWEL_PAIRS, s.vowel.unwrap_or(j), j);
                }
                // After a final: it moves on, as the next initial (a
                // double final's second half only).
                Some(s) if s.last.is_some() => {
                    let moved = match s.last_first {
                        Some(first) => {
                            out[n - 1].last = Some(first);
                            out[n - 1].last_first = None;
                            jamo(keys[s.last_key]).unwrap_or(j)
                        }
                        None => {
                            out[n - 1].last = None;
                            s.last.unwrap_or(j)
                        }
                    };
                    let mut next = Syllable::new(s.last_key);
                    next.initial = Some(moved);
                    next.vowel = Some(j);
                    push(out, &mut n, next);
                }
                _ => {
                    let mut next = Syllable::new(at);
                    next.vowel = Some(j);
                    push(out, &mut n, next);
                }
            }
        } else {
            match current {
                // A final, if the syllable is whole and it can be one.
                Some(s) if s.initial.is_some() && s.vowel.is_some() && s.last.is_none() && place(FINALS, j).is_some() => {
                    out[n - 1].last = Some(j);
                    out[n - 1].last_key = at;
                }
                // Two finals that are one.
                Some(s) if s.initial.is_some() && s.vowel.is_some() && s.last_first.is_none() && s.last.is_some_and(|last| pair(&FINAL_PAIRS, last, j).is_some()) => {
                    let first = s.last.unwrap_or(j);
                    out[n - 1].last = pair(&FINAL_PAIRS, first, j);
                    out[n - 1].last_first = Some(first);
                    out[n - 1].last_key = at;
                }
                _ => {
                    let mut next = Syllable::new(at);
                    next.initial = Some(j);
                    push(out, &mut n, next);
                }
            }
        }
    }
    n
}

/// `keys` as Hangul, written to `out` as UTF-8; how many bytes. Each
/// character fits in three.
pub fn hangul(keys: &[u8], out: &mut [u8]) -> usize {
    let mut all = [Syllable::new(0); SYLLABLES_MAX];
    let count = syllables(keys, &mut all);
    let mut n = 0;
    for c in all[..count].iter().filter_map(Syllable::char) {
        let length = c.len_utf8();
        if n + length > out.len() {
            break;
        }
        c.encode_utf8(&mut out[n..]);
        n += length;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;
    use std::vec::Vec;

    fn korean(keys: &str) -> String {
        let mut out = [0u8; 256];
        let n = hangul(keys.as_bytes(), &mut out);
        String::from(core::str::from_utf8(&out[..n]).unwrap())
    }

    #[test]
    fn words_come_out_as_a_korean_keyboard_types_them() {
        // Each checked against the two-set layout's own table.
        assert_eq!(korean("dkssudgktpdy"), "안녕하세요");
        assert_eq!(korean("gksrnrdj"), "한국어");
        assert_eq!(korean("rkatkgkqslek"), "감사합니다");
        assert_eq!(korean("tkfkdgo"), "사랑해");
        assert_eq!(korean("dhksfy"), "완료", "ㅗ ㅏ is ㅘ");
        assert_eq!(korean("dmlwk"), "의자", "ㅡ ㅣ is ㅢ");
        assert_eq!(korean("rnlduqek"), "귀엽다", "ㅜ ㅣ is ㅟ");
        assert_eq!(korean("Tkd"), "쌍", "shift: the tense consonants");
        assert_eq!(korean("dPrnt"), "예굿", "shift: ㅖ");
    }

    #[test]
    fn a_final_moves_on_to_a_vowel_after_it() {
        assert_eq!(korean("rkq"), "갑");
        assert_eq!(korean("rkqk"), "가바");
        // A double final: its second half moves, the first stays.
        assert_eq!(korean("rkfr"), "갉");
        assert_eq!(korean("rkfrk"), "갈가");
        assert_eq!(korean("dlfrdj"), "읽어");
        assert_eq!(korean("djqt"), "없");
        assert_eq!(korean("djqtdj"), "없어", "ㅄ then ㅇ: a new syllable, not ㅄ's half");
        assert_eq!(korean("djqtj"), "업서");
    }

    #[test]
    fn jamo_that_make_no_syllable_stand_alone() {
        assert_eq!(korean("r"), "ㄱ");
        assert_eq!(korean("rr"), "ㄱㄱ", "two initials: two jamo");
        assert_eq!(korean("k"), "ㅏ");
        assert_eq!(korean("kk"), "ㅏㅏ");
        assert_eq!(korean("hk"), "ㅘ", "a vowel pair with no initial");
        assert_eq!(korean("rkE"), "가ㄸ", "ㄸ is never a final");
        assert_eq!(korean("rkEk"), "가따");
        assert_eq!(korean(""), "");
        assert_eq!(korean("1;!"), "", "keys that are no jamo are skipped");
    }

    #[test]
    fn every_syllable_is_reachable_and_the_tables_are_unicode_s() {
        assert_eq!(INITIALS.chars().count(), 19);
        assert_eq!(VOWELS.chars().count(), 21);
        assert_eq!(FINALS.chars().count(), 27);
        // The compatibility vowels are in Unicode's order, as are the
        // syllables made from the tables: the first and the last.
        assert_eq!(VOWELS.chars().map(|c| c as u32).collect::<Vec<_>>(), (0x314F..=0x3163).collect::<Vec<_>>());
        let first = Syllable { initial: Some('ㄱ'), vowel: Some('ㅏ'), ..Syllable::new(0) };
        assert_eq!(first.char(), Some('가'));
        let last = Syllable { initial: Some('ㅎ'), vowel: Some('ㅣ'), last: Some('ㅎ'), ..Syllable::new(0) };
        assert_eq!(last.char(), Some('힣'));
        // Every pair's parts are jamo, and what it makes is a final or a
        // vowel of the tables.
        for (a, b, joined) in FINAL_PAIRS {
            assert!(place(FINALS, a).is_some() && place(INITIALS, b).is_some() && place(FINALS, joined).is_some());
        }
        for (a, b, joined) in VOWEL_PAIRS {
            assert!(is_vowel(a) && is_vowel(b) && is_vowel(joined));
        }
        // Every key of the layout is a jamo of the tables.
        for key in (b'a'..=b'z').chain(b'A'..=b'Z') {
            let j = jamo(key).unwrap();
            assert!(is_vowel(j) || place(INITIALS, j).is_some(), "{}", key as char);
        }
    }

    /// The keys that type a compatibility jamo: its own key, or (a
    /// double vowel or final) its two halves' keys.
    fn keys_of(j: char, out: &mut Vec<u8>) {
        if let Some(key) = (b'a'..=b'z').chain(*b"QWERTOP").find(|&k| jamo(k) == Some(j)) {
            out.push(key);
        } else if let Some(&(a, b, _)) = VOWEL_PAIRS.iter().find(|p| p.2 == j) {
            keys_of(a, out);
            keys_of(b, out);
        } else if let Some(&(a, b, _)) = FINAL_PAIRS.iter().find(|p| p.2 == j) {
            keys_of(a, out);
            keys_of(b, out);
        } else {
            panic!("{j} has no keys");
        }
    }

    /// k234-ime-2: against Unicode's own algorithm (The Unicode Standard
    /// 16.0, section 3.12, "Conjoining Jamo Behavior"): its worked
    /// example, U+D4DB 퓛 = U+1111 U+1171 U+11B6 (ᄑ ᅱ ᆶ), typed and taken
    /// back a jamo at a time by Backspace; then every one of the 11172
    /// syllables decomposed by the standard's arithmetic (SBase U+AC00,
    /// LCount 19, VCount 21, TCount 28), its parts typed as their keys,
    /// and composed back to itself.
    #[test]
    fn unicode_s_composition_and_decomposition() {
        // ᄑ is ㅍ (v), ᅱ is ㅜ ㅣ (n l), ᆶ is ㄹ ㅎ (f g).
        assert_eq!(korean("vnlfg"), "\u{D4DB}");
        // Backspace takes back the last key: one jamo, a double one's
        // second half first.
        for (keys, text) in [("vnlf", "퓔"), ("vnl", "퓌"), ("vn", "푸"), ("v", "ㅍ"), ("", "")] {
            assert_eq!(korean(keys), text, "{keys}");
        }
        // The standard's decomposition of U+D4DB: LIndex 17, VIndex 16,
        // TIndex 15 - the tables' places for ㅍ, ㅟ and ㅀ.
        let s = 0xD4DB - 0xAC00;
        let (l, v, t) = (s / (21 * 28), (s % (21 * 28)) / 28, s % 28);
        assert_eq!((l, v, t), (17, 16, 15));
        assert_eq!((INITIALS.chars().nth(l as usize), VOWELS.chars().nth(v as usize), FINALS.chars().nth(t as usize - 1)), (Some('ㅍ'), Some('ㅟ'), Some('ㅀ')));
        // Every syllable, round the circle.
        for code in 0xAC00u32..=0xD7A3 {
            let s = code - 0xAC00;
            let (l, v, t) = (s / (21 * 28), (s % (21 * 28)) / 28, s % 28);
            let mut keys = Vec::new();
            keys_of(INITIALS.chars().nth(l as usize).unwrap(), &mut keys);
            keys_of(VOWELS.chars().nth(v as usize).unwrap(), &mut keys);
            if t > 0 {
                keys_of(FINALS.chars().nth(t as usize - 1).unwrap(), &mut keys);
            }
            let typed = korean(core::str::from_utf8(&keys).unwrap());
            assert_eq!(typed, String::from(char::from_u32(code).unwrap()), "U+{code:04X} from {:?}", core::str::from_utf8(&keys));
        }
    }

    #[test]
    fn where_each_syllable_begins_is_known() {
        let mut all = [Syllable::new(0); SYLLABLES_MAX];
        // 안녕: 안 from key 0, 녕 from key 3 (the second ㄴ).
        let n = syllables(b"dkssud", &mut all);
        assert_eq!((n, all[0].start, all[1].start), (2, 0, 3));
        // 가바: 바 begins at ㅂ, key 2, which was 갑's final.
        let n = syllables(b"rkqk", &mut all);
        assert_eq!((n, all[1].start), (2, 2));
        // 갈가: 가 begins at the ㄱ, key 3.
        let n = syllables(b"rkfrk", &mut all);
        assert_eq!((n, all[1].start), (2, 3));
    }

    #[test]
    fn any_keys_at_all_make_bounded_text_and_never_panic() {
        let mut out = [0u8; 8];
        assert_eq!(hangul(b"dkssudgktpdy", &mut out), 6, "two characters fit, the third does not");
        let keys: Vec<u8> = (0..200u32).map(|n| (n * 7919 % 95) as u8 + 32).collect();
        let mut big = [0u8; 4096];
        let n = hangul(&keys, &mut big);
        assert!(core::str::from_utf8(&big[..n]).is_ok());
    }
}
