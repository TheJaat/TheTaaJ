//! The sounds of English the synthesizer makes, and what each is made
//! of: the formants (the resonances of the mouth) it aims at, how long
//! it lasts, and whether the voice, noise, or both make it.
//!
//! The names are ARPAbet's, the convention of American speech research
//! (and of the CMU dictionary): `AA` as in "father", `IY` as in "see".
//! The formant values are those of an average man's voice, after
//! Peterson and Barney (1952) for the vowels and Klatt (1980) for the
//! consonants, rounded.

/// One sound, or a pause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phoneme {
    /// A sound of the language: an index into `TABLE`.
    Sound(u8),
    /// Silence, in milliseconds: punctuation, the end of a phrase.
    Pause(u16),
    /// The phrase before this is a question: its pitch rises at the end.
    Question,
}

/// How a sound is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A vowel: the voice through the formants.
    Vowel,
    /// A vowel whose formants move from the first set to the second.
    Diphthong,
    /// L, R, W, Y: like a vowel, shorter and quieter.
    Approximant,
    /// M, N, NG: the voice through the nose - quieter, a low first formant.
    Nasal,
    /// F, TH, S, SH: noise alone.
    Fricative,
    /// V, DH, Z, ZH: noise and the voice together.
    VoicedFricative,
    /// P, T, K: silence, a burst of noise, then breath.
    Stop,
    /// B, D, G: a short closure with a little voice, a smaller burst.
    VoicedStop,
    /// HH: breath through the next sound's formants.
    Aspirate,
}

/// What the synthesizer needs of a sound.
#[derive(Clone, Copy, Debug)]
pub struct Sound {
    pub name: &'static str,
    pub kind: Kind,
    /// The first three formants, Hz (where it starts, for a diphthong).
    pub formants: [u16; 3],
    /// Where a diphthong's formants end (the same as `formants` else).
    pub end: [u16; 3],
    /// How long it lasts at the normal rate, ms.
    pub ms: u16,
    /// The noise's centre and width, Hz, for fricatives and bursts.
    pub noise: u16,
    pub noise_width: u16,
    /// How loud the noise is, 0 to 100.
    pub noise_level: u8,
}

const fn s(name: &'static str, kind: Kind, f: [u16; 3], ms: u16) -> Sound {
    Sound { name, kind, formants: f, end: f, ms, noise: 0, noise_width: 0, noise_level: 0 }
}

const fn d(name: &'static str, f: [u16; 3], end: [u16; 3], ms: u16) -> Sound {
    Sound { name, kind: Kind::Diphthong, formants: f, end, ms, noise: 0, noise_width: 0, noise_level: 0 }
}

const fn n(name: &'static str, kind: Kind, f: [u16; 3], ms: u16, centre: u16, width: u16, level: u8) -> Sound {
    Sound { name, kind, formants: f, end: f, ms, noise: centre, noise_width: width, noise_level: level }
}

use Kind::*;

