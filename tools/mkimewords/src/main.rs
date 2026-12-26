//! mkimewords (K234, k234-k232-rest-1): makes the kana method's word
//! dictionary (imedict/data/ipadic.imewords) from IPAdic.
//!
//!   mkimewords IPADIC_DIR UNIHAN_IMEDICT FONT OUT
//!
//! IPADIC_DIR is mecab-ipadic 2.7.0-20070801 unpacked and turned from
//! EUC-JP into UTF-8 (tools/ipadic.sh does both); UNIHAN_IMEDICT is
//! imedict/data/unihan.imedict, whose kana section gives the Jōyō kanji;
//! FONT is fonts/disk/NotoSansCJK-Regular.ttf. The format is
//! `imedict::words`'s doc. The same input makes the same file.
//!
//! What is kept of IPAdic's 392,126 entries, and why:
//!
//! - **No proper names** (Noun.name, Noun.org, Noun.proper, and the
//!   places but the countries and common ones, PLACE_COST: about 150,000
//!   entries): a third of IPAdic, and an input method offers a name's
//!   kanji badly without a name dictionary's frequencies anyway.
//!   No symbols (Symbol.csv: the method types its own 。、「」) and no
//!   Others.csv.
//! - **Kanji only of the Jōyō list** (2,136; 々 too): a word with any
//!   other kanji is left out - the rare spellings, and what the disk's
//!   font may not draw. Every character kept is checked in the font.
//! - **Kana-only independent verbs and adjectives only for the words
//!   Japanese writes in kana** (KANA_WORDS below: する, ある, いる, なる,
//!   できる...): IPAdic has every verb spelt in kana as well (ひきこむ
//!   beside 引き込む, 62,000 entries); the method gives the kana anyway
//!   when a kanji spelling is not wanted. Kana nouns, adverbs,
//!   particles, auxiliaries and the non-independent verbs (いる of
//!   食べている) stay.
//! - **The connection matrix**, 1316 x 1316 contexts (3.4 MB as i16),
//!   is grouped by k-means into RIGHTS x LEFTS classes: the contexts
//!   the words kept use, each side clustered by its row or column of
//!   costs (squared distance, k-means++ seeded by a fixed number, so the
//!   file is the same each time), a class's cost the mean of its
//!   members'. MeCab's BOS/EOS context (0) is a class alone on both
//!   sides. The mean error it costs is printed.
//! - A word's cost is IPAdic's, but for KANA_FIRST below; one surface
//!   and reading with the same
//!   classes is kept once, at its least cost; a reading's words are in
//!   the order of their costs.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

const RIGHTS: usize = 500;
const LEFTS: usize = 500;
const SEED: u64 = 0x4b32_3334;

/// The independent verbs and adjectives Japanese writes in kana, whose
/// kana spellings are kept (IPAdic's lemma, field 7).
const KANA_WORDS: &[&str] = &[
    "する", "ある", "いる", "なる", "できる", "いく", "ゆく", "くる", "みる", "いう", "もらう", "くれる", "あげる", "やる", "しまう", "おく", "ござる", "いただく", "くださる", "おる", "わかる", "いい", "よい",
    "ない", "すごい", "かわいい", "おいしい", "うまい", "つまらない", "いらっしゃる", "おっしゃる", "なさる", "まいる", "いたす", "もうす", "ちょうだい", "みせる", "かける", "つく", "とる", "だす",
];

/// The kanji spellings of verbs Japanese writes in kana (IPAdic's
/// lemma): kept, but each word's cost raised by KANA_FIRST, so the kana
/// spelling is the cut's and the kanji a candidate (して|います, not
/// して|居ます; ございます, not 御座います).
const KANJI_OF_KANA_WORDS: &[&str] = &["居る", "有る", "為る", "成る", "出来る", "御座る", "下さる", "頂く", "戴く", "貰う", "呉れる", "仕舞う", "致す", "為さる", "仰る", "居らっしゃる"];

/// Lemmas whose kanji IPAdic's costs make cheaper than the common verb
/// of the same reading (逝った over 行った, 鋳ます over います): raised
/// by KANA_FIRST too. Picked by hand from the host test's sentences.
const RARE_LEMMAS: &[&str] = &["逝く", "鋳る"];

