//! Japanese kana typed in Latin letters (romaji), as every Japanese
//! input method takes them (ime-4, K234): "konnichiha" is こんにちは,
//! "toukyou" とうきょう. Hepburn's spellings and the Kunrei and
//! Nihon-shiki ones the input methods also take (shi and si, tsu and tu,
//! fu and hu, ji and zi), the combined sounds (kya きゃ, sha しゃ, ja じゃ)
//! and the small kana (xa or la ぁ, xtu or ltu っ).
//!
//! The rules besides the table:
//! - a consonant doubled (kk, tt, ss, pp...) is a small っ before it
//!   ("kitte" きって), and "tch" is っち ("matcha" まっちゃ);
//! - n is ん before a consonant other than y ("kanji" かんじ); "nn" is
//!   ん - and when a vowel or y follows "nn", the second n is the next
//!   kana's ("konnichiha", "onna" おんな), so both spellings work;
//! - an n at the very end is ん only once the composition is finished
//!   (`finished`): while typing it may still become な or にゃ;
//! - `-` is the long vowel mark ー;
//! - a letter that starts nothing stays a Latin letter.
//!
//! Katakana is the same kana moved by 0x60 (`katakana`): ア for あ.
//! No dictionary yet: kanji are a later step (Limits, ime-4's journal).

/// Every spelling, at most four letters, and its kana.
const TABLE: &[(&str, &str)] = &[
    ("a", "あ"), ("i", "い"), ("u", "う"), ("e", "え"), ("o", "お"),
    ("ka", "か"), ("ki", "き"), ("ku", "く"), ("ke", "け"), ("ko", "こ"),
    ("kya", "きゃ"), ("kyu", "きゅ"), ("kyo", "きょ"),
    ("ga", "が"), ("gi", "ぎ"), ("gu", "ぐ"), ("ge", "げ"), ("go", "ご"),
    ("gya", "ぎゃ"), ("gyu", "ぎゅ"), ("gyo", "ぎょ"),
    ("sa", "さ"), ("shi", "し"), ("si", "し"), ("su", "す"), ("se", "せ"), ("so", "そ"),
    ("sha", "しゃ"), ("shu", "しゅ"), ("sho", "しょ"), ("she", "しぇ"),
    ("sya", "しゃ"), ("syu", "しゅ"), ("syo", "しょ"),
    ("za", "ざ"), ("ji", "じ"), ("zi", "じ"), ("zu", "ず"), ("ze", "ぜ"), ("zo", "ぞ"),
    ("ja", "じゃ"), ("ju", "じゅ"), ("jo", "じょ"), ("je", "じぇ"),
    ("jya", "じゃ"), ("jyu", "じゅ"), ("jyo", "じょ"), ("zya", "じゃ"), ("zyu", "じゅ"), ("zyo", "じょ"),
    ("ta", "た"), ("chi", "ち"), ("ti", "ち"), ("tsu", "つ"), ("tu", "つ"), ("te", "て"), ("to", "と"),
    ("cha", "ちゃ"), ("chu", "ちゅ"), ("cho", "ちょ"), ("che", "ちぇ"),
    ("tya", "ちゃ"), ("tyu", "ちゅ"), ("tyo", "ちょ"),
    ("thi", "てぃ"), ("dhi", "でぃ"),
    ("da", "だ"), ("di", "ぢ"), ("du", "づ"), ("de", "で"), ("do", "ど"),
    ("na", "な"), ("ni", "に"), ("nu", "ぬ"), ("ne", "ね"), ("no", "の"),
    ("nya", "にゃ"), ("nyu", "にゅ"), ("nyo", "にょ"),
    ("ha", "は"), ("hi", "ひ"), ("fu", "ふ"), ("hu", "ふ"), ("he", "へ"), ("ho", "ほ"),
    ("hya", "ひゃ"), ("hyu", "ひゅ"), ("hyo", "ひょ"),
    ("fa", "ふぁ"), ("fi", "ふぃ"), ("fe", "ふぇ"), ("fo", "ふぉ"),
    ("ba", "ば"), ("bi", "び"), ("bu", "ぶ"), ("be", "べ"), ("bo", "ぼ"),
    ("bya", "びゃ"), ("byu", "びゅ"), ("byo", "びょ"),
    ("pa", "ぱ"), ("pi", "ぴ"), ("pu", "ぷ"), ("pe", "ぺ"), ("po", "ぽ"),
    ("pya", "ぴゃ"), ("pyu", "ぴゅ"), ("pyo", "ぴょ"),
    ("ma", "ま"), ("mi", "み"), ("mu", "む"), ("me", "め"), ("mo", "も"),
    ("mya", "みゃ"), ("myu", "みゅ"), ("myo", "みょ"),
    ("ya", "や"), ("yu", "ゆ"), ("yo", "よ"),
    ("ra", "ら"), ("ri", "り"), ("ru", "る"), ("re", "れ"), ("ro", "ろ"),
    ("rya", "りゃ"), ("ryu", "りゅ"), ("ryo", "りょ"),
    ("wa", "わ"), ("wo", "を"), ("vu", "ゔ"),
    ("xa", "ぁ"), ("xi", "ぃ"), ("xu", "ぅ"), ("xe", "ぇ"), ("xo", "ぉ"),
    ("la", "ぁ"), ("li", "ぃ"), ("lu", "ぅ"), ("le", "ぇ"), ("lo", "ぉ"),
    ("xya", "ゃ"), ("xyu", "ゅ"), ("xyo", "ょ"), ("lya", "ゃ"), ("lyu", "ゅ"), ("lyo", "ょ"),
    ("xtu", "っ"), ("ltu", "っ"), ("xtsu", "っ"), ("ltsu", "っ"), ("xwa", "ゎ"),
    ("-", "ー"),
];