/// Every sound. A consonant's formants are its "locus": where the
/// formants of the vowels beside it seem to come from, which is how a
/// listener tells P from T from K before the noise.
pub const TABLE: &[Sound] = &[
    s("IY", Vowel, [300, 2250, 2950], 130),
    s("IH", Vowel, [400, 1850, 2550], 90),
    s("EH", Vowel, [550, 1700, 2450], 100),
    s("AE", Vowel, [680, 1650, 2400], 130),
    s("AA", Vowel, [720, 1100, 2450], 140),
    s("AO", Vowel, [580, 900, 2450], 140),
    s("UH", Vowel, [450, 1050, 2250], 90),
    s("UW", Vowel, [320, 950, 2250], 130),
    s("AH", Vowel, [620, 1200, 2500], 90),
    s("AX", Vowel, [500, 1450, 2450], 55),
    s("ER", Vowel, [480, 1300, 1650], 130),
    d("EY", [500, 1800, 2500], [320, 2200, 2700], 160),
    d("AY", [700, 1150, 2450], [400, 1950, 2550], 180),
    d("OY", [550, 900, 2400], [380, 1850, 2450], 190),
    d("AW", [700, 1150, 2450], [430, 950, 2300], 180),
    d("OW", [550, 1000, 2350], [430, 850, 2300], 160),
    s("L", Approximant, [330, 1050, 2800], 70),
    s("R", Approximant, [330, 1100, 1400], 70),
    s("W", Approximant, [300, 650, 2200], 60),
    s("Y", Approximant, [270, 2100, 2950], 60),
    s("M", Nasal, [270, 1000, 2200], 75),
    s("N", Nasal, [270, 1600, 2600], 70),
    s("NG", Nasal, [270, 2000, 2700], 80),
    n("F", Fricative, [340, 1000, 2300], 100, 6000, 4000, 25),
    n("TH", Fricative, [340, 1600, 2600], 100, 6000, 4000, 20),
    n("S", Fricative, [340, 1700, 2600], 110, 5500, 1500, 70),
    n("SH", Fricative, [340, 1800, 2400], 110, 2800, 1000, 70),
    n("V", VoicedFricative, [300, 1000, 2300], 70, 6000, 4000, 20),
    n("DH", VoicedFricative, [300, 1600, 2600], 55, 6000, 4000, 15),
    n("Z", VoicedFricative, [300, 1700, 2600], 85, 5500, 1500, 45),
    n("ZH", VoicedFricative, [300, 1800, 2400], 85, 2800, 1000, 45),
    n("P", Stop, [400, 900, 2300], 85, 1200, 1500, 50),
    n("T", Stop, [400, 1750, 2600], 85, 4000, 2000, 60),
    n("K", Stop, [400, 1900, 2500], 90, 2200, 1200, 60),
    n("B", VoicedStop, [300, 900, 2300], 65, 1200, 1500, 35),
    n("D", VoicedStop, [300, 1750, 2600], 60, 4000, 2000, 40),
    n("G", VoicedStop, [300, 1900, 2500], 65, 2200, 1200, 40),
    n("CH", Stop, [400, 1800, 2400], 120, 2800, 1000, 70),
    n("JH", VoicedStop, [300, 1800, 2400], 100, 2800, 1000, 45),
    n("HH", Aspirate, [500, 1500, 2500], 60, 0, 0, 30),
];

/// The sound named `name` (an ARPAbet name in capitals).
pub fn by_name(name: &str) -> Option<Phoneme> {
    TABLE.iter().position(|sound| sound.name == name).map(|i| Phoneme::Sound(i as u8))
}

/// What sound `phoneme` is, if it is one.
pub fn sound(phoneme: Phoneme) -> Option<&'static Sound> {
    match phoneme {
        Phoneme::Sound(i) => TABLE.get(i as usize),
        _ => None,
    }
}

/// Whether `phoneme` is a vowel (a syllable's centre).
pub fn is_vowel(phoneme: Phoneme) -> bool {
    matches!(sound(phoneme).map(|s| s.kind), Some(Kind::Vowel | Kind::Diphthong))
}

/// The names of `phonemes`, space-separated, pauses as "_" (for tests
/// and for reading what the rules made).
#[cfg(test)]
pub fn names(phonemes: &[Phoneme]) -> std::string::String {
    let mut out = std::string::String::new();
    for &p in phonemes {
        if !out.is_empty() {
            out.push(' ');
        }
        match p {
            Phoneme::Sound(_) => out.push_str(sound(p).unwrap().name),
            Phoneme::Pause(_) => out.push('_'),
            Phoneme::Question => out.push('?'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_found_and_unique() {
        for (i, sound) in TABLE.iter().enumerate() {
            assert_eq!(by_name(sound.name), Some(Phoneme::Sound(i as u8)), "{}", sound.name);
        }
        assert_eq!(by_name("XX"), None);
    }

    #[test]
    fn noisy_sounds_have_noise_and_vowels_none() {
        for sound in TABLE {
            let noisy = matches!(sound.kind, Fricative | VoicedFricative | Stop | VoicedStop);
            assert_eq!(noisy, sound.noise > 0, "{}", sound.name);
            assert!(sound.formants[0] < sound.formants[1] && sound.formants[1] < sound.formants[2], "{}", sound.name);
        }
    }
}