/// What a word's cost is raised by when its kana spelling should come
/// first: the kanji of KANJI_OF_KANA_WORDS, and every word spelt in
/// katakana (IPAdic's costs are for reading text, where ホン and イイ
/// are cheap; an input method gives katakana by F7, and a loanword with
/// no other spelling, コーヒー, is still the cut's). About the cost of
/// one more common word.
const KANA_FIRST: i32 = 3000;

/// The files read, and the ones left out.
const SKIPPED: &[&str] = &["Noun.name.csv", "Noun.org.csv", "Noun.proper.csv", "Symbol.csv", "Others.csv"];

/// Of the places (Noun.place.csv), only the countries (308: 日本, 中国,
/// アメリカ) and the places IPAdic's costs show are common - below
/// PLACE_COST (about 1,400 of 72,691: 東京 3003, 京都 2135, 大阪 4257,
/// 横浜 5761, not the villages at the 4726 most have).
const PLACE_COST: i32 = 6000;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [dir, unihan, font, out] = &arguments[..] else {
        eprintln!("usage: mkimewords IPADIC_DIR UNIHAN_IMEDICT FONT OUT");
        std::process::exit(2);
    };
    let dir = std::path::Path::new(dir);
    let unihan = std::fs::read_to_string(unihan).unwrap_or_else(|e| fail(&format!("cannot read {unihan}: {e}")));
    let unihan = imedict::Dictionary::parse(&unihan).unwrap_or_else(|e| fail(&format!("unihan.imedict refused: {e:?}")));
    let joyo: BTreeSet<char> = unihan.section(imedict::KANA).unwrap_or_else(|| fail("unihan.imedict has no kana section")).entries().flat_map(|(_, k)| k.chars()).collect();
    let font_bytes = std::fs::read(font).unwrap_or_else(|e| fail(&format!("cannot read {font}: {e}")));
    let font = ttf::Font::parse(&font_bytes).unwrap_or_else(|| fail("the font does not parse"));
    let text = make(dir, &joyo, &|c| font.glyph(c).is_some_and(|g| g != 0));
    std::fs::write(out, text).unwrap_or_else(|e| fail(&format!("cannot write {out}: {e}")));
}

fn fail(why: &str) -> ! {
    eprintln!("mkimewords: {why}");
    std::process::exit(1);
}

fn read(dir: &std::path::Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| fail(&format!("cannot read {name} in {}: {e}", dir.display())))
}

struct Entry {
    reading: String,
    surface: String,
    left: usize,
    right: usize,
    cost: i32,
    attaches: bool,
}

fn is_kanji(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c) || ('\u{F900}'..='\u{FAFF}').contains(&c)
}

fn is_kana(c: char) -> bool {
    ('\u{3041}'..='\u{3096}').contains(&c) || ('\u{30A1}'..='\u{30FA}').contains(&c) || c == 'ー'
}

/// Whether a word of these features attaches to the one before it in a
/// phrase.
fn attaches(pos: &str, sub: &str) -> bool {
    matches!(pos, "助詞" | "助動詞") || sub == "接尾" || (matches!(pos, "動詞" | "形容詞") && sub == "非自立")
}

fn entries(dir: &std::path::Path, joyo: &BTreeSet<char>, drawn: &dyn Fn(char) -> bool) -> Vec<Entry> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| fail(&format!("cannot read {}: {e}", dir.display())))
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".csv"))
        .collect();
    names.sort();
    if names.len() < 20 {
        fail(&format!("{} has {} .csv files, not IPAdic's 26", dir.display(), names.len()));
    }
    let (mut kept, mut seen) = (Vec::new(), 0usize);
    for name in names.iter().filter(|n| !SKIPPED.contains(&n.as_str())) {
        for line in read(dir, name).lines() {
            seen += 1;
            let f: Vec<&str> = line.split(',').collect();
            if f.len() < 12 {
                continue;
            }
            let (surface, reading) = (f[0], f[11]);
            let (Ok(left), Ok(right), Ok(cost)) = (f[1].parse::<usize>(), f[2].parse::<usize>(), f[3].parse::<i32>()) else { continue };
            if surface.is_empty() || reading.is_empty() || !reading.chars().all(is_kana) {
                continue;
            }
            if name == "Noun.place.csv" && f[7] != "国" && cost >= PLACE_COST {
                continue;
            }
            if !surface.chars().all(|c| is_kana(c) || is_kanji(c) || c == '々') || !surface.chars().all(drawn) {
                continue;
            }
            let has_kanji = surface.chars().any(is_kanji);
            if has_kanji && !surface.chars().filter(|&c| is_kanji(c)).all(|c| joyo.contains(&c)) {
                continue;
            }
            if !has_kanji && matches!(f[4], "動詞" | "形容詞") && f[5] == "自立" && !KANA_WORDS.contains(&f[10]) {
                continue;
            }
            let katakana = surface.chars().all(|c| ('\u{30A1}'..='\u{30FA}').contains(&c) || c == 'ー');
            let cost = if katakana || KANJI_OF_KANA_WORDS.contains(&f[10]) || RARE_LEMMAS.contains(&f[10]) { cost + KANA_FIRST } else { cost };
            kept.push(Entry { reading: imedict::hiragana(reading), surface: surface.to_string(), left, right, cost, attaches: attaches(f[4], f[5]) });
        }
    }
    println!("mkimewords: {} of {seen} entries kept", kept.len());
    kept
}

