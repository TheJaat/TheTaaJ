//! The Devanagari input method's words, shaped (ime-2): what it commits
//! for the Latin letters typed must be the very characters the shaping
//! reference has (tests/shaping.txt, HarfBuzz's output for the disk's
//! Noto Sans Devanagari), and shape to the same glyphs - the conjuncts
//! formed through its viramas (स्त, न्द, क्ष, त्र), the i sign moved before
//! its consonant cluster - as HarfBuzz shapes them.

use input::ime::{devanagari, Ime, Method, Outcome, COMMIT_MAX};
use input::Key;
use ttf::shape::shape;
use ttf::Font;

const REFERENCE: &str = include_str!("shaping.txt");

fn reference(word: &str) -> String {
    reference_in("NotoSansDevanagari-Regular.ttf", word)
}

fn reference_in(file: &str, word: &str) -> String {
    REFERENCE
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .find(|f| f[0] == file && f[1] == word)
        .map(|f| format!("{}\t{}", f[2], f[3]))
        .unwrap_or_else(|| panic!("{word} is not in the reference"))
}

fn typed(latin: &str) -> String {
    typed_in(Method::Devanagari, latin)
}

fn typed_in(method: Method, latin: &str) -> String {
    let mut ime = Ime::new(method);
    for c in latin.chars() {
        assert_eq!(ime.key(Key::Char(c)), Outcome::Shown);
    }
    assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
    let committed = String::from_utf8(ime.committed().to_vec()).unwrap();
    committed.strip_suffix(' ').unwrap().to_string()
}

#[test]
fn the_methods_words_shape_as_harfbuzz_shapes_them() {
    let data = std::fs::read(format!("{}/../fonts/disk/NotoSansDevanagari-Regular.ttf", env!("CARGO_MANIFEST_DIR"))).expect("the disk's fonts");
    let font = Font::parse(&data).unwrap();
    for (latin, word) in [("namaste", "नमस्ते"), ("hindI", "हिन्दी"), ("kShatriya", "क्षत्रिय")] {
        let committed = typed(latin);
        assert_eq!(committed, word, "{latin}");
        let chars: Vec<char> = committed.chars().collect();
        let shaped = shape(&font, &chars);
        let got = format!("{}\t{}", shaped.glyphs.iter().map(|g| format!("{}@{},{}", g.glyph, g.x, g.y)).collect::<Vec<_>>().join(" "), shaped.advance);
        assert_eq!(got, reference(word), "{latin} ({word}) shaped");
        // Fewer glyphs than characters: the viramas made conjuncts and
        // half forms, not visible halants; no glyph is missing (0).
        assert!(shaped.glyphs.len() < chars.len(), "{word}: {} glyphs for {} characters", shaped.glyphs.len(), chars.len());
        assert!(shaped.glyphs.iter().all(|g| g.glyph != 0), "{word}: a missing glyph");
    }
    // The buffer the method writes into is as big as any commit.
    let mut out = [0u8; COMMIT_MAX];
    assert!(devanagari(&"kSh".repeat(8), &mut out) <= COMMIT_MAX);
}

