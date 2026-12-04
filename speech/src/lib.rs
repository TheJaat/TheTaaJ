//! A small speech synthesizer: English text in, sound out (K127, the
//! screen reader's voice; the first part of Era 11's voice).
//!
//! Three steps, each its own file, each pure logic tested on the host:
//!
//! 1. **Words** (`text.rs`): the text cut into words, numbers written
//!    out ("64" is "sixty four"), symbols named where they would
//!    otherwise be lost ("/" is "slash"), words in capitals of a few
//!    letters spelled ("CPU"), punctuation turned into pauses.
//! 2. **Sounds** (`rules.rs`): each word to phonemes, by the letter-to-
//!    sound rules of the US Naval Research Laboratory's report 7948
//!    (Elovitz, Johnson, McHugh and Shore, 1976) - a US government work,
//!    public domain - before them a short list of words the rules get
//!    wrong. No dictionary of the language: about 350 rules.
//! 3. **Sound** (`synth.rs`): the phonemes to samples by a formant
//!    synthesizer in the manner of Klatt's (1980): a glottal pulse at
//!    the voice's pitch, or noise, through resonators set to each
//!    phoneme's formants, the formants gliding from one phoneme to the
//!    next. The filtering is integer arithmetic only - the C library's
//!    and the CPU's floating point are not needed sample by sample, so
//!    it is as fast on AArch64's soft-float builds as on the PC.
//!
//! It is intelligible, not natural: the voice of a 1980s talking
//! computer, which is what a screen reader needs - clear, fast, and
//! small (no recordings, no models).

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod phoneme;
pub mod rules;
pub mod synth;
pub mod text;

use alloc::vec::Vec;

pub use phoneme::Phoneme;
pub use synth::Voice;

/// The phonemes `text` is said as, with `Phoneme::Pause`s for its
/// punctuation and between phrases.
pub fn phonemes(text: &str) -> Vec<Phoneme> {
    let mut out = Vec::new();
    // One character alone - a key typed and echoed, the cursor on it - is
    // said by its name: "." is "dot", not a pause; "a" the letter, not
    // the word.
    let mut chars = text.trim().chars();
    let tokens = match (chars.next(), chars.next()) {
        (Some(only), None) => text::character(only),
        _ => text::tokens(text),
    };
    for token in tokens {
        match token {
            text::Token::Word(word) => rules::word(&word, &mut out),
            text::Token::Spell(letters) => {
                for letter in letters.chars() {
                    rules::letter(letter, &mut out);
                }
            }
            text::Token::Pause(ms) => out.push(Phoneme::Pause(ms)),
            text::Token::Question => out.push(Phoneme::Question),
        }
    }
    out
}

/// `text` spoken by `voice`: mono 16-bit samples at `sample_rate`.
pub fn speak(text: &str, voice: &Voice, sample_rate: u32) -> Vec<i16> {
    synth::render(&phonemes(text), voice, sample_rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_character_is_said_by_its_name() {
        assert_eq!(phoneme::names(&phonemes(".")), "D AA T");
        assert_eq!(phoneme::names(&phonemes(" a ")), "EY");
        assert!(phonemes(" ").is_empty());
        assert!(phonemes("").is_empty());
    }

    /// Whatever the text - any bytes a program shows, cut anywhere - it
    /// is said without a panic, in a sound of bounded length.
    #[test]
    fn any_text_is_said_without_a_panic() {
        let alphabet: std::vec::Vec<char> = "abcXYZ'-.,;:?!0123456789 \n\t/\\_@#$%^&*()[]{}<>|~`\"+=é中\u{1b}\u{0}"
            .chars()
            .collect();
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..300 {
            let length = (next() % 60) as usize;
            let text: std::string::String = (0..length).map(|_| alphabet[(next() % alphabet.len() as u64) as usize]).collect();
            let samples = speak(&text, &Voice::default(), 22050);
            // A sound at most a second per character, and a little.
            assert!(samples.len() <= (length + 1) * 22050, "{text:?}: {} samples", samples.len());
        }
        // The longest number, and longer runs of digits; apostrophes alone.
        for text in ["999999999999999", "1234567890123456789012345", "''''", "'s", "a'", "-", "--5", "3.", ".5", "1.2.3"] {
            speak(text, &Voice::default(), 22050);
        }
        // Every voice setting at its ends.
        for voice in [Voice { pitch: 0, rate: 0, volume: 0 }, Voice { pitch: u16::MAX, rate: u16::MAX, volume: u8::MAX }] {
            speak("Hello, world?", &voice, 22050);
            speak("Hello", &voice, 0);
            speak("Hello", &voice, u32::MAX);
        }
    }
}
