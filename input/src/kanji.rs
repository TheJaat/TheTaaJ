//! Kanji for the kana method (ime-6, K234): a small dictionary of
//! everyday words, by their reading in hiragana.
//!
//! Japanese is written in kanji and kana together. ime-4 typed the kana
//! only; this offers the kanji of a word whose reading is the whole
//! composition, as numbered candidates, the way pinyin offers its
//! characters: `nihon` shows 1.日本, and the digit commits it. Space and
//! Enter still commit the kana as typed, so nothing ime-4 did changes.
//!
//! A real input method converts whole phrases with a dictionary of
//! hundreds of thousands of readings (SKK's, Mozc's) and grammar to
//! split them. This is not that: a few hundred common words, written
//! here, each in the disk's CJK font (JIS X 0208 - a host test checks).
//! The big dictionary, on the disk and read by `ime`, is a later step.

/// Readings (hiragana) and the words they are written as, most common
/// first where one reading has several. A reading may be on more than
/// one line; its words are offered in the order of the lines.
pub const WORDS: &[(&str, &str)] = &[
    // People and family.
    ("わたし", "私"),
    ("あなた", "貴方"),
    ("ひと", "人"),
    ("ひとびと", "人々"),
    ("ともだち", "友達"),
    ("せんせい", "先生"),
    ("がくせい", "学生"),
    ("おとこ", "男"),
    ("おんな", "女"),
    ("こども", "子供"),
    ("ちち", "父"),
    ("はは", "母"),
    ("あに", "兄"),
    ("あね", "姉"),
    ("おとうと", "弟"),
    ("いもうと", "妹"),
    ("かぞく", "家族"),
    ("なまえ", "名前"),
    ("いしゃ", "医者"),
    // Time.
    ("きょう", "今日"),
    ("あした", "明日"),
    ("きのう", "昨日"),
    ("いま", "今"),
    ("じかん", "時間"),
    ("とし", "年"),
    ("ねん", "年"),
    ("しゅう", "週"),
    ("あさ", "朝"),
    ("ひる", "昼"),
    ("ばん", "晩"),
    ("よる", "夜"),
    ("まいにち", "毎日"),
    ("ごぜん", "午前"),
    ("ごご", "午後"),
    // Places.
    ("にほん", "日本"),
    ("にほんご", "日本語"),
    ("にほんじん", "日本人"),
    ("ちゅうごく", "中国"),
    ("かんこく", "韓国"),
    ("とうきょう", "東京"),
    ("おおさか", "大阪"),
    ("きょうと", "京都"),
    ("くに", "国"),
    ("せかい", "世界"),
    ("まち", "町"),
    ("まち", "街"),
    ("いえ", "家"),
    ("うち", "家"),
    ("へや", "部屋"),
    ("みせ", "店"),
    ("えき", "駅"),
    ("がっこう", "学校"),
    ("だいがく", "大学"),
    ("かいしゃ", "会社"),
    ("びょういん", "病院"),
    ("ぎんこう", "銀行"),
    ("こうえん", "公園"),
    ("としょかん", "図書館"),
    ("しょくどう", "食堂"),
    // Nature.
    ("ひ", "日"),
    ("ひ", "火"),
    ("つき", "月"),
    ("き", "木"),
    ("き", "気"),
    ("みず", "水"),
    ("かね", "金"),
    ("つち", "土"),
    ("やま", "山"),
    ("かわ", "川"),
    ("うみ", "海"),
    ("そら", "空"),
    ("あめ", "雨"),
    ("ゆき", "雪"),
    ("はな", "花"),
    ("はな", "鼻"),
    ("いぬ", "犬"),
    ("ねこ", "猫"),
    ("とり", "鳥"),
    ("さかな", "魚"),
    ("てんき", "天気"),
    // The body.
    ("め", "目"),
    ("みみ", "耳"),
    ("くち", "口"),
    ("て", "手"),
    ("あし", "足"),
    ("あたま", "頭"),
    ("からだ", "体"),
    ("こころ", "心"),
    ("げんき", "元気"),
    ("びょうき", "病気"),
    // Things.
    ("ほん", "本"),
    ("じしょ", "辞書"),
    ("かんじ", "漢字"),
    ("ことば", "言葉"),
    ("しんぶん", "新聞"),
    ("でんわ", "電話"),
    ("でんき", "電気"),
    ("でんしゃ", "電車"),
    ("くるま", "車"),
    ("ひこうき", "飛行機"),
    ("ちず", "地図"),
    ("かみ", "紙"),
    ("かみ", "髪"),
    ("かみ", "神"),
    ("はし", "橋"),
    ("はし", "箸"),
    ("みち", "道"),
    ("ごはん", "ご飯"),
    ("にく", "肉"),
    ("おちゃ", "お茶"),
    ("こうちゃ", "紅茶"),
    ("しごと", "仕事"),
    ("べんきょう", "勉強"),
    ("りょこう", "旅行"),
    ("おかね", "お金"),
    ("えん", "円"),
    // Numbers.
    ("いち", "一"),
    ("に", "二"),
    ("さん", "三"),
    ("よん", "四"),
    ("ご", "五"),
    ("ろく", "六"),
    ("なな", "七"),
    ("はち", "八"),
    ("きゅう", "九"),
    ("じゅう", "十"),
    ("ひゃく", "百"),
    ("せん", "千"),
    ("まん", "万"),
    // Words that do.
    ("みる", "見る"),
    ("たべる", "食べる"),
    ("のむ", "飲む"),
    ("いく", "行く"),
    ("くる", "来る"),
    ("かく", "書く"),
    ("よむ", "読む"),
    ("はなす", "話す"),
    ("きく", "聞く"),
    ("かう", "買う"),
    ("まつ", "待つ"),
    ("わかる", "分かる"),
    ("しる", "知る"),
    ("つくる", "作る"),
    ("おもう", "思う"),
    // Words that describe.
    ("おおきい", "大きい"),
    ("ちいさい", "小さい"),
    ("あたらしい", "新しい"),
    ("ふるい", "古い"),
    ("たかい", "高い"),
    ("やすい", "安い"),
    ("すき", "好き"),
];

