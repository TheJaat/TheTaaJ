//! mkimedict (K234): makes the input methods' dictionary
//! (imedict/data/unihan.imedict) from Unicode's Unihan database, keeping
//! only what the disk's CJK font can draw.
//!
//!   mkimedict UNIHAN_DIR FONT OUT
//!
//! UNIHAN_DIR is Unihan.zip unpacked (tools/unihan.sh fetches it); FONT
//! is fonts/disk/NotoSansCJK-Regular.ttf. What each section holds, and
//! in what order, is imedict's doc. The same input makes the same file.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

/// Unihan's fields, by code point: field name to value.
type Fields = HashMap<u32, HashMap<String, String>>;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [dir, font, out] = &arguments[..] else {
        eprintln!("usage: mkimedict UNIHAN_DIR FONT OUT");
        std::process::exit(2);
    };
    let (fields, version, date) = read_unihan(std::path::Path::new(dir));
    let font_bytes = std::fs::read(font).unwrap_or_else(|e| fail(&format!("cannot read {font}: {e}")));
    let font = ttf::Font::parse(&font_bytes).unwrap_or_else(|| fail("the font does not parse"));
    let drawn = |c: char| font.glyph(c).is_some();
    let (text, counts) = make(&fields, &version, &date, &drawn);
    std::fs::write(out, text).unwrap_or_else(|e| fail(&format!("cannot write {out}: {e}")));
    for (name, readings, characters, undrawn) in counts {
        println!("mkimedict: {name}: {readings} readings, {characters} characters ({undrawn} not in the font, left out)");
    }
}

fn fail(why: &str) -> ! {
    eprintln!("mkimedict: {why}");
    std::process::exit(1);
}

/// Every Unihan_*.txt in `dir`: the fields, and the version and date
/// their headers give.
fn read_unihan(dir: &std::path::Path) -> (Fields, String, String) {
    let mut fields = Fields::new();
    let (mut version, mut date) = (String::new(), String::new());
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| fail(&format!("cannot read {}: {e}", dir.display())))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("Unihan_") && n.ends_with(".txt")))
        .collect();
    names.sort();
    if names.is_empty() {
        fail(&format!("no Unihan_*.txt in {}", dir.display()));
    }
    for path in names {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| fail(&format!("cannot read {}: {e}", path.display())));
        parse_into(&text, &mut fields, &mut version, &mut date);
    }
    (fields, version, date)
}

fn parse_into(text: &str, fields: &mut Fields, version: &mut String, date: &mut String) {
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("# Unicode Version ") {
            *version = v.trim().to_string();
        } else if let Some(d) = line.strip_prefix("# Date: ") {
            *date = d.split_whitespace().next().unwrap_or("").to_string();
        }
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let (Some(point), Some(field), Some(value)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let Some(point) = point.strip_prefix("U+").and_then(|h| u32::from_str_radix(h, 16).ok()) else { continue };
        fields.entry(point).or_default().insert(field.to_string(), value.to_string());
    }
}