/// The Gujarati method (k234-scripts-1): Devanagari's spelling, its
/// letters moved to the Gujarati block. The words the shaping reference
/// has for the disk's Noto Sans Gujarati, typed, must be those words and
/// shape to HarfBuzz's glyphs - its reph (ધર્મ), its conjuncts (સ્ત્રી,
/// ક્ષ, દ્રષ્ટિ), the i sign before its cluster.
#[test]
fn the_gujarati_methods_words_shape_as_harfbuzz_shapes_them() {
    let data = std::fs::read(format!("{}/../fonts/disk/NotoSansGujarati-Regular.ttf", env!("CARGO_MANIFEST_DIR"))).expect("the disk's fonts");
    let font = Font::parse(&data).unwrap();
    let words = [("namaste", "નમસ્તે"), ("gujarAtI", "ગુજરાતી"), ("dharma", "ધર્મ"), ("strI", "સ્ત્રી"), ("shrI", "શ્રી"), ("draShTi", "દ્રષ્ટિ"), ("kSha", "ક્ષ")];
    for (latin, word) in words {
        let committed = typed_in(Method::Gujarati, latin);
        assert_eq!(committed, word, "{latin}");
        let chars: Vec<char> = committed.chars().collect();
        let shaped = shape(&font, &chars);
        let got = format!("{}\t{}", shaped.glyphs.iter().map(|g| format!("{}@{},{}", g.glyph, g.x, g.y)).collect::<Vec<_>>().join(" "), shaped.advance);
        assert_eq!(got, reference_in("NotoSansGujarati-Regular.ttf", word), "{latin} ({word}) shaped");
        assert!(shaped.glyphs.iter().all(|g| g.glyph != 0), "{word}: a missing glyph");
    }
}

/// Korean typed on the two-set layout (ime-3): every syllable a common
/// sentence commits is in the disk's CJK font (KS X 1001's 2350, cut by
/// tools/make-fonts.py), as are the lone jamo shown while one is typed.
#[test]
fn the_hangul_methods_words_are_in_the_disks_font() {
    let data = std::fs::read(format!("{}/../fonts/disk/NotoSansCJK-Regular.ttf", env!("CARGO_MANIFEST_DIR"))).expect("the disk's fonts");
    let font = Font::parse(&data).unwrap();
    let mut ime = Ime::new(Method::Hangul);
    let mut text = String::new();
    // What reaches the window: each commit, and each key passed on
    // (a space after "." has nothing composed before it).
    for c in "dkssudgktpdy. gksrnrdjfh Tmqslek! rkatkgkqslek ".chars() {
        match ime.key(Key::Char(c)) {
            Outcome::Commit { .. } => text.push_str(std::str::from_utf8(ime.committed()).unwrap()),
            Outcome::Pass => text.push(c),
            _ => {}
        }
    }
    assert_eq!(text, "안녕하세요. 한국어로 씁니다! 감사합니다 ");
    for c in text.chars().filter(|c| !c.is_ascii()) {
        assert!(font.glyph(c).is_some_and(|g| g != 0), "{c} is not in the font");
    }
    // Every lone jamo the layout types, shown while a syllable is typed.
    for key in (b'a'..=b'z').chain(*b"QWERTOP") {
        let jamo = input::hangul::jamo(key).unwrap();
        assert!(font.glyph(jamo).is_some_and(|g| g != 0), "{jamo} is not in the font");
    }
}

/// Japanese kana typed in romaji (ime-4): a sentence's kana, in hiragana
/// and katakana, are in the disk's CJK font (it has U+3000 to U+30FF).
#[test]
fn the_kana_methods_words_are_in_the_disks_font() {
    let data = std::fs::read(format!("{}/../fonts/disk/NotoSansCJK-Regular.ttf", env!("CARGO_MANIFEST_DIR"))).expect("the disk's fonts");
    let font = Font::parse(&data).unwrap();
    let mut ime = Ime::new(Method::Kana);
    let mut text = String::new();
    for key in "watashihanihongowobenkyoushiteimasu. ".chars().map(Key::Char).chain("ko-hi-".chars().map(Key::Char)).chain([Key::Unknown(0x0b)]) {
        if let Outcome::Commit { .. } = ime.key(key) {
            text.push_str(std::str::from_utf8(ime.committed()).unwrap());
        }
    }
    assert_eq!(text, "わたしはにほんごをべんきょうしています。コーヒー");
    for c in text.chars() {
        assert!(font.glyph(c).is_some_and(|g| g != 0), "{c} is not in the font");
    }
    // Every kana the method can type, in both scripts.
    for c in ('\u{3041}'..='\u{3096}').chain('\u{30A1}'..='\u{30F6}').chain(['ー', '。', '、', '「', '」']) {
        assert!(font.glyph(c).is_some_and(|g| g != 0), "{c} is not in the font");
    }
}