/// The words written for `reading` (hiragana), in the dictionary's order,
/// into `out`; how many. At most `out.len()`.
pub fn words<'a>(reading: &str, out: &mut [&'static str]) -> usize {
    let mut n = 0;
    for &(spelled, word) in WORDS {
        if spelled == reading && n < out.len() {
            out[n] = word;
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_gives_its_words_in_order() {
        let mut out = [""; 9];
        let n = words("にほん", &mut out);
        assert_eq!(&out[..n], ["日本"]);
        let n = words("かみ", &mut out);
        assert_eq!(&out[..n], ["紙", "髪", "神"]);
        assert_eq!(words("ぬぬ", &mut out), 0);
        let mut one = [""; 1];
        assert_eq!(words("かみ", &mut one), 1, "no more than room");
    }

    #[test]
    fn every_reading_is_hiragana_and_every_word_is_written_otherwise() {
        for &(reading, word) in WORDS {
            assert!(reading.chars().all(|c| ('\u{3041}'..='\u{3096}').contains(&c) || c == 'ー'), "{reading}");
            assert_ne!(reading, word);
            assert!(word.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)), "{word} has no kanji");
            // No line twice.
            assert_eq!(WORDS.iter().filter(|&&w| w == (reading, word)).count(), 1, "{reading} {word}");
        }
    }

    #[test]
    fn no_reading_has_more_words_than_one_page() {
        for &(reading, _) in WORDS {
            assert!(WORDS.iter().filter(|w| w.0 == reading).count() <= crate::ime::PAGE, "{reading}");
        }
    }
}