/// The dictionary's text, and for each section its readings, its
/// characters and how many were left out for the font.
fn make(fields: &Fields, version: &str, date: &str, drawn: &dyn Fn(char) -> bool) -> (String, Vec<(&'static str, usize, usize, usize)>) {
    let strokes = |point: u32| -> u32 {
        fields.get(&point).and_then(|f| f.get("kTotalStrokes")).and_then(|v| v.split_whitespace().next()).and_then(|v| v.parse().ok()).unwrap_or(99)
    };
    let mut points: Vec<u32> = fields.keys().copied().collect();
    points.sort_unstable();

    // reading -> [(character, rank key)]
    let mut pinyin: BTreeMap<String, Vec<(u32, (std::cmp::Reverse<u64>, u32))>> = BTreeMap::new();
    let mut kana: BTreeMap<String, Vec<(u32, (std::cmp::Reverse<u64>, u32))>> = BTreeMap::new();
    let mut hangul: BTreeMap<String, Vec<(u32, (std::cmp::Reverse<u64>, u32))>> = BTreeMap::new();
    let mut undrawn = [0usize; 3];
    for &point in &points {
        let f = &fields[&point];
        let Some(c) = char::from_u32(point) else { continue };
        let ink = drawn(c);
        if let Some(readings) = f.get("kTGHZ2013") {
            if !ink {
                undrawn[0] += 1;
            } else {
                // kHanyuPinlu: "zhōng(4875) zhòng(66)" - how often each.
                let mut counts: HashMap<String, u64> = HashMap::new();
                for item in f.get("kHanyuPinlu").map(String::as_str).unwrap_or("").split_whitespace() {
                    if let Some((reading, count)) = item.strip_suffix(')').and_then(|i| i.split_once('(')) {
                        if let (Some(key), Ok(count)) = (imedict::toneless(reading), count.parse::<u64>()) {
                            *counts.entry(key).or_default() += count;
                        }
                    }
                }
                // kTGHZ2013: "480.020:zhōng 481.040:zhòng".
                for item in readings.split_whitespace() {
                    let Some(key) = item.split_once(':').and_then(|(_, r)| imedict::toneless(r)) else { continue };
                    let rank = (std::cmp::Reverse(counts.get(&key).copied().unwrap_or(0)), strokes(point));
                    add(&mut pinyin, key, point, rank);
                }
            }
        }
        if f.contains_key("kJoyoKanji") {
            if !ink {
                undrawn[1] += 1;
            } else {
                for reading in f.get("kJapanese").map(String::as_str).unwrap_or("").split_whitespace() {
                    let reading = imedict::hiragana(reading);
                    if reading.chars().all(|c| ('\u{3041}'..='\u{3096}').contains(&c) || c == 'ー') {
                        add(&mut kana, reading, point, (std::cmp::Reverse(0), strokes(point)));
                    }
                }
            }
        }
        if f.contains_key("kKoreanEducationHanja") {
            if !ink {
                undrawn[2] += 1;
            } else {
                // kHangul: "중:0E" - the reading, then its sources.
                for item in f.get("kHangul").map(String::as_str).unwrap_or("").split_whitespace() {
                    let reading = item.split(':').next().unwrap_or("");
                    if !reading.is_empty() && reading.chars().all(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
                        add(&mut hangul, reading.to_string(), point, (std::cmp::Reverse(0), strokes(point)));
                    }
                }
            }
        }
    }

    let mut text = String::new();
    text.push_str(imedict::MAGIC);
    text.push('\n');
    let _ = writeln!(text, "# Made by tools/mkimedict from Unicode's Unihan database, version {version} ({date}),");
    text.push_str("# keeping what fonts/disk/NotoSansCJK-Regular.ttf draws. Unihan is Unicode's,\n");
    text.push_str("# under the Unicode License V3: imedict/data/LICENSE-unicode. The sections and\n");
    text.push_str("# their order: imedict/src/lib.rs.\n");
    let mut counts = Vec::new();
    for ((name, map), left_out) in [(imedict::PINYIN, pinyin), (imedict::KANA, kana), (imedict::HANGUL, hangul)].into_iter().zip(undrawn) {
        let _ = writeln!(text, "@{name}");
        let mut characters = std::collections::HashSet::new();
        // BTreeMap<String> orders by the strings' bytes, as the reader
        // wants.
        for (reading, mut found) in map.iter().map(|(r, f)| (r, f.clone())) {
            found.sort_by_key(|&(point, rank)| (rank, point));
            let written: String = found.iter().filter_map(|&(point, _)| char::from_u32(point)).collect();
            characters.extend(found.iter().map(|&(point, _)| point));
            let _ = writeln!(text, "{reading}\t{written}");
        }
        counts.push((name, map.len(), characters.len(), left_out));
    }
    (text, counts)
}

/// `point` under `reading`, once: if twice (two tones, one toneless
/// reading), the better rank kept.
fn add(map: &mut BTreeMap<String, Vec<(u32, (std::cmp::Reverse<u64>, u32))>>, reading: String, point: u32, rank: (std::cmp::Reverse<u64>, u32)) {
    let list = map.entry(reading).or_default();
    match list.iter_mut().find(|(p, _)| *p == point) {
        Some(entry) => entry.1 = entry.1.min(rank),
        None => list.push((point, rank)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Unicode Version 18.0.0\n# Date: 2026-07-31 00:00:00 GMT [KL]\n\
U+4E2D\tkTGHZ2013\t480.020:zhōng 481.040:zhòng\n\
U+4E2D\tkHanyuPinlu\tzhōng(4875) zhòng(66)\n\
U+4E2D\tkTotalStrokes\t4\n\
U+4E2D\tkJoyoKanji\t2010\n\
U+4E2D\tkJapanese\tチュウ チュ なか あたる\n\
U+4E2D\tkKoreanEducationHanja\t2007\n\
U+4E2D\tkHangul\t중:0E\n\
U+79CD\tkTGHZ2013\t1.0:zhǒng 2.0:zhòng\n\
U+79CD\tkHanyuPinlu\tzhǒng(900) zhòng(10)\n\
U+79CD\tkTotalStrokes\t9\n\
U+91CD\tkTGHZ2013\t3.0:zhòng 4.0:chóng\n\
U+91CD\tkTotalStrokes\t9\n\
U+91CD\tkJoyoKanji\t2010\n\
U+91CD\tkJapanese\tジュウ チョウ おもい え\n\
U+91CD\tkHangul\t중:0E\n\
U+91CD\tkKoreanEducationHanja\t2007\n\
U+7DD1\tkTGHZ2013\t5.0:lǜ\n\
U+7DD1\tkTotalStrokes\t14\n\
U+4E00\tkTGHZ2013\t6.0:yī\n\
U+4E00\tkTotalStrokes\t1\n";

    fn made(drawn: &dyn Fn(char) -> bool) -> (String, Vec<(&'static str, usize, usize, usize)>) {
        let (mut fields, mut version, mut date) = (Fields::new(), String::new(), String::new());
        parse_into(SAMPLE, &mut fields, &mut version, &mut date);
        assert_eq!((version.as_str(), date.as_str()), ("18.0.0", "2026-07-31"));
        make(&fields, &version, &date, drawn)
    }

    #[test]
    fn readings_are_grouped_and_ranked() {
        let (text, counts) = made(&|_| true);
        let d = imedict::Dictionary::parse(&text).unwrap();
        let p = d.section(imedict::PINYIN).unwrap();
        // zhong: 中 (4875 + 66) before 种 (900 + 10) before 重 (no count).
        assert_eq!(p.get("zhong"), Some("中种重"));
        assert_eq!(p.get("chong"), Some("重"));
        assert_eq!(p.get("lv"), Some("緑"));
        let k = d.section(imedict::KANA).unwrap();
        assert_eq!(k.get("ちゅう"), Some("中"));
        assert_eq!(k.get("じゅう"), Some("重"));
        assert_eq!(k.get("なか"), Some("中"));
        let h = d.section(imedict::HANGUL).unwrap();
        // By strokes: 中 (4) before 重 (9).
        assert_eq!(h.get("중"), Some("中重"));
        assert_eq!(counts[0], ("pinyin", 4, 5, 0));
        // The same input, the same file.
        assert_eq!(made(&|_| true).0, text);
        assert!(text.contains("version 18.0.0 (2026-07-31)"));
    }

    #[test]
    fn what_the_font_lacks_is_left_out() {
        let (text, counts) = made(&|c| c != '种' && c != '重');
        let d = imedict::Dictionary::parse(&text).unwrap();
        assert_eq!(d.section(imedict::PINYIN).unwrap().get("zhong"), Some("中"));
        assert_eq!(d.section(imedict::PINYIN).unwrap().get("chong"), None);
        assert_eq!(d.section(imedict::HANGUL).unwrap().get("중"), Some("中"));
        assert_eq!(counts[0].3, 2);
        assert_eq!(counts[1].3, 1);
        assert_eq!(counts[2].3, 1);
    }
}