/// Kanji for the kana method (ime-6): every word of its dictionary is in
/// the disk's CJK font (JIS X 0208's kanji are in it), and so is a
/// sentence typed with it.
#[test]
fn the_kanji_dictionarys_words_are_in_the_disks_font() {
    let data = std::fs::read(format!("{}/../fonts/disk/NotoSansCJK-Regular.ttf", env!("CARGO_MANIFEST_DIR"))).expect("the disk's fonts");
    let font = Font::parse(&data).unwrap();
    for &(reading, word) in input::kanji::WORDS {
        for c in reading.chars().chain(word.chars()) {
            assert!(font.glyph(c).is_some_and(|g| g != 0), "{c} of {word} ({reading}) is not in the font");
        }
    }
    let mut ime = Ime::new(Method::Kana);
    let mut text = String::new();
    // Each word chosen by its digit; space commits the kana between them
    // (without a space: Japanese has none).
    for key in "watashi1ha nihongo1wo benkyou1shiteimasu.".chars().map(Key::Char) {
        if let Outcome::Commit { .. } = ime.key(key) {
            text.push_str(std::str::from_utf8(ime.committed()).unwrap());
        }
    }
    assert_eq!(text, "私は日本語を勉強しています。");
}

/// The other Indic methods (k234-ime-2): Bengali, Gurmukhi, Tamil,
/// Telugu, Kannada and Malayalam; and Oriya (k234-k232-rest-1). The
/// words the shaping reference has for each script's disk font, typed
/// by ITRANS's spelling, must be those words (the reference's own
/// characters: the decomposed nukta
/// forms, ক্ষ, ਸ਼੍ਰੀ, the tippi, the addak) and shape to HarfBuzz's glyphs
/// and advances, with no glyph missing.
#[test]
fn the_other_indic_methods_words_shape_as_harfbuzz_shapes_them() {
    let scripts: &[(Method, &str, &[(&str, &str)])] = &[
        (
            Method::Bengali,
            "NotoSansBengali-Regular.ttf",
            &[("bAMlA", "বাংলা"), ("AmAr", "আমার"), ("sonAr", "সোনার"), ("bhAShA", "ভাষা"), ("prem", "প্রেম"), ("karma", "কর্ম"), ("shrI", "শ্রী"), ("rabIndranAth", "রবীন্দ্রনাথ"), ("GYAn", "জ্ঞান"), ("byAMk", "ব্যাংক")],
        ),
        (
            Method::Gurmukhi,
            "NotoSansGurmukhi-Regular.ttf",
            &[("paMjAbI", "ਪੰਜਾਬੀ"), ("gurmukhI", "ਗੁਰਮੁਖੀ"), ("pra", "ਪ੍ਰ"), ("sati", "ਸਤਿ"), ("shrI", "ਸ਼੍ਰੀ"), ("dhaMnvAd", "ਧੰਨਵਾਦ"), ("pakkA", "ਪੱਕਾ"), ("dRRi", "ਦ੍ਰਿ")],
        ),
        (
            Method::Tamil,
            "NotoSansTamil-Regular.ttf",
            &[("tamizh", "தமிழ்"), ("vaNakkam", "வணக்கம்"), ("selvan", "செல்வன்"), ("ponniyin", "பொன்னியின்"), ("ko", "கொ"), ("kO", "கோ"), ("kau", "கௌ"), ("kai", "கை"), ("SrI", "ஸ்ரீ"), ("kSh", "க்ஷ்")],
        ),
        (
            Method::Telugu,
            "NotoSansTelugu-Regular.ttf",
            &[("telugu", "తెలుగు"), ("kSha", "క్ష"), ("rka", "ర్క"), ("shrI", "శ్రీ"), ("bhASha", "భాష"), ("strI", "స్త్రీ"), ("kko", "క్కొ"), ("namaskAraM", "నమస్కారం")],
        ),
        (
            Method::Kannada,
            "NotoSansKannada-Regular.ttf",
            &[("kannaDa", "ಕನ್ನಡ"), ("kSha", "ಕ್ಷ"), ("rka", "ರ್ಕ"), ("ko", "ಕೊ"), ("shrI", "ಶ್ರೀ"), ("karnATaka", "ಕರ್ನಾಟಕ"), ("strI", "ಸ್ತ್ರೀ"), ("rki", "ರ್ಕಿ")],
        ),
        (
            Method::Malayalam,
            "NotoSansMalayalam-Regular.ttf",
            &[("malayALaM", "മലയാളം"), ("kSha", "ക്ഷ"), ("ko", "കൊ"), ("kra", "ക്ര"), ("nRa", "ന്റ"), ("kka", "ക്ക"), ("strI", "സ്ത്രീ"), ("kau", "കൌ")],
        ),
        // Oriya (k234-k232-rest-1): the reference's nine words and six
        // more for its own spellings (v and w, y two ways, Rh).
        (
            Method::Oriya,
            "NotoSansOriya-Regular.ttf",
            &[
                ("oRiA", "ଓଡ଼ିଆ"),
                ("ki", "କି"),
                ("rka", "ର୍କ"),
                ("ksha", "କ୍ଷ"),
                ("ko", "କୋ"),
                ("bhAShA", "ଭାଷା"),
                ("prema", "ପ୍ରେମ"),
                ("kta", "କ୍ତ"),
                ("shrI", "ଶ୍ରୀ"),
                ("vidyA", "ବିଦ୍ୟା"),
                ("bijaya", "ବିଜୟ"),
                ("yoga", "ଯୋଗ"),
                ("weba", "ୱେବ"),
                ("bhArata", "ଭାରତ"),
                ("Rhaka", "ଢ଼କ"),
            ],
        ),
    ];
    for &(method, file, words) in scripts {
        let data = std::fs::read(format!("{}/../fonts/disk/{file}", env!("CARGO_MANIFEST_DIR"))).expect("the disk's fonts");
        let font = Font::parse(&data).unwrap();
        for &(latin, word) in words {
            let committed = typed_in(method, latin);
            assert_eq!(committed, word, "{method:?} {latin}");
            let chars: Vec<char> = committed.chars().collect();
            let shaped = shape(&font, &chars);
            let got = format!("{}\t{}", shaped.glyphs.iter().map(|g| format!("{}@{},{}", g.glyph, g.x, g.y)).collect::<Vec<_>>().join(" "), shaped.advance);
            assert_eq!(got, reference_in(file, word), "{method:?} {latin} ({word}) shaped");
            assert!(shaped.glyphs.iter().all(|g| g.glyph != 0), "{word}: a missing glyph");
        }
        // Every character the method can type is in the disk's font:
        // every one or two letters, first in a word, after a consonant
        // and after a vowel.
        let script = method.script().unwrap();
        let letters: Vec<char> = ('a'..='z').chain('A'..='Z').collect();
        let mut out = [0u8; COMMIT_MAX];
        for &a in &letters {
            for b in letters.iter().map(|b| format!("{a}{b}")).chain([format!("{a}")]) {
                for latin in [b.clone(), format!("k{b}"), format!("ka{b}"), format!("{b}{b}")] {
                    let n = input::ime::transliterate(script, &latin, &mut out);
                    for c in std::str::from_utf8(&out[..n]).unwrap().chars().filter(|c| !c.is_ascii()) {
                        assert!(font.glyph(c).is_some_and(|g| g != 0), "{method:?} {latin}: U+{:04X} is not in {file}", u32::from(c));
                    }
                }
            }
        }
    }
}
