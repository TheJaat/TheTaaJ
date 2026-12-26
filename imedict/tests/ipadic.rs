//! The real word dictionary (build/ipadic.imewords, made by `make ipadic-words`; k234-k232-rest-1):
//! it is read whole, and sentences typed in kana are cut into the words
//! a reader would write.

use imedict::words::{phrases, Words};

fn words() -> &'static Words<'static> {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    static WORDS: std::sync::OnceLock<Words<'static>> = std::sync::OnceLock::new();
    let text = TEXT.get_or_init(|| {
            // Made by `make ipadic-words` (tools/ipadic.sh), not kept in
            // the repository; IMEWORDS names another copy.
            let path = std::env::var("IMEWORDS").unwrap_or_else(|_| std::string::String::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../build/ipadic.imewords")));
            std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error} - run `make ipadic-words` first"))
        });
    WORDS.get_or_init(|| Words::parse(text).unwrap())
}

/// The sentence written as the cut's best words, phrases split by |.
fn converted(kana: &str) -> String {
    let stops: Vec<usize> = kana.char_indices().map(|(n, _)| n).chain([kana.len()]).collect();
    let pieces = words().cut(kana, &stops);
    phrases(&pieces)
        .iter()
        .map(|range| pieces[range.clone()].iter().map(|p| p.word.map_or(&kana[p.start..p.end], |w| w.surface)).collect::<String>())
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn sentences_convert() {
    for (kana, want) in [
        ("わたしはがっこうにいきます", "私は|学校に|行きます"),
        ("あしたともだちとえいがをみます", "明日|友達と|映画を|見ます"),
        ("このほんはとてもおもしろい", "この|本は|とても|面白い"),
        ("でんしゃがえきについた", "電車が|駅に|付いた"),
        ("かれはびょういんへいった", "彼は|病院へ|行った"),
        ("みずをのみたい", "水を|飲みたい"),
        ("こーひーをください", "コーヒーを|ください"),
        ("きょうはいいてんきですね", "教は|いい|天気ですね"),
        ("にほんごをべんきょうしています", "日本語を|勉強|しています"),
    ] {
        assert_eq!(converted(kana), want, "{kana}");
    }
}

#[test]
fn the_dictionary_has_what_the_tool_promises() {
    let w = words();
    assert!(w.len() > 80_000, "{} readings", w.len());
    // No kanji outside the Jōyō list (檸檬's are not).
    assert_eq!(w.get("れもん").filter(|x| x.surface == "檸檬").count(), 0);
    // Particles attach, nouns do not; katakana and kana-first verbs'
    // kanji cost more than their kana (KANA_FIRST).
    assert!(w.get("は").any(|x| x.surface == "は" && x.attaches));
    assert!(w.get("がっこう").all(|x| !x.attaches));
    let cost = |reading: &str, surface: &str| w.get(reading).filter(|x| x.surface == surface).map(|x| x.cost).min().unwrap();
    assert!(cost("ほん", "ホン") > cost("ほん", "本"));
    // The kana-only spellings kept: する's, not ひきこむ's.
    assert!(w.get("する").any(|x| x.surface == "する"));
    assert_eq!(w.get("ひきこむ").filter(|x| x.surface == "ひきこむ").count(), 0);
    assert!(w.get("ひきこむ").any(|x| x.surface == "引き込む"));
}