const VOWELS: &[u8] = b"aiueo";

/// The kana for `romaji` (letters and `-`, any case), written to `out`
/// as UTF-8; how many bytes. `finished`: the composition is being
/// committed, so an n at its end is ん. `katakana`: in katakana.
pub fn kana(romaji: &str, finished: bool, katakana: bool, out: &mut [u8]) -> usize {
    let mut n = 0;
    let mut put = |text: &str, n: &mut usize| {
        for c in text.chars() {
            // Katakana: the hiragana block moved up (ぁ..ゖ to ァ..ヶ).
            let c = match c {
                'ぁ'..='ゖ' | 'ゝ' | 'ゞ' if katakana => char::from_u32(c as u32 + 0x60).unwrap_or(c),
                _ => c,
            };
            let length = c.len_utf8();
            if *n + length <= out.len() {
                c.encode_utf8(&mut out[*n..]);
                *n += length;
            }
        }
    };
    let lower: [u8; 64] = core::array::from_fn(|i| romaji.as_bytes().get(i).map_or(0, u8::to_ascii_lowercase));
    let letters = &lower[..romaji.len().min(64)];
    let mut at = 0;
    while at < letters.len() {
        let rest = &letters[at..];
        let next = rest.get(1).copied();
        // n: ん before a consonant but y (and n), or at a finished end.
        if rest[0] == b'n' {
            match next {
                Some(b'n') => {
                    put("ん", &mut n);
                    // "nn" then a vowel or y: the second n is that kana's.
                    at += if rest.get(2).is_some_and(|c| VOWELS.contains(c) || *c == b'y') { 1 } else { 2 };
                    continue;
                }
                Some(c) if !VOWELS.contains(&c) && c != b'y' && c.is_ascii_alphabetic() => {
                    put("ん", &mut n);
                    at += 1;
                    continue;
                }
                None if finished => {
                    put("ん", &mut n);
                    at += 1;
                    continue;
                }
                _ => {}
            }
        }
        // A consonant doubled, or t before ch: a small っ.
        if let Some(c) = next {
            let doubled = c == rest[0] && rest[0].is_ascii_alphabetic() && !VOWELS.contains(&c) && c != b'n';
            if doubled || (rest[0] == b't' && rest.get(1..3) == Some(b"ch")) {
                put("っ", &mut n);
                at += 1;
                continue;
            }
        }
        // The longest spelling here.
        let found = (1..=4).rev().filter(|&len| len <= rest.len()).find_map(|len| TABLE.iter().find(|(spelled, _)| spelled.as_bytes() == &rest[..len]).map(|&(_, kana)| (len, kana)));
        match found {
            Some((len, kana)) => {
                put(kana, &mut n);
                at += len;
            }
            None => {
                // Starts nothing (yet): the letter as it is.
                let mut letter = [0u8; 4];
                put((rest[0] as char).encode_utf8(&mut letter), &mut n);
                at += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;

    fn hira(romaji: &str) -> String {
        let mut out = [0u8; 512];
        let n = kana(romaji, true, false, &mut out);
        String::from(core::str::from_utf8(&out[..n]).unwrap())
    }

    #[test]
    fn words_come_out_as_a_japanese_input_method_types_them() {
        assert_eq!(hira("konnichiha"), "こんにちは", "nn and a vowel: the second n is に's");
        assert_eq!(hira("konnnichiha"), "こんにちは", "nn then ni");
        assert_eq!(hira("arigatou"), "ありがとう");
        assert_eq!(hira("toukyou"), "とうきょう");
        assert_eq!(hira("nihongo"), "にほんご", "n before a consonant");
        assert_eq!(hira("kanji"), "かんじ");
        assert_eq!(hira("onna"), "おんな");
        assert_eq!(hira("kitte"), "きって", "a doubled consonant");
        assert_eq!(hira("matcha"), "まっちゃ", "tch");
        assert_eq!(hira("zasshi"), "ざっし");
        assert_eq!(hira("shinbun"), "しんぶん", "an n at the end, finished");
        assert_eq!(hira("ra-men"), "らーめん", "the long vowel mark");
        assert_eq!(hira("fujisan"), "ふじさん");
        // The other spellings the input methods take.
        assert_eq!(hira("sitatu"), "したつ");
        assert_eq!(hira("hujizi"), "ふじじ");
        assert_eq!(hira("zyuu"), "じゅう");
        assert_eq!(hira("xtsu"), "っ");
        assert_eq!(hira("ltu"), "っ");
        assert_eq!(hira("kenn'"), "けん'", "a sign: left as it is");
    }

    #[test]
    fn an_n_at_the_end_waits_until_the_composition_is_finished() {
        let mut out = [0u8; 64];
        let n = kana("kan", false, false, &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "かn", "it may still be な");
        let n = kana("kann", false, false, &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "かん");
        let n = kana("kany", false, false, &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "かny", "on its way to にゃ");
        let n = kana("kanya", false, false, &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "かにゃ");
    }

    #[test]
    fn katakana_is_the_same_kana_moved() {
        let mut out = [0u8; 128];
        let n = kana("ko-hi-", true, true, &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "コーヒー");
        let n = kana("konpyu-ta-", true, true, &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "コンピューター");
        let n = kana("vu", true, true, &mut out);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "ヴ");
    }

    #[test]
    fn capitals_are_their_small_letters_and_any_text_is_bounded() {
        assert_eq!(hira("ToUkYoU"), "とうきょう");
        let mut small = [0u8; 7];
        assert_eq!(kana("arigatou", true, false, &mut small), 6, "whole characters only");
        let mut out = [0u8; 1024];
        for text in ["", "n", "nn", "nnn", "xxxx", "tttt", "q", "-", "kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk"] {
            let n = kana(text, true, false, &mut out);
            assert!(core::str::from_utf8(&out[..n]).is_ok(), "{text}");
        }
    }

    #[test]
    fn every_spelling_is_letters_and_every_kana_is_kana() {
        for &(spelled, kana) in TABLE {
            assert!((1..=4).contains(&spelled.len()) && (spelled == "-" || spelled.bytes().all(|b| b.is_ascii_lowercase())), "{spelled}");
            assert!(kana.chars().all(|c| ('\u{3041}'..='\u{3096}').contains(&c) || c == 'ー'), "{spelled} {kana}");
        }
        // No spelling twice.
        for (n, &(a, _)) in TABLE.iter().enumerate() {
            assert!(TABLE[n + 1..].iter().all(|&(b, _)| a != b), "{a} twice");
        }
    }
}