/// A small, fixed random number generator (xorshift64*).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

/// `vectors` grouped into `k` classes by k-means; vector 0 is a class
/// alone (class 0). Each vector's class.
fn kmeans(vectors: &[Vec<f64>], k: usize, random: &mut Random) -> Vec<usize> {
    let n = vectors.len();
    if n <= k {
        return (0..n).collect();
    }
    let distance = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f64>();
    // k-means++ over vectors 1.., class 0 kept for vector 0.
    let mut centres: Vec<Vec<f64>> = vec![vectors[0].clone(), vectors[1 + (random.next() as usize) % (n - 1)].clone()];
    let mut nearest: Vec<f64> = vectors.iter().map(|v| distance(v, &centres[1])).collect();
    while centres.len() < k {
        let total: f64 = nearest[1..].iter().sum();
        let mut pick = (random.next() >> 11) as f64 / (1u64 << 53) as f64 * total;
        let mut chosen = n - 1;
        for (i, &d) in nearest.iter().enumerate().skip(1) {
            if pick < d {
                chosen = i;
                break;
            }
            pick -= d;
        }
        centres.push(vectors[chosen].clone());
        for (i, v) in vectors.iter().enumerate() {
            nearest[i] = nearest[i].min(distance(v, centres.last().unwrap()));
        }
    }
    let mut class = vec![0usize; n];
    for _round in 0..60 {
        let mut changed = false;
        for (i, v) in vectors.iter().enumerate().skip(1) {
            let best = (1..k).min_by(|&a, &b| distance(v, &centres[a]).total_cmp(&distance(v, &centres[b]))).unwrap();
            if class[i] != best {
                class[i] = best;
                changed = true;
            }
        }
        if !changed {
            break;
        }
        for (c, centre) in centres.iter_mut().enumerate().skip(1) {
            let members: Vec<&Vec<f64>> = vectors.iter().enumerate().filter(|&(i, _)| i > 0 && class[i] == c).map(|(_, v)| v).collect();
            if members.is_empty() {
                continue;
            }
            for (d, x) in centre.iter_mut().enumerate() {
                *x = members.iter().map(|m| m[d]).sum::<f64>() / members.len() as f64;
            }
        }
    }
    // Classes in order of first use, no empty one.
    let mut renumber = HashMap::new();
    renumber.insert(0, 0);
    for c in class.iter_mut() {
        let next = renumber.len();
        *c = *renumber.entry(*c).or_insert(next);
    }
    class
}

fn make(dir: &std::path::Path, joyo: &BTreeSet<char>, drawn: &dyn Fn(char) -> bool) -> String {
    let entries = entries(dir, joyo, drawn);
    // The matrix: `right left cost` lines after the sizes.
    let matrix_text = read(dir, "matrix.def");
    let mut lines = matrix_text.lines();
    let size: Vec<usize> = lines.next().unwrap_or("").split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let [rights_all, lefts_all] = size[..] else { fail("matrix.def's first line is not two sizes") };
    let mut matrix = vec![0i32; rights_all * lefts_all];
    for line in lines {
        let v: Vec<i32> = line.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        if let [r, l, c] = v[..] {
            matrix[r as usize * lefts_all + l as usize] = c;
        }
    }
    // The contexts used, 0 first.
    let used_rights: Vec<usize> = std::iter::once(0).chain(entries.iter().map(|e| e.right).collect::<BTreeSet<_>>().into_iter().filter(|&r| r != 0)).collect();
    let used_lefts: Vec<usize> = std::iter::once(0).chain(entries.iter().map(|e| e.left).collect::<BTreeSet<_>>().into_iter().filter(|&l| l != 0)).collect();
    let mut random = Random(SEED);
    let rows: Vec<Vec<f64>> = used_rights.iter().map(|&r| used_lefts.iter().map(|&l| f64::from(matrix[r * lefts_all + l])).collect()).collect();
    let columns: Vec<Vec<f64>> = used_lefts.iter().map(|&l| used_rights.iter().map(|&r| f64::from(matrix[r * lefts_all + l])).collect()).collect();
    // MKIMEWORDS_CLASSES=N: N classes each side instead (to measure what
    // the grouping costs; 2000 keeps every context its own).
    let wanted = std::env::var("MKIMEWORDS_CLASSES").ok().and_then(|n| n.parse().ok());
    let right_class = kmeans(&rows, wanted.unwrap_or(RIGHTS), &mut random);
    let left_class = kmeans(&columns, wanted.unwrap_or(LEFTS), &mut random);
    let rights = right_class.iter().max().unwrap() + 1;
    let lefts = left_class.iter().max().unwrap() + 1;
    let mut sums = vec![(0i64, 0i64); rights * lefts];
    for (ri, &r) in used_rights.iter().enumerate() {
        for (li, &l) in used_lefts.iter().enumerate() {
            let s = &mut sums[right_class[ri] * lefts + left_class[li]];
            s.0 += i64::from(matrix[r * lefts_all + l]);
            s.1 += 1;
        }
    }
    let classes: Vec<i32> = sums.iter().map(|&(s, n)| if n == 0 { 0 } else { (s as f64 / n as f64).round().clamp(-32768.0, 32767.0) as i32 }).collect();
    let mut error = 0f64;
    for (ri, &r) in used_rights.iter().enumerate() {
        for (li, &l) in used_lefts.iter().enumerate() {
            error += f64::from((classes[right_class[ri] * lefts + left_class[li]] - matrix[r * lefts_all + l]).abs());
        }
    }
    println!(
        "mkimewords: {} right and {} left contexts used, in {rights} x {lefts} classes; mean error {:.0} (a connection's cost: mean {:.0})",
        used_rights.len(),
        used_lefts.len(),
        error / (used_rights.len() * used_lefts.len()) as f64,
        used_rights.iter().flat_map(|&r| used_lefts.iter().map(move |&l| (r, l))).map(|(r, l)| f64::from(matrix[r * lefts_all + l].abs())).sum::<f64>() / (used_rights.len() * used_lefts.len()) as f64
    );
    let right_of: HashMap<usize, usize> = used_rights.iter().zip(&right_class).map(|(&r, &c)| (r, c)).collect();
    let left_of: HashMap<usize, usize> = used_lefts.iter().zip(&left_class).map(|(&l, &c)| (l, c)).collect();
    // Words by reading; one surface with the same classes once.
    let mut by_reading: BTreeMap<Vec<u8>, BTreeMap<(String, usize, usize, bool), i32>> = BTreeMap::new();
    for e in &entries {
        let key = (e.surface.clone(), left_of[&e.left], right_of[&e.right], e.attaches);
        let cost = e.cost.clamp(-32768, 32767);
        let slot = by_reading.entry(e.reading.as_bytes().to_vec()).or_default().entry(key).or_insert(cost);
        *slot = (*slot).min(cost);
    }
    // The unknown kana: IPAdic's unk.def HIRAGANA as a common noun.
    let unknown_id = read(dir, "left-id.def").lines().find_map(|l| l.split_once(' ').filter(|(_, f)| *f == "名詞,一般,*,*,*,*,*").and_then(|(id, _)| id.parse::<usize>().ok()));
    let unknown_id = unknown_id.unwrap_or_else(|| fail("left-id.def has no 名詞,一般"));
    let unknown_cost = read(dir, "unk.def").lines().find_map(|l| l.strip_prefix("HIRAGANA,").and_then(|r| r.split(',').nth(2)).and_then(|c| c.parse::<i32>().ok()));
    let unknown_cost = unknown_cost.unwrap_or_else(|| fail("unk.def has no HIRAGANA"));
    let unknown_left = *left_of.get(&unknown_id).unwrap_or_else(|| fail("no word kept is a common noun"));
    let unknown_right = *right_of.get(&unknown_id).unwrap_or_else(|| fail("no word kept is a common noun"));

    let mut out = String::new();
    let _ = writeln!(out, "{}", imedict::words::MAGIC);
    let _ = writeln!(out, "# The kana method's words (K234, k234-k232-rest-1): made by tools/mkimewords from");
    let _ = writeln!(out, "# IPAdic, mecab-ipadic-2.7.0-20070801.tar.gz (SHA-256 b62f527d881c504576baed9c6ef6561554658b175ce6ae0096a60307e49e3523),");
    let _ = writeln!(out, "# Copyright 2000-2003 Nara Institute of Science and Technology; entries from ICOT Free Software.");
    let _ = writeln!(out, "# Its licence, which this file is distributed under, is LICENSE-ipadic beside it.");
    let _ = writeln!(out, "# {} readings, {} words; the connection matrix in {rights} x {lefts} classes.", by_reading.len(), by_reading.values().map(|w| w.len()).sum::<usize>());
    let _ = writeln!(out, "@matrix {rights} {lefts}");
    for r in 0..rights {
        let row: Vec<String> = (0..lefts).map(|l| classes[r * lefts + l].to_string()).collect();
        let _ = writeln!(out, "{}", row.join(" "));
    }
    let _ = writeln!(out, "@unknown {unknown_left} {unknown_right} {unknown_cost}");
    let _ = writeln!(out, "@words");
    for (reading, words) in &by_reading {
        let mut words: Vec<(&(String, usize, usize, bool), &i32)> = words.iter().collect();
        words.sort_by_key(|&(k, c)| (*c, k.clone()));
        let _ = write!(out, "{}", String::from_utf8_lossy(reading));
        for ((surface, left, right, attaches), cost) in words {
            let _ = write!(out, "\t{surface} {left} {right} {cost}{}", if *attaches { " a" } else { "" });
        }
        out.push('\n');
    }
    println!("mkimewords: {} readings, {} bytes", by_reading.len(), out.len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kmeans_keeps_the_sentence_ends_alone_and_groups_alike_rows() {
        // Row 0 (BOS/EOS) is like row 1, but must stay alone; rows 1-3
        // and 4-5 are two groups.
        let rows: Vec<Vec<f64>> = [[0.0, 0.0], [0.0, 1.0], [0.0, 2.0], [1.0, 0.0], [900.0, 900.0], [901.0, 899.0]].iter().map(|r| r.to_vec()).collect();
        let class = kmeans(&rows, 3, &mut Random(SEED));
        assert_eq!(class[0], 0);
        assert!(class[1..].iter().all(|&c| c != 0));
        assert_eq!(class[1], class[2]);
        assert_eq!(class[1], class[3]);
        assert_eq!(class[4], class[5]);
        assert_ne!(class[1], class[4]);
        // As many classes as rows: each its own.
        assert_eq!(kmeans(&rows[..3], 3, &mut Random(SEED)), [0, 1, 2]);
        // The same seed, the same classes.
        assert_eq!(kmeans(&rows, 3, &mut Random(SEED)), class);
    }

    #[test]
    fn particles_auxiliaries_suffixes_and_dependent_verbs_attach() {
        assert!(attaches("助詞", "格助詞"));
        assert!(attaches("助動詞", "*"));
        assert!(attaches("名詞", "接尾"));
        assert!(attaches("動詞", "非自立"));
        assert!(attaches("形容詞", "非自立"));
        assert!(!attaches("動詞", "自立"));
        assert!(!attaches("名詞", "一般"));
        assert!(!attaches("名詞", "非自立"));
        assert!(!attaches("副詞", "一般"));
    }

    #[test]
    fn kana_and_kanji_are_told_apart() {
        assert!("わたしヴァーー".chars().all(is_kana));
        assert!(!is_kana('私') && is_kanji('私') && !is_kanji('々'));
    }
}
