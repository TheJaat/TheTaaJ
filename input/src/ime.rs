//! Input methods (K234): text a keyboard has no keys for, composed from
//! keys it has. While one is on, the letters typed are not sent to the
//! window as they come: they are the *composition*, shown at the caret
//! with the *candidates* - what they may stand for - under it, and only
//! the candidate chosen is sent, as if it had been typed.
//!
//! This is the state machine, the same for every method: what each key
//! does to the composition, which candidates show, what is committed.
//! The `ime` program runs it in a window of its own, which the display
//! hands the keys to while the method is on (Ctrl+Space), and types what
//! it commits into the window they were meant for.
//! The first method is pinyin - Chinese written with the Latin letters
//! of its sounds ("nihao" for 你好) - from a small table of common
//! syllables and phrases: the fonts on the disk have every character of
//! GB 2312, so whatever it offers can be shown. A bigger dictionary, and
//! other methods (Japanese kana to kanji, Korean jamo to syllables, the
//! Indian scripts' transliterations), are tables and rules on the same
//! machine.
//!
//! The keys, as pinyin input methods have them everywhere:
//!   a-z      add a letter to the composition
//!   space    commit the first candidate (the letters, if there is none)
//!   1-9      commit that candidate of the page shown
//!   - =      the page before, the page after
//!   Enter    commit the letters as they are
//!   Backspace  take the last letter back; Escape  forget them all
//! A candidate standing for only the first syllables commits those, and
//! the rest stay to be composed ("nihao": 你 takes "ni", "hao" stays).
//! With nothing composed every key goes to the window as it always does.
//!
//! The second method (ime-2) is Devanagari by transliteration - Hindi,
//! Marathi, Sanskrit, Nepali written with the Latin letters of their
//! sounds, as ITRANS spells them ("namaste" for नमस्ते, "hindI" for
//! हिन्दी). It has no dictionary: the letters are turned into Devanagari
//! by rules (`devanagari`) as they are typed, and the composition shows
//! both. A consonant after a consonant joins it with a virama (्), so the
//! font's conjuncts form; a vowel after a consonant is its vowel sign; a
//! consonant at the end keeps its inherent "a", as Hindi is written.
//! Capitals are their own letters (T ट, t त; A आ). Its keys:
//!   letters  add to the composition
//!   space    commit the Devanagari, and a space
//!   .        commit the Devanagari, and a danda (।)
//!   Enter    commit the letters as they are
//!   Backspace, Escape  as pinyin's
//!
//! The fifth (k234-scripts-1) is Gujarati by the same ITRANS spelling:
//! `ime gujarati &`, then "namaste" is નમસ્તે and "gujarAtI" ગુજરાતી. The
//! Gujarati block (U+0A80) is laid out as Devanagari's (U+0900), letter
//! for letter at 0x180 further on, and every letter the spelling makes
//! is there (checked against Unicode's names), so the rules are
//! Devanagari's and only the code points move (`gujarati`). Its keys
//! are Devanagari's, but `.` commits a full stop, as Gujarati is
//! written today, not a danda.
//!
//! The third (ime-3) is Korean on the two-set layout (`crate::hangul`):
//! each key a jamo, put together into syllable blocks as they are typed.
//! Only the syllable being typed is composed: one that is finished (the
//! next key began another, and nothing can change it now) is committed
//! at once, as Korean input methods do, so text appears as it is typed.
//! Its keys:
//!   letters  a jamo (Shift: ㅃ ㅉ ㄸ ㄲ ㅆ ㅒ ㅖ)
//!   space    commit the syllable, and a space
//!   Enter    commit the syllable (Enter again goes to the window)
//!   a digit or a sign  commit the syllable, and it
//!   Backspace  take back the last jamo
//!   Escape, an arrow, Home, End, Tab...  commit the syllable, then the key
//!
//! The fourth (ime-4) is Japanese kana typed in romaji (`crate::kana`):
//! "konnichiha" is こんにちは as it is typed. No dictionary yet, so the
//! kana are what is committed. Its keys:
//!   letters, -  add to the composition (- is the long vowel mark ー)
//!   space, Enter  commit the hiragana
//!   Ctrl+K   commit it in katakana (コーヒー)
//!   . , [ ]  the Japanese 。、「」 - after the kana, or alone
//!   a digit or another sign  commit the kana, and it
//!   Backspace a letter; Escape  give the composition up
//!
//! Every method, with letters composed, commits them before a key that
//! is no text (an arrow, Home, End, Tab, a function key) and passes the
//! key on (`Outcome::CommitAndPass`): pinyin its letters as they are,
//! Devanagari its Devanagari, kana its hiragana. Escape gives the
//! composition up in pinyin, Devanagari and kana, as Chinese and
//! Japanese input methods do; in Hangul it commits.

use crate::Key;

/// The most letters composed at once.
pub const LETTERS_MAX: usize = 24;
/// The candidates shown at once, numbered 1 to 9.
pub const PAGE: usize = 9;
/// The most candidates one composition has.
pub const CANDIDATES_MAX: usize = 64;
/// The most bytes one commit is: the longest composition in Devanagari
/// (three bytes a character, a virama between consonants) and a space.
pub const COMMIT_MAX: usize = 6 * LETTERS_MAX + 4;

/// The input methods there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Pinyin,
    /// Devanagari, transliterated (ime-2).
    Devanagari,
    /// Korean, on the two-set layout (ime-3).
    Hangul,
    /// Japanese kana, typed in romaji (ime-4).
    Kana,
    /// Gujarati, transliterated as Devanagari is (k234-scripts-1).
    Gujarati,
    /// The other Indian scripts, by the same ITRANS spelling with each
    /// script's own exceptions (k234-ime-2; `Script`).
    Bengali,
    Gurmukhi,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    /// Oriya (Odia), by the same spelling (k234-k232-rest-1).
    Oriya,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::Pinyin => "pinyin",
            Method::Devanagari => "devanagari",
            Method::Hangul => "hangul",
            Method::Kana => "kana",
            Method::Gujarati => "gujarati",
            Method::Bengali => "bengali",
            Method::Gurmukhi => "gurmukhi",
            Method::Tamil => "tamil",
            Method::Telugu => "telugu",
            Method::Kannada => "kannada",
            Method::Malayalam => "malayalam",
            Method::Oriya => "oriya",
        }
    }

    /// The Indic script a method types by ITRANS's rules; None for
    /// pinyin, Hangul and kana.
    pub fn script(self) -> Option<Script> {
        Some(match self {
            Method::Devanagari => Script::Devanagari,
            Method::Gujarati => Script::Gujarati,
            Method::Bengali => Script::Bengali,
            Method::Gurmukhi => Script::Gurmukhi,
            Method::Tamil => Script::Tamil,
            Method::Telugu => Script::Telugu,
            Method::Kannada => Script::Kannada,
            Method::Malayalam => Script::Malayalam,
            Method::Oriya => Script::Oriya,
            Method::Pinyin | Method::Hangul | Method::Kana => return None,
        })
    }

    /// Typed by ITRANS's rules into an Indic script (Devanagari,
    /// Gujarati, and since k234-ime-2 Bengali, Gurmukhi, Tamil, Telugu,
    /// Kannada, Malayalam): no candidates, the composition's script
    /// shown.
    pub fn is_indic(self) -> bool {
        self.script().is_some()
    }

    pub fn from_name(name: &[u8]) -> Option<Method> {
        match name {
            b"pinyin" => Some(Method::Pinyin),
            b"devanagari" | b"hindi" => Some(Method::Devanagari),
            b"hangul" | b"korean" => Some(Method::Hangul),
            b"kana" | b"japanese" | b"hiragana" => Some(Method::Kana),
            b"gujarati" => Some(Method::Gujarati),
            b"bengali" | b"bangla" => Some(Method::Bengali),
            b"gurmukhi" | b"punjabi" => Some(Method::Gurmukhi),
            b"tamil" => Some(Method::Tamil),
            b"telugu" => Some(Method::Telugu),
            b"kannada" => Some(Method::Kannada),
            b"malayalam" => Some(Method::Malayalam),
            b"oriya" | b"odia" => Some(Method::Oriya),
            _ => None,
        }
    }
}

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Not the method's: the window gets the key as usual.
    Pass,
    /// Taken; the composition or the page changed - shown again.
    Shown,
    /// Taken: `Ime::committed` is to be sent to the window. Whether
    /// letters are still being composed after it.
    Commit { composing: bool },
    /// Taken: the composition was given up (Escape, or its last letter
    /// taken back) - nothing to show any more.
    Closed,
    /// A key that is no text (an arrow, Home, End, Tab, a function key;
    /// Escape in Hangul) while composing: the composition committed
    /// (`Ime::committed`), and then the key passed to the window as it
    /// came - held, it would surprise the typist and lose the cursor's
    /// move; passed alone, the text would land where the cursor went.
    CommitAndPass,
}

/// The key a window's key event is (its bytes, as the display sends
/// them - `crate::terminal_bytes`'s), for an input method: Enter,
/// Backspace, Escape, Tab, a character (of any layout: ü is text), the
/// keys that move by their VT100 sequences, and anything else - another
/// sequence, a control byte - a key that is no text, `Key::Unknown` with
/// the first byte after any ESC (a control byte as itself: Ctrl+K is
/// `Unknown(0x0b)`). None for no bytes. (ime-3's bug 2 was the `ime`
/// program knowing only the first four, so a moving key passed while
/// letters were composed; here, out of the program, it is host-tested.)
pub fn key_of(bytes: &[u8]) -> Option<Key> {
    Some(match bytes {
        [] => return None,
        [b'\n' | b'\r'] => Key::Enter,
        [0x08 | 0x7f] => Key::Backspace,
        [0x1b] => Key::Escape,
        [b'\t'] => Key::Tab,
        [0x1b, b'[' | b'O', b'A'] => Key::Up,
        [0x1b, b'[' | b'O', b'B'] => Key::Down,
        [0x1b, b'[' | b'O', b'C'] => Key::Right,
        [0x1b, b'[' | b'O', b'D'] => Key::Left,
        [0x1b, b'[' | b'O', b'H'] | [0x1b, b'[', b'1' | b'7', b'~'] => Key::Home,
        [0x1b, b'[' | b'O', b'F'] | [0x1b, b'[', b'4' | b'8', b'~'] => Key::End,
        [0x1b, b'[', b'2', b'~'] => Key::Insert,
        [0x1b, b'[', b'3', b'~'] => Key::Delete,
        [0x1b, b'[', b'5', b'~'] => Key::PageUp,
        [0x1b, b'[', b'6', b'~'] => Key::PageDown,
        // F1-F12, as `terminal_bytes` sends them (`FUNCTION_KEYS`).
        [0x1b, b'[', _, _, b'~'] => match crate::FUNCTION_KEYS.iter().position(|keys| *keys == bytes) {
            Some(n) => Key::Function(n as u8 + 1),
            None => Key::Unknown(b'['),
        },
        [c] if c.is_ascii_control() => Key::Unknown(*c),
        [0x1b, next, ..] => Key::Unknown(*next),
        _ => match core::str::from_utf8(bytes).ok().map(|text| (text.chars().next(), text.chars().count())) {
            Some((Some(c), 1)) if !c.is_control() => Key::Char(c),
            _ => Key::Unknown(bytes[0]),
        },
    })
}

/// A key that is no text: one that moves, or does, in the window.
/// Modifiers alone (Shift, Control...) are not: they change keys to come.
pub fn is_command(key: Key) -> bool {
    matches!(
        key,
        Key::Tab | Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End | Key::PageUp | Key::PageDown | Key::Insert | Key::Delete | Key::Function(_) | Key::Unknown(_)
    )
}

/// One candidate: its text, and how many of the letters it stands for.
/// The text is held, not borrowed (k234-k232-rest-1): a phrase of a
/// sentence cut into words is several dictionary words and kana put
/// together, which no table holds whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    bytes: [u8; COMMIT_MAX],
    length: u8,
    pub letters: usize,
}

impl Candidate {
    pub const EMPTY: Candidate = Candidate { bytes: [0; COMMIT_MAX], length: 0, letters: 0 };

    /// `text` (cut at the last whole character that fits COMMIT_MAX),
    /// standing for the first `letters` letters.
    pub fn new(text: &str, letters: usize) -> Candidate {
        let mut length = text.len().min(COMMIT_MAX);
        while !text.is_char_boundary(length) {
            length -= 1;
        }
        let mut bytes = [0; COMMIT_MAX];
        bytes[..length].copy_from_slice(&text.as_bytes()[..length]);
        Candidate { bytes, length: length as u8, letters }
    }

    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..usize::from(self.length)]).unwrap_or("")
    }
}

/// An input method, on.
pub struct Ime {
    method: Method,
    letters: [u8; LETTERS_MAX],
    count: usize,
    page: usize,
    committed: [u8; COMMIT_MAX],
    committed_len: usize,
    /// Devanagari and Gujarati: the composition transliterated, kept up
    /// to date.
    preview: [u8; COMMIT_MAX],
    preview_len: usize,
    /// The big dictionary (K234, k234-2), once `ime` has read it from
    /// the disk: more characters for pinyin, single kanji for kana,
    /// hanja for Hangul. Without it, the built-in tables as before.
    dictionary: Option<&'static imedict::Dictionary<'static>>,
    /// Hangul: F9 asked for the composed syllable's hanja (k234-2).
    hanja: bool,
    /// The kana method's word dictionary (k234-k232-rest-1), once `ime`
    /// has read it: the composition cut into phrases, each converted
    /// with candidates (`Cut`). Without it, a word at a time as before.
    words: Option<&'static imedict::words::Words<'static>>,
}

/// The kana composition cut into words and phrases (k234-k232-rest-1):
/// the hiragana of the letters that make whole kana (`reading`), where
/// each kana ends - in letters and in the reading's bytes (`stops`) -
/// and the cheapest row of words over it (`imedict::words`), grouped
/// into phrases.
struct Cut {
    reading: alloc::string::String,
    stops: alloc::vec::Vec<(usize, usize)>,
    pieces: alloc::vec::Vec<imedict::words::Piece<'static>>,
    phrases: alloc::vec::Vec<core::ops::Range<usize>>,
}

impl Cut {
    /// How many letters spell the reading up to byte `end` (a stop).
    fn letters_at(&self, end: usize) -> usize {
        self.stops.iter().find(|&&(_, byte)| byte == end).map_or(0, |&(letters, _)| letters)
    }

    /// The pieces `range` written: each word's surface, a kana no word
    /// covers as typed.
    fn text(&self, range: core::ops::Range<usize>) -> alloc::string::String {
        self.pieces[range].iter().map(|p| p.word.map_or(&self.reading[p.start..p.end], |w| w.surface)).collect()
    }

    /// How many letters the converted reading takes.
    fn letters(&self) -> usize {
        self.stops.last().map_or(0, |&(letters, _)| letters)
    }
}

/// Hiragana as katakana (a phrase's katakana candidate).
fn katakana(hiragana: &str) -> alloc::string::String {
    hiragana.chars().map(|c| if ('\u{3041}'..='\u{3096}').contains(&c) { char::from_u32(c as u32 + 0x60).unwrap_or(c) } else { c }).collect()
}

/// The key that asks for the hanja of the syllable being composed
/// (k234-2). F9: plain F9 reaches no one else (the display takes Alt+F9,
/// F8 is NEXT_METHOD, F7 kana's katakana).
pub const HANJA: Key = Key::Function(9);

impl Ime {
    pub fn new(method: Method) -> Ime {
        Ime { method, letters: [0; LETTERS_MAX], count: 0, page: 0, committed: [0; COMMIT_MAX], committed_len: 0, preview: [0; COMMIT_MAX], preview_len: 0, dictionary: None, hanja: false, words: None }
    }

    /// The kana method's word dictionary, read by `ime` from the disk
    /// when first needed (k234-k232-rest-1).
    pub fn set_words(&mut self, words: &'static imedict::words::Words<'static>) {
        self.words = Some(words);
    }

    /// Whether the word dictionary has been given.
    pub fn has_words(&self) -> bool {
        self.words.is_some()
    }

    /// Kana with the word dictionary: the composition cut into words
    /// (`Cut`), or None - no dictionary, another method, or not one whole
    /// kana composed yet.
    fn cut(&self) -> Option<Cut> {
        let words = self.words.filter(|_| self.method == Method::Kana)?;
        let letters = self.composition();
        let mut whole = [0u8; COMMIT_MAX];
        let whole_length = crate::kana::kana(letters, true, false, &mut whole);
        // The stops: where the kana of the first p letters is the whole's
        // beginning and has no Latin letter left ("kan|a" is not one:
        // かん is not かな's beginning; "kit|te" leaves a t).
        let mut stops = alloc::vec![(0usize, 0usize)];
        for part in 1..=self.count {
            let mut first = [0u8; COMMIT_MAX];
            let first_length = crate::kana::kana(&letters[..part], true, false, &mut first);
            let clean = first_length <= whole_length && whole[..first_length] == first[..first_length] && !first[..first_length].iter().any(u8::is_ascii_alphabetic);
            let rest_whole = if part == self.count {
                first_length == whole_length
            } else {
                let mut rest = [0u8; COMMIT_MAX];
                let rest_length = crate::kana::kana(&letters[part..], true, false, &mut rest);
                first_length + rest_length == whole_length && whole[first_length..whole_length] == rest[..rest_length]
            };
            if clean && rest_whole && first_length > stops.last().map_or(0, |s| s.1) {
                stops.push((part, first_length));
            }
        }
        let end = stops.last()?.1;
        if end == 0 {
            return None;
        }
        let reading = alloc::string::String::from(core::str::from_utf8(&whole[..end]).ok()?);
        let bytes: alloc::vec::Vec<usize> = stops.iter().map(|s| s.1).collect();
        // ime-6's everyday words preferred: にほん is 日本.
        let everyday = |reading: &str, surface: &str| {
            let mut found = [""; PAGE];
            let n = crate::kanji::words(reading, &mut found);
            found[..n].contains(&surface)
        };
        let pieces = words.cut_preferring(&reading, &bytes, &everyday);
        let phrases = imedict::words::phrases(&pieces);
        Some(Cut { reading, stops, pieces, phrases })
    }

    /// Kana with the word dictionary: the whole composition converted,
    /// its phrases' best words then the kana of letters not yet whole
    /// kana; and the first phrase's length in bytes (for the window to
    /// mark it). None without the dictionary or with nothing to convert.
    pub fn conversion(&self) -> Option<(alloc::string::String, usize)> {
        let cut = self.cut()?;
        let first = cut.phrases.first()?.clone();
        let mut text = cut.text(first.clone());
        let first_length = text.len();
        text.push_str(&cut.text(first.end..cut.pieces.len()));
        let mut rest = [0u8; COMMIT_MAX];
        let n = crate::kana::kana(&self.composition()[cut.letters()..], true, false, &mut rest);
        text.push_str(core::str::from_utf8(&rest[..n]).unwrap_or(""));
        Some((text, first_length))
    }

    /// The candidates of the first phrase of a cut: its best words, then
    /// the head word's other spellings (the dictionary's, ime-6's and
    /// Unihan's single kanji) with the same words after it, then the
    /// phrase in hiragana and in katakana - each standing for the
    /// phrase's letters.
    fn phrase_candidates(&self, cut: &Cut, out: &mut [Candidate; CANDIDATES_MAX]) -> usize {
        let Some(phrase) = cut.phrases.first().cloned() else { return 0 };
        let letters = cut.letters_at(cut.pieces[phrase.end - 1].end);
        let head = cut.pieces[phrase.start];
        let head_reading = &cut.reading[head.start..head.end];
        let tail = cut.text(phrase.start + 1..phrase.end);
        let mut n = 0;
        let mut push = |text: &str| {
            let candidate = Candidate::new(text, letters);
            if n < CANDIDATES_MAX && !out[..n].contains(&candidate) {
                out[n] = candidate;
                n += 1;
            }
        };
        let mut with_tail = |head: &str| {
            let mut text = alloc::string::String::from(head);
            text.push_str(&tail);
            push(&text);
        };
        with_tail(&cut.text(phrase.start..phrase.start + 1));
        for word in self.words.into_iter().flat_map(|w| w.get(head_reading)) {
            with_tail(word.surface);
        }
        let mut kanji_words = [""; PAGE];
        let found = crate::kanji::words(head_reading, &mut kanji_words);
        for word in &kanji_words[..found] {
            with_tail(word);
        }
        let single = self.dictionary.and_then(|d| d.section(imedict::KANA)).and_then(|s| s.get(head_reading)).unwrap_or("");
        for (at, c) in single.char_indices() {
            with_tail(&single[at..at + c.len_utf8()]);
        }
        let kana = &cut.reading[head.start..cut.pieces[phrase.end - 1].end];
        push(kana);
        push(&katakana(kana));
        n
    }

    /// The big dictionary, read by `ime` from the disk when first
    /// needed (k234-2).
    pub fn set_dictionary(&mut self, dictionary: &'static imedict::Dictionary<'static>) {
        self.dictionary = Some(dictionary);
    }

    /// Whether the dictionary has been given.
    pub fn has_dictionary(&self) -> bool {
        self.dictionary.is_some()
    }

    /// Hangul: whether the hanja of the syllable are being offered.
    pub fn hanja(&self) -> bool {
        self.hanja
    }

    /// Hangul: whether F9 would offer hanja for the syllable composed.
    pub fn hanja_known(&self) -> bool {
        self.method == Method::Hangul && self.count > 0 && !self.hanja_of().is_empty()
    }

    pub fn method(&self) -> Method {
        self.method
    }

    /// The letters being composed (ASCII).
    pub fn composition(&self) -> &str {
        core::str::from_utf8(&self.letters[..self.count]).unwrap_or("")
    }

    pub fn composing(&self) -> bool {
        self.count > 0
    }

    /// Devanagari, Gujarati and Hangul: what the composition stands for (empty for
    /// pinyin, whose candidates are `shown`).
    pub fn preview(&self) -> &str {
        core::str::from_utf8(&self.preview[..self.preview_len]).unwrap_or("")
    }

    /// What the last `Commit` sends, as UTF-8.
    pub fn committed(&self) -> &[u8] {
        &self.committed[..self.committed_len]
    }

    /// The page of candidates shown (0 first).
    pub fn page(&self) -> usize {
        self.page
    }

    /// Every candidate of the composition: the phrases that are all its
    /// letters first, then the characters of the longest syllable it
    /// starts with. How many were written to `out`.
    pub fn candidates(&self, out: &mut [Candidate; CANDIDATES_MAX]) -> usize {
        match self.method {
            Method::Pinyin => {}
            // Kana (ime-6): the kanji of a word read as the whole
            // composition, standing for all its letters; then (k234-2)
            // the dictionary's single kanji of that reading.
            // When the whole reading has none (k234-ime-2), the same for
            // the longest first part of the composition that has any,
            // standing for that part's letters only: "watashiha" offers 私, and 1 commits it and
            // keeps "ha" composed (は). So a phrase is converted a word
            // at a time, left to right, as pinyin's syllables are - the
            // first step of phrase conversion, without a segmenter.
            Method::Kana => {
                // With the word dictionary (k234-k232-rest-1): the
                // composition cut into phrases, and the first phrase's
                // candidates - 1 commits it, the rest stays composed and
                // is cut again.
                if let Some(cut) = self.cut() {
                    let n = self.phrase_candidates(&cut, out);
                    if n > 0 {
                        return n;
                    }
                }
                let letters = self.composition();
                let n = self.kana_words(letters, self.count, out, 0);
                if n > 0 {
                    return n;
                }
                let mut whole = [0u8; COMMIT_MAX];
                let whole_length = crate::kana::kana(letters, true, false, &mut whole);
                for part in (1..self.count).rev() {
                    // Only where a kana ends: "kan|a" is かん and あ, not
                    // かな's first part; "kit|te" leaves a Latin t.
                    let (mut first, mut rest) = ([0u8; COMMIT_MAX], [0u8; COMMIT_MAX]);
                    let first_length = crate::kana::kana(&letters[..part], true, false, &mut first);
                    let rest_length = crate::kana::kana(&letters[part..], true, false, &mut rest);
                    let joined = first_length + rest_length == whole_length && whole[..first_length] == first[..first_length] && whole[first_length..whole_length] == rest[..rest_length];
                    if !joined || first[..first_length].iter().any(u8::is_ascii_alphabetic) {
                        continue;
                    }
                    let more = self.kana_words(&letters[..part], part, out, n);
                    if more > n {
                        return more;
                    }
                }
                return n;
            }
            // Hangul (k234-2): after F9, the syllable's hanja.
            Method::Hangul if self.hanja => return add_characters(out, 0, self.hanja_of(), self.count),
            // Devanagari and Hangul have none: what the letters stand
            // for is their preview. (Before ime-6 they were looked up as
            // pinyin, and "nam" in Devanagari showed 1.那 2.拿 3.哪 - bug 1.)
            Method::Hangul
            | Method::Devanagari
            | Method::Gujarati
            | Method::Bengali
            | Method::Gurmukhi
            | Method::Tamil
            | Method::Telugu
            | Method::Kannada
            | Method::Malayalam
            | Method::Oriya => return 0,
        }
        let letters = self.composition();
        let mut n = 0;
        let mut push = |c: Candidate| {
            if n < CANDIDATES_MAX && !out[..n].contains(&c) {
                out[n] = c;
                n += 1;
            }
        };
        for &(spelled, phrase) in PHRASES {
            if spelled == letters {
                push(Candidate::new(phrase, letters.len()));
            }
        }
        if let Some(&(syllable, chars)) = SYLLABLES.iter().filter(|(s, _)| letters.starts_with(s)).max_by_key(|(s, _)| s.len()) {
            for (at, c) in chars.char_indices() {
                push(Candidate::new(&chars[at..at + c.len_utf8()], syllable.len()));
            }
        }
        // The dictionary's characters (k234-2): of the longest syllable
        // it knows the letters begin with, commonest first - after the
        // built-in ones, which are the commonest already.
        let more = self.dictionary.and_then(|d| d.section(imedict::PINYIN)).and_then(|s| s.longest_prefix(letters));
        if let Some((length, chars)) = more {
            for (at, c) in chars.char_indices() {
                push(Candidate::new(&chars[at..at + c.len_utf8()], length));
            }
        }
        n
    }

    /// Kana (ime-6, k234-2): the words, then the dictionary's single
    /// kanji, read as `romaji` (finished: a last n is ん), each standing
    /// for `letters` letters, added after `out`'s first `n`; how many
    /// there are then.
    fn kana_words(&self, romaji: &str, letters: usize, out: &mut [Candidate; CANDIDATES_MAX], n: usize) -> usize {
        let mut reading = [0u8; COMMIT_MAX];
        let length = crate::kana::kana(romaji, true, false, &mut reading);
        let reading = core::str::from_utf8(&reading[..length]).unwrap_or("");
        let mut words = [""; PAGE];
        let found = crate::kanji::words(reading, &mut words);
        let mut n = n;
        for word in &words[..found] {
            let candidate = Candidate::new(word, letters);
            if n < CANDIDATES_MAX && !out[..n].contains(&candidate) {
                out[n] = candidate;
                n += 1;
            }
        }
        let kanji = self.dictionary.and_then(|d| d.section(imedict::KANA)).and_then(|s| s.get(reading)).unwrap_or("");
        add_characters(out, n, kanji, letters)
    }

    /// The candidates of the page shown.
    pub fn shown<'a>(&self, out: &'a mut [Candidate; CANDIDATES_MAX]) -> &'a [Candidate] {
        let n = self.candidates(out);
        let start = (self.page * PAGE).min(n);
        &out[start..(start + PAGE).min(n)]
    }

    /// One key, while the method is on.
    pub fn key(&mut self, key: Key) -> Outcome {
        if self.method.is_indic() {
            let outcome = self.indic_key(key);
            let letters = self.letters;
            let composed = core::str::from_utf8(&letters[..self.count]).unwrap_or("");
            self.preview_len = indic(self.method, composed, &mut self.preview);
            return outcome;
        }
        if self.method == Method::Kana {
            let outcome = self.kana_key(key);
            let letters = self.letters;
            let romaji = core::str::from_utf8(&letters[..self.count]).unwrap_or("");
            self.preview_len = crate::kana::kana(romaji, false, false, &mut self.preview);
            return outcome;
        }
        if self.method == Method::Hangul {
            let outcome = self.hangul_key(key);
            let letters = self.letters;
            self.preview_len = crate::hangul::hangul(&letters[..self.count], &mut self.preview);
            return outcome;
        }
        match key {
            Key::Char(c) if c.is_ascii_lowercase() => {
                if self.count == LETTERS_MAX {
                    return Outcome::Shown;
                }
                self.letters[self.count] = c as u8;
                self.count += 1;
                self.page = 0;
                Outcome::Shown
            }
            _ if self.count == 0 => Outcome::Pass,
            Key::Char(' ') => self.choose(0),
            Key::Char(d @ '1'..='9') => self.choose(self.page * PAGE + (d as usize - '1' as usize)),
            Key::Char('=') => {
                let mut all = [EMPTY; CANDIDATES_MAX];
                if (self.page + 1) * PAGE < self.candidates(&mut all) {
                    self.page += 1;
                }
                Outcome::Shown
            }
            Key::Char('-') => {
                self.page = self.page.saturating_sub(1);
                Outcome::Shown
            }
            Key::Enter => {
                let (letters, count) = (self.letters, self.count);
                self.commit(&letters[..count], count)
            }
            Key::Backspace => {
                self.count -= 1;
                self.page = 0;
                if self.count == 0 {
                    Outcome::Closed
                } else {
                    Outcome::Shown
                }
            }
            Key::Escape => {
                self.count = 0;
                self.page = 0;
                Outcome::Closed
            }
            // A key that is no text: the letters as they are, then it
            // (as every method does, `Outcome::CommitAndPass`).
            key if is_command(key) => {
                let (letters, count) = (self.letters, self.count);
                self.commit(&letters[..count], count);
                Outcome::CommitAndPass
            }
            // Any other character is held back while composing: a key
            // that went to the window now would land before the text.
            _ => Outcome::Shown,
        }
    }

    /// Devanagari's and Gujarati's keys.
    fn indic_key(&mut self, key: Key) -> Outcome {
        match key {
            Key::Char(c) if c.is_ascii_alphabetic() => {
                if self.count < LETTERS_MAX {
                    self.letters[self.count] = c as u8;
                    self.count += 1;
                }
                Outcome::Shown
            }
            _ if self.count == 0 => Outcome::Pass,
            Key::Char(' ') => self.commit_indic(" "),
            // Hindi's sentences end in a danda (।); Gujarati's today in
            // a full stop.
            // Bengali and Punjabi too end theirs in the danda (U+0964 is
            // every Indic script's); the Dravidian scripts, as Gujarati.
            // Oriya's too end in the danda (k234-k232-rest-1).
            Key::Char('.') if matches!(self.method, Method::Devanagari | Method::Bengali | Method::Gurmukhi | Method::Oriya) => self.commit_indic("\u{0964}"),
            Key::Char('.') => self.commit_indic("."),
            Key::Enter => {
                let (letters, count) = (self.letters, self.count);
                self.commit(&letters[..count], count)
            }
            Key::Backspace => {
                self.count -= 1;
                if self.count == 0 {
                    Outcome::Closed
                } else {
                    Outcome::Shown
                }
            }
            Key::Escape => {
                self.count = 0;
                Outcome::Closed
            }
            // A key that is no text: the Devanagari (or Gujarati), then it.
            key if is_command(key) => {
                self.commit_indic("");
                Outcome::CommitAndPass
            }
            _ => Outcome::Shown,
        }
    }

    fn hangul_key(&mut self, key: Key) -> Outcome {
        // The hanja offered (k234-2): a digit chooses, the pages turn,
        // Escape goes back to the syllable; any other key leaves them
        // and is taken as ever.
        if self.hanja {
            match key {
                Key::Char(d @ '1'..='9') => {
                    let n = self.page * PAGE + (d as usize - '1' as usize);
                    return if n < self.candidate_count() { self.choose(n) } else { Outcome::Shown };
                }
                Key::PageDown | Key::PageUp => return self.turn_page(key == Key::PageDown),
                Key::Escape | HANJA => {
                    self.hanja = false;
                    self.page = 0;
                    return Outcome::Shown;
                }
                _ => {
                    self.hanja = false;
                    self.page = 0;
                }
            }
        }
        match key {
            // F9 with a syllable composed and hanja known for it. (With
            // none, F9 is a key that is no text, as before.)
            HANJA if self.count > 0 && !self.hanja_of().is_empty() => {
                self.hanja = true;
                self.page = 0;
                Outcome::Shown
            }
            Key::Char(c) if c.is_ascii_alphabetic() => {
                if self.count == LETTERS_MAX {
                    return Outcome::Shown;
                }
                self.letters[self.count] = c as u8;
                self.count += 1;
                // The syllables before the last are finished: committed
                // now, their keys taken; the last stays composed.
                let mut all = [crate::hangul::Syllable::new(0); crate::hangul::SYLLABLES_MAX];
                let n = crate::hangul::syllables(&self.letters[..self.count], &mut all);
                match n.checked_sub(1).map(|last| all[last].start) {
                    Some(start) if start > 0 => {
                        let mut text = [0u8; COMMIT_MAX];
                        let length = crate::hangul::hangul(&self.letters[..start], &mut text);
                        self.commit(&text[..length], start)
                    }
                    _ => Outcome::Shown,
                }
            }
            _ if self.count == 0 => Outcome::Pass,
            Key::Char(' ') => self.commit_hangul(" "),
            Key::Enter => self.commit_hangul(""),
            Key::Backspace => {
                self.count -= 1;
                if self.count == 0 {
                    Outcome::Closed
                } else {
                    Outcome::Shown
                }
            }
            // Escape, and any key that is no text: the syllable, then the
            // key - as Korean input methods do (Escape in an editor such
            // as vi must leave its insert mode with the syllable typed).
            key if key == Key::Escape || is_command(key) => {
                self.commit_hangul("");
                Outcome::CommitAndPass
            }
            // A digit or a sign: the syllable, then it - as typed.
            Key::Char(c) if !c.is_control() => {
                let mut sign = [0u8; 4];
                self.commit_hangul(c.encode_utf8(&mut sign))
            }
            _ => Outcome::Shown,
        }
    }

    fn kana_key(&mut self, key: Key) -> Outcome {
        // Japanese punctuation, typed or after the kana: 。、「」.
        let sign = |c: char| match c {
            '.' => Some("。"),
            ',' => Some("、"),
            '[' => Some("「"),
            ']' => Some("」"),
            _ => None,
        };
        match key {
            Key::Char(c) if c.is_ascii_alphabetic() || c == '-' => {
                // Full: the kana already finished are committed - up to
                // the last vowel or ー, after which a kana is whole - and
                // the rest kept, so a long sentence loses no letter (a
                // Japanese sentence has no spaces to commit at).
                let mut outcome = Outcome::Shown;
                // With the word dictionary (k234-k232-rest-1): the first
                // phrase's best words committed, when there is more than
                // one phrase - a sentence typed on is converted a phrase
                // at a time, as it goes.
                let first_phrase = if self.count == LETTERS_MAX {
                    self.cut().filter(|cut| cut.phrases.len() > 1).map(|cut| {
                        let phrase = cut.phrases[0].clone();
                        (cut.text(phrase.clone()), cut.letters_at(cut.pieces[phrase.end - 1].end))
                    })
                } else {
                    None
                };
                if let Some((text, letters)) = first_phrase {
                    outcome = self.commit(text.as_bytes(), letters);
                } else if self.count == LETTERS_MAX {
                    let letters = self.letters;
                    let whole = letters[..self.count].iter().rposition(|l| b"aiueoAIUEO-".contains(l)).map_or(self.count, |at| at + 1);
                    let mut text = [0u8; COMMIT_MAX];
                    let n = crate::kana::kana(core::str::from_utf8(&letters[..whole]).unwrap_or(""), true, false, &mut text);
                    outcome = self.commit(&text[..n], whole);
                }
                self.letters[self.count] = c as u8;
                self.count += 1;
                self.page = 0;
                match outcome {
                    Outcome::Commit { .. } => Outcome::Commit { composing: true },
                    other => other,
                }
            }
            Key::Char(c) if self.count == 0 => match sign(c) {
                Some(sign) => self.commit(sign.as_bytes(), 0),
                None => Outcome::Pass,
            },
            _ if self.count == 0 => Outcome::Pass,
            // Space: with the word dictionary (k234-k232-rest-1), the
            // whole composition converted, phrase by phrase - the best
            // words, the kana of letters not yet whole; without it, the
            // kana.
            Key::Char(' ') => match self.conversion() {
                Some((text, _)) => {
                    let count = self.count;
                    self.commit(text.as_bytes(), count)
                }
                None => self.commit_kana(false, ""),
            },
            // Enter: the kana as typed.
            Key::Enter => self.commit_kana(false, ""),
            // Ctrl+K or F7 (Windows' IME key for it): the composition in
            // katakana. Only while composing - with nothing typed both
            // passed above, so Ctrl+K still reaches the shell (kill to the
            // end of the line) and F7 the window.
            Key::Unknown(0x0b) | Key::Function(7) => self.commit_kana(true, ""),
            Key::Backspace => {
                self.count -= 1;
                if self.count == 0 {
                    Outcome::Closed
                } else {
                    Outcome::Shown
                }
            }
            // Escape gives it up, as Japanese input methods do.
            Key::Escape => {
                self.count = 0;
                Outcome::Closed
            }
            // More kanji than a page (k234-2): PageDown and PageUp turn
            // them - only when there is a page to turn to, else they are
            // keys that are no text, as before.
            Key::PageDown if (self.page + 1) * PAGE < self.candidate_count() => self.turn_page(true),
            Key::PageUp if self.page > 0 => self.turn_page(false),
            key if is_command(key) => {
                self.commit_kana(false, "");
                Outcome::CommitAndPass
            }
            // A digit of a kanji candidate shown (ime-6): that word.
            Key::Char(d @ '1'..='9') if self.page * PAGE + (d as usize - '1' as usize) < self.candidate_count() => self.choose(self.page * PAGE + (d as usize - '1' as usize)),
            // A digit or a sign: the kana, then it (Japanese punctuation
            // for . , [ ]).
            Key::Char(c) if !c.is_control() => {
                let mut own = [0u8; 4];
                let after = sign(c).unwrap_or(c.encode_utf8(&mut own));
                self.commit_kana(false, after)
            }
            _ => Outcome::Shown,
        }
    }

    /// The composition in kana (katakana if asked), finished - a last n
    /// is ん - then `after`.
    fn commit_kana(&mut self, katakana: bool, after: &str) -> Outcome {
        let mut text = [0u8; COMMIT_MAX];
        let n = crate::kana::kana(self.composition(), true, katakana, &mut text);
        let m = after.len().min(COMMIT_MAX - n);
        text[n..n + m].copy_from_slice(&after.as_bytes()[..m]);
        let count = self.count;
        self.commit(&text[..n + m], count)
    }

    /// The composition in Hangul, then `after`.
    fn commit_hangul(&mut self, after: &str) -> Outcome {
        let mut text = [0u8; COMMIT_MAX];
        let n = crate::hangul::hangul(&self.letters[..self.count], &mut text);
        let m = after.len().min(COMMIT_MAX - n);
        text[n..n + m].copy_from_slice(&after.as_bytes()[..m]);
        let count = self.count;
        self.commit(&text[..n + m], count)
    }

    /// The whole composition in its script, then `after`.
    fn commit_indic(&mut self, after: &str) -> Outcome {
        let mut text = [0u8; COMMIT_MAX];
        let n = indic(self.method, self.composition(), &mut text);
        let m = after.len().min(COMMIT_MAX - n);
        text[n..n + m].copy_from_slice(&after.as_bytes()[..m]);
        let count = self.count;
        self.commit(&text[..n + m], count)
    }

    /// Candidate `n` (of all) committed: none there, nothing happens -
    /// but space with no candidates commits the letters.
    fn candidate_count(&self) -> usize {
        let mut all = [EMPTY; CANDIDATES_MAX];
        self.candidates(&mut all)
    }

    fn choose(&mut self, n: usize) -> Outcome {
        let mut all = [EMPTY; CANDIDATES_MAX];
        let count = self.candidates(&mut all);
        match all[..count].get(n) {
            Some(c) => self.commit(c.text().as_bytes(), c.letters),
            None if n == 0 => {
                let (letters, count) = (self.letters, self.count);
                self.commit(&letters[..count], count)
            }
            None => Outcome::Shown,
        }
    }

    /// The hanja of the syllable being composed, if the dictionary has any.
    fn hanja_of(&self) -> &'static str {
        self.dictionary.and_then(|d| d.section(imedict::HANGUL)).and_then(|s| s.get(self.preview())).unwrap_or("")
    }

    /// The next or the previous page of candidates, if there is one.
    fn turn_page(&mut self, forward: bool) -> Outcome {
        if forward {
            if (self.page + 1) * PAGE < self.candidate_count() {
                self.page += 1;
            }
        } else {
            self.page = self.page.saturating_sub(1);
        }
        Outcome::Shown
    }

    /// `text` committed, standing for the first `letters` letters: those
    /// taken, the rest left to compose.
    fn commit(&mut self, text: &[u8], letters: usize) -> Outcome {
        self.hanja = false;
        let length = text.len().min(COMMIT_MAX);
        self.committed[..length].copy_from_slice(&text[..length]);
        self.committed_len = length;
        self.letters.copy_within(letters..self.count, 0);
        self.count -= letters;
        self.page = 0;
        Outcome::Commit { composing: self.count > 0 }
    }

    /// Turns to another method (ime-5). Letters being composed are not
    /// lost: they are committed first, as a key that is no text commits
    /// them - pinyin's letters as they are, the others' text - and the
    /// new method starts with nothing composed. `Commit` if something
    /// was committed (`committed` to be sent), else `Shown`.
    pub fn switch(&mut self, to: Method) -> Outcome {
        let mut committed = false;
        if self.composing() {
            // Key::Unknown(0) is no text in every method: CommitAndPass,
            // with the key itself not passed on here.
            committed = self.key(Key::Unknown(0)) == Outcome::CommitAndPass && !self.committed().is_empty();
        }
        if !committed {
            self.committed_len = 0;
        }
        self.method = to;
        self.count = 0;
        self.page = 0;
        self.preview_len = 0;
        self.hanja = false;
        if committed {
            Outcome::Commit { composing: false }
        } else {
            Outcome::Shown
        }
    }
}

/// The key that turns a running `ime` holding more than one method to
/// the next (ime-5). F8: no window of TheTaaJ's uses it (Alt+F8, the
/// window manager's resize, is another key), and F7 is kana's
/// katakana. Taken only when there is a next method to turn to: with
/// one, F8 reaches the window as before.
pub const NEXT_METHOD: Key = Key::Function(8);

/// The most methods one `ime` holds: every one there is.
pub const METHODS_MAX: usize = 12;

/// The methods a running `ime` holds, in the order F8 turns through
/// them, and the one in use (ime-5). `ime hangul kana &`: Korean first,
/// F8 for Japanese, F8 again for Korean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Methods {
    list: [Method; METHODS_MAX],
    count: usize,
    at: usize,
}

impl Methods {
    /// From the names given (`Method::from_name`'s): none is pinyin, as
    /// `ime` alone always was; a method named twice is held once. Err
    /// with the first name that is no method.
    pub fn from_names<'a, I: IntoIterator<Item = &'a [u8]>>(names: I) -> Result<Methods, &'a [u8]> {
        let mut methods = Methods { list: [Method::Pinyin; METHODS_MAX], count: 0, at: 0 };
        for name in names {
            let method = Method::from_name(name).ok_or(name)?;
            if !methods.all().contains(&method) && methods.count < METHODS_MAX {
                methods.list[methods.count] = method;
                methods.count += 1;
            }
        }
        if methods.count == 0 {
            methods.count = 1;
        }
        Ok(methods)
    }

    /// The method in use.
    pub fn current(&self) -> Method {
        self.list[self.at]
    }

    pub fn all(&self) -> &[Method] {
        &self.list[..self.count]
    }

    /// Whether F8 has another method to turn to.
    pub fn several(&self) -> bool {
        self.count > 1
    }

    /// Turns to the next method, after the last the first; the method
    /// now in use.
    pub fn next(&mut self) -> Method {
        self.at = (self.at + 1) % self.count;
        self.current()
    }
}

const EMPTY: Candidate = Candidate::EMPTY;

/// `characters`' characters added to `out` after its first `n`, each
/// standing for `letters` letters, none twice: how many there are then.
fn add_characters(out: &mut [Candidate; CANDIDATES_MAX], mut n: usize, characters: &'static str, letters: usize) -> usize {
    for (at, c) in characters.char_indices() {
        let candidate = Candidate::new(&characters[at..at + c.len_utf8()], letters);
        if n < CANDIDATES_MAX && !out[..n].contains(&candidate) {
            out[n] = candidate;
            n += 1;
        }
    }
    n
}

/// What a run of Latin letters is in Devanagari, by ITRANS's spelling
/// (ime-2), written to `out` as UTF-8; how many bytes. The longest
/// spelling at each place wins ("kh" before "k", "aa" before "a").
pub fn devanagari(latin: &str, out: &mut [u8]) -> usize {
    transliterate(Script::Devanagari, latin, out)
}

/// The same in Gujarati (k234-scripts-1): Devanagari's rules, each
/// letter 0x180 further on - Unicode laid the Gujarati block out as
/// ISCII's, Devanagari's order (क U+0915 is ક U+0A95, the virama U+094D
/// ્ U+0ACD, the nukta U+093C ઼ U+0ABC). A host test checks that every
/// letter the rules make has a Gujarati one there.
pub fn gujarati(latin: &str, out: &mut [u8]) -> usize {
    transliterate(Script::Gujarati, latin, out)
}

/// The Indic scripts the ITRANS rules write (k234-ime-2: all but
/// Devanagari and Gujarati are new). Unicode laid each one's block out
/// in ISCII's order, Devanagari's, so a letter is Devanagari's moved a
/// fixed distance (`offset`) - except where a script has no such letter
/// or writes the sound otherwise, which `instead` says; and some have
/// spellings and rules of their own (`own`, `dravidian`, and Tamil's,
/// Bengali's and Gurmukhi's in `transliterate`). Oriya (k234-k232-rest-1)
/// writes v ବ and w ୱ: Odia reads Sanskrit's va as ba and writes it ବ
/// (ବିଦ୍ୟା "vidyA"), and keeps ୱ for the w of other languages' words
/// (ୱେବ "web"); ଵ (U+0B35), Devanagari's va moved, is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    Devanagari,
    Gujarati,
    Bengali,
    Gurmukhi,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    Oriya,
}

impl Script {
    /// The block's distance from Devanagari's (U+0900).
    pub fn offset(self) -> u32 {
        match self {
            Script::Devanagari => 0,
            Script::Bengali => 0x0980 - 0x0900,
            Script::Gurmukhi => 0x0A00 - 0x0900,
            Script::Gujarati => 0x0A80 - 0x0900,
            Script::Tamil => 0x0B80 - 0x0900,
            Script::Telugu => 0x0C00 - 0x0900,
            Script::Kannada => 0x0C80 - 0x0900,
            Script::Malayalam => 0x0D00 - 0x0900,
            Script::Oriya => 0x0B00 - 0x0900,
        }
    }

    /// The four Dravidian scripts tell a short e and o from a long one
    /// (ऎ ए, ऒ ओ in ISCII's order): typed e o and E O, as the Dravidian
    /// languages' ITRANS-like methods (Baraha, Google's) spell them. And
    /// their words are written as spelt: a consonant with no vowel typed
    /// after it takes a virama (வணக்கம் "vaNakkam"), where Hindi's,
    /// Bengali's and Punjabi's keep the inherent a at the end of a word
    /// (भारत "bhaarat").
    pub fn dravidian(self) -> bool {
        matches!(self, Script::Tamil | Script::Telugu | Script::Kannada | Script::Malayalam)
    }

    /// The Devanagari letters this script has not, and what it writes
    /// for them (in its own block, not moved). Each was found by
    /// Unicode 16's names (the host test `every_script_s_letters_are_its_own`
    /// checks every letter the rules make against the blocks' unassigned
    /// places and lets none fall outside its block):
    fn instead(self) -> &'static [(char, &'static str)] {
        match self {
            Script::Devanagari | Script::Gujarati => &[],
            // Bengali has no va (U+09B5) and no lla: v and w are ব, as
            // ITRANS's Bengali and every Bengali writer have them; L ল.
            Script::Bengali => &[('व', "ব"), ('ळ', "ল")],
            // Gurmukhi has no vocalic r (ਰਿ is how Punjabi writes ऋ,
            // ਦ੍ਰਿ the shaping reference's word), no ssa (ਸ਼ for both
            // sh and Sh), and writes sha and lla with a nukta. The nukta
            // forms are left decomposed (ਸ + ਼): U+0A33 and U+0A36 are
            // Unicode's composition exclusions, and the reference's
            // ਸ਼੍ਰੀ is spelt so.
            Script::Gurmukhi => &[('ऋ', "ਰਿ"), ('ृ', "੍ਰਿ"), ('ष', "ਸ਼"), ('श', "ਸ਼"), ('ळ', "ਲ਼")],
            // Tamil has one letter for each place of the voiced, voiceless
            // and aspirated stops (க ச ட த ப), no nukta, no vocalic r
            // (ரு, as Tamil writes Sanskrit's), and its anusvara is
            // written ம் (U+0B82 is for Sanskrit in Tamil script only).
            Script::Tamil => &[
                ('ख', "க"),
                ('ग', "க"),
                ('घ', "க"),
                ('छ', "ச"),
                ('झ', "ஜ"),
                ('ठ', "ட"),
                ('ड', "ட"),
                ('ढ', "ட"),
                ('थ', "த"),
                ('द', "த"),
                ('ध', "த"),
                ('फ', "ப"),
                ('ब', "ப"),
                ('भ', "ப"),
                ('\u{093C}', ""),
                ('ऋ', "ரு"),
                ('ृ', "்ரு"),
                ('ं', "ம்"),
            ],
            // Telugu's nukta (U+0C3C, Unicode 14) is newer than the
            // disk's Noto Sans Telugu, which has no glyph for it; f and
            // z are ఫ and జ, as Telugu writes them.
            Script::Telugu => &[('\u{093C}', "")],
            Script::Kannada => &[],
            // Malayalam has no nukta: U+0D3C, where it would land, is the
            // circular virama.
            Script::Malayalam => &[('\u{093C}', "")],
            // Oriya (k234-k232-rest-1): va is ବ (above). Every other
            // letter the tables make is Devanagari's moved.
            Script::Oriya => &[('व', "ବ")],
        }
    }

    /// Spellings of the script's own, before the common tables'.
    fn own(self) -> &'static [(&'static str, Sound)] {
        // The short and long e and o (`dravidian`), and the letters the
        // Dravidian scripts have that Devanagari keeps only for them:
        // R ऱ (Tamil ற, Malayalam റ, Telugu ఱ, Kannada ಱ).
        const DRAVIDIAN: &[(&str, Sound)] = &[
            ("e", Sound::Vowel("ऎ", "ॆ")),
            ("E", Sound::Vowel("ए", "े")),
            ("o", Sound::Vowel("ऒ", "ॊ")),
            ("O", Sound::Vowel("ओ", "ो")),
            ("R", Sound::Consonant("ऱ")),
        ];
        match self {
            Script::Devanagari | Script::Gujarati | Script::Bengali | Script::Gurmukhi => &[],
            // Oriya: w is ୱ (above), not moved (outside Devanagari's
            // block, `put` writes it as it is); R and Rh the flapped ଡ଼
            // ଢ଼ (ଓଡ଼ିଆ "oRiA"), ITRANS's spelling of ड़ ढ़, left
            // decomposed (ଡ + ଼) as U+0B5C and U+0B5D are composition
            // exclusions.
            // Y: ଯ where y would be ୟ - after the first letter, as in
            // ସୂର୍ଯ୍ୟ "sUrYya", କାର୍ଯ୍ୟ "kArYya", ଶଯ୍ୟା "shaYyA".
            Script::Oriya => &[("w", Sound::Consonant("ୱ")), ("R", Sound::Consonant("ड\u{093C}")), ("Rh", Sound::Consonant("ढ\u{093C}")), ("Y", Sound::Consonant("ଯ"))],
            Script::Telugu | Script::Kannada => DRAVIDIAN,
            // Tamil and Malayalam: zh ऴ (ழ ഴ - "tamizh", "malayALam"'s
            // neighbour "kozhikkODu").
            Script::Malayalam => &[
                ("e", Sound::Vowel("ऎ", "ॆ")),
                ("E", Sound::Vowel("ए", "े")),
                ("o", Sound::Vowel("ऒ", "ॊ")),
                ("O", Sound::Vowel("ओ", "ो")),
                ("R", Sound::Consonant("ऱ")),
                ("zh", Sound::Consonant("ऴ")),
            ],
            // Tamil as Tamil typists spell it: s is ச (selvan செல்வன்),
            // S ஸ, sh ஷ; f is ஃப, the aytham before pa (`instead`
            // makes ः ஃ and फ ப).
            Script::Tamil => &[
                ("e", Sound::Vowel("ऎ", "ॆ")),
                ("E", Sound::Vowel("ए", "े")),
                ("o", Sound::Vowel("ऒ", "ॊ")),
                ("O", Sound::Vowel("ओ", "ो")),
                ("R", Sound::Consonant("ऱ")),
                ("zh", Sound::Consonant("ऴ")),
                ("s", Sound::Consonant("च")),
                ("S", Sound::Consonant("स")),
                ("sh", Sound::Consonant("ष")),
                ("f", Sound::Consonant("ःफ")),
            ],
        }
    }

    /// `c`, a letter of the rules (Devanagari), in this script.
    fn put(self, c: char, mut write: impl FnMut(char)) {
        if let Some(&(_, text)) = self.instead().iter().find(|(from, _)| *from == c) {
            text.chars().for_each(write);
        } else if ('\u{0900}'..='\u{097F}').contains(&c) {
            write(char::from_u32(u32::from(c) + self.offset()).unwrap_or(c));
        } else {
            write(c);
        }
    }
}

/// `method`'s script for an Indic method; nothing for the others.
fn indic(method: Method, latin: &str, out: &mut [u8]) -> usize {
    match method.script() {
        Some(script) => transliterate(script, latin, out),
        None => 0,
    }
}

/// The sound spelt at the start of `rest`, and how many letters spell
/// it: the longest spelling there, the script's own before the common
/// tables' of the same length.
fn sound_at(script: Script, rest: &str) -> Option<(usize, Sound)> {
    (1..=3).rev().filter(|&len| len <= rest.len() && rest.is_char_boundary(len)).find_map(|len| {
        let spelled = &rest[..len];
        if let Some(&(_, sound)) = script.own().iter().find(|(s, _)| *s == spelled) {
            return Some((len, sound));
        }
        if let Some(&(_, own, sign)) = VOWELS.iter().find(|(s, _, _)| *s == spelled) {
            return Some((len, Sound::Vowel(own, sign)));
        }
        if let Some(&(_, letter)) = CONSONANTS.iter().find(|(s, _)| *s == spelled) {
            return Some((len, Sound::Consonant(letter)));
        }
        MARKS.iter().find(|(s, _)| *s == spelled).map(|&(_, mark)| (len, Sound::Mark(mark)))
    })
}

/// What a run of Latin letters is in `script`, by ITRANS's rules
/// (ime-2's, made for Devanagari), written to `out` as UTF-8; how many
/// bytes. The tables' letters are Devanagari's (U+0900-097F), each put
/// in the script by `Script::put`.
///
/// The rules every script shares: the longest spelling at each place
/// wins; a vowel after a consonant is its sign, elsewhere its own
/// letter; a consonant after a consonant is joined by a virama, so the
/// font's conjuncts form. And each script's own (k234-ime-2):
/// - **Dravidian** (`Script::dravidian`): a consonant with no vowel
///   after it takes a virama, at the end of the word too.
/// - **Tamil:** n is ந at the start of a word and before t, th, d, dh
///   (the dental's own nasal: பந்து), ன elsewhere (பொன்னியின், செல்வன்) -
///   Tamil's two n's as Tamil typists' phonetic methods tell them.
/// - **Bengali:** y after a vowel is য় (য়ে, আমায়), after a consonant
///   or alone য (ব্যাংক, যোগ). **Oriya** (k234-k232-rest-1): ଯ first in
///   a word, ୟ after a vowel and in the ya-phala (ବିଜୟ, ବିଦ୍ୟା).
/// - **Gurmukhi:** consonants stand side by side (ਗੁਰਮੁਖੀ); only ਰ and
///   ਹ are joined under the one before (ਪ੍ਰ, the two "pairin" letters
///   Punjabi writes today); a doubled consonant is the addak ੱ before
///   it (ਪੱਕਾ "pakkA"); M is the tippi ੰ after a consonant's own a and
///   after ਿ ੁ ੂ and ਅ ਇ ਉ ਊ, the bindi ਂ elsewhere (ਪੰਜਾਬੀ, ਗਾਂ).
pub fn transliterate(script: Script, latin: &str, out: &mut [u8]) -> usize {
    const VIRAMA: &str = "\u{094D}";
    let mut n = 0;
    // A piece (a letter, a virama) is written whole or not at all, and
    // once one does not fit nothing after it is written (k234-scripts-1,
    // bug 2): a virama after a letter left out would join what was never
    // typed. `raw` is already the script's (the tippi, the addak).
    let mut full = false;
    let mut put = |text: &str, raw: bool, n: &mut usize| {
        let mut length = 0;
        for c in text.chars() {
            if raw {
                length += c.len_utf8();
            } else {
                script.put(c, |c| length += c.len_utf8());
            }
        }
        if full || *n + length > out.len() {
            full = true;
            return;
        }
        for c in text.chars() {
            let mut write = |c: char| *n += c.encode_utf8(&mut out[*n..]).len();
            if raw {
                write(c);
            } else {
                script.put(c, write);
            }
        }
    };
    // The sound before: None at the start of the word.
    let mut before: Option<Sound> = None;
    // Gurmukhi: the vowel (letter or sign) last written, for M.
    let mut vowel_before = "";
    let mut rest = latin;
    while !rest.is_empty() {
        let found = sound_at(script, rest);
        let after_consonant = matches!(before, Some(Sound::Consonant(_)));
        // A Dravidian consonant with no vowel after it: its virama.
        if script.dravidian() && after_consonant && !matches!(found, Some((_, Sound::Vowel(..))) | Some((_, Sound::Consonant(_)))) {
            put(VIRAMA, false, &mut n);
        }
        let Some((len, sound)) = found else {
            // Not a spelling: kept as it is.
            let c = rest.chars().next().unwrap_or(' ');
            let mut buffer = [0u8; 4];
            put(c.encode_utf8(&mut buffer), true, &mut n);
            before = None;
            rest = &rest[c.len_utf8()..];
            continue;
        };
        let next = sound_at(script, &rest[len..]).map(|(_, s)| s);
        match sound {
            Sound::Vowel(own, sign) => {
                let written = if after_consonant { sign } else { own };
                put(written, false, &mut n);
                // The inherent a (no sign) is "अ" here: the tippi's.
                vowel_before = if written.is_empty() { "अ" } else { written };
            }
            Sound::Consonant(letter) => {
                // Gurmukhi's doubled consonant: the addak, then the
                // consonant once.
                if script == Script::Gurmukhi && matches!(next, Some(Sound::Consonant(l)) if l == letter) {
                    put("\u{0A71}", true, &mut n);
                    before = None;
                    rest = &rest[len..];
                    continue;
                }
                let letter = match (script, letter) {
                    // Tamil's n: ந first in the word and before a dental,
                    // ன elsewhere.
                    (Script::Tamil, "न") if before.is_some() && !matches!(next, Some(Sound::Consonant("त" | "थ" | "द" | "ध"))) => "ऩ",
                    // Bengali's y after a vowel: য় (য and the nukta).
                    (Script::Bengali, "य") if matches!(before, Some(Sound::Vowel(..))) => "य\u{093C}",
                    // Oriya's: ଯ first in a word only (ଯୋଗ "yoga" - Odia
                    // reads it ja); ୟ, U+0B5F, a letter of its own with
                    // no decomposition, after a vowel (ବିଜୟ "bijaya") and
                    // after a consonant: Odia's ya-phala is virama and
                    // ୟ (ବିଦ୍ୟା), which the disk's font forms below.
                    (Script::Oriya, "य") if before.is_some() => "ୟ",
                    _ => letter,
                };
                if after_consonant && (script != Script::Gurmukhi || matches!(letter, "र" | "ह")) {
                    put(VIRAMA, false, &mut n);
                }
                put(letter, false, &mut n);
                vowel_before = "";
            }
            Sound::Mark("ं") if script == Script::Gurmukhi => {
                let tippi = after_consonant || matches!(vowel_before, "ि" | "ु" | "ू" | "अ" | "इ" | "उ" | "ऊ");
                put(if tippi { "\u{0A70}" } else { "\u{0A02}" }, true, &mut n);
            }
            Sound::Mark(mark) => put(mark, false, &mut n),
        }
        before = Some(sound);
        rest = &rest[len..];
    }
    // The word's last consonant, in a Dravidian script.
    if script.dravidian() && matches!(before, Some(Sound::Consonant(_))) {
        put(VIRAMA, false, &mut n);
    }
    n
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sound {
    /// Its own letter, and its sign after a consonant ("" for the
    /// inherent a).
    Vowel(&'static str, &'static str),
    Consonant(&'static str),
    /// Anusvara, visarga: after whatever came.
    Mark(&'static str),
}

/// ITRANS's vowels: the spelling, the letter, the sign.
const VOWELS: &[(&str, &str, &str)] = &[
    ("a", "अ", ""),
    ("aa", "आ", "ा"),
    ("A", "आ", "ा"),
    ("i", "इ", "ि"),
    ("ii", "ई", "ी"),
    ("I", "ई", "ी"),
    ("ee", "ई", "ी"),
    ("u", "उ", "ु"),
    ("uu", "ऊ", "ू"),
    ("U", "ऊ", "ू"),
    ("oo", "ऊ", "ू"),
    ("RRi", "ऋ", "ृ"),
    ("e", "ए", "े"),
    ("ai", "ऐ", "ै"),
    ("o", "ओ", "ो"),
    ("au", "औ", "ौ"),
];

/// ITRANS's consonants (a few common alternatives too: "c", "w", "x").
const CONSONANTS: &[(&str, &str)] = &[
    ("k", "क"),
    ("kh", "ख"),
    ("g", "ग"),
    ("gh", "घ"),
    ("ch", "च"),
    ("c", "च"),
    ("chh", "छ"),
    ("Ch", "छ"),
    ("j", "ज"),
    ("jh", "झ"),
    ("T", "ट"),
    ("Th", "ठ"),
    ("D", "ड"),
    ("Dh", "ढ"),
    ("N", "ण"),
    ("t", "त"),
    ("th", "थ"),
    ("d", "द"),
    ("dh", "ध"),
    ("n", "न"),
    ("p", "प"),
    ("ph", "फ"),
    ("f", "फ़"),
    ("b", "ब"),
    ("bh", "भ"),
    ("m", "म"),
    ("y", "य"),
    ("r", "र"),
    ("l", "ल"),
    ("v", "व"),
    ("w", "व"),
    ("sh", "श"),
    ("Sh", "ष"),
    ("shh", "ष"),
    ("s", "स"),
    ("h", "ह"),
    ("z", "ज़"),
    ("x", "क्ष"),
    ("ksh", "क्ष"),
    ("GY", "ज्ञ"),
    // k234-ime-2: ITRANS's lla (Marathi's ळ; Tamil ள, Malayalam ള...),
    // and the velar and palatal nasals ङ ञ - ITRANS's ~N and ~n, spelt
    // in letters, as only letters compose.
    ("L", "ळ"),
    ("NG", "ङ"),
    ("JN", "ञ"),
];

/// Anusvara and visarga.
const MARKS: &[(&str, &str)] = &[("M", "ं"), ("H", "ः")];

/// Common syllables and their commonest characters, commonest first.
const SYLLABLES: &[(&str, &str)] = &[
    ("a", "啊阿"),
    ("ai", "爱哎矮"),
    ("an", "安按暗岸"),
    ("ba", "八吧把爸巴"),
    ("bai", "白百摆败"),
    ("ban", "半班办板"),
    ("bao", "包报保宝抱"),
    ("bei", "北被备杯背"),
    ("ben", "本笨奔"),
    ("bi", "比笔必币闭"),
    ("bian", "边变便遍"),
    ("biao", "表标"),
    ("bie", "别"),
    ("bu", "不部步布补"),
    ("cai", "才菜采彩"),
    ("chang", "长常场唱厂"),
    ("che", "车"),
    ("chi", "吃持迟尺"),
    ("chu", "出处初除"),
    ("da", "大打达答"),
    ("dai", "带代待袋"),
    ("dan", "但单蛋担"),
    ("dao", "到道倒刀"),
    ("de", "的得德"),
    ("deng", "等灯"),
    ("di", "地第低弟底"),
    ("dian", "点电店"),
    ("dong", "东动懂冬"),
    ("dou", "都斗豆"),
    ("duo", "多夺朵"),
    ("er", "二而儿耳"),
    ("fa", "发法"),
    ("fan", "饭反范"),
    ("fang", "方放房"),
    ("fei", "飞非费"),
    ("fen", "分份"),
    ("feng", "风丰封"),
    ("fu", "父服福夫"),
    ("gao", "高告搞"),
    ("ge", "个哥歌各"),
    ("gei", "给"),
    ("gen", "跟根"),
    ("gong", "工公共功"),
    ("guo", "国过果"),
    ("hai", "还海孩"),
    ("han", "汉喊寒"),
    ("hao", "好号"),
    ("he", "和喝河合"),
    ("hen", "很"),
    ("hou", "后候厚"),
    ("hua", "话花化画"),
    ("huan", "欢换还"),
    ("hui", "会回"),
    ("jia", "家加"),
    ("jian", "见件间"),
    ("jiao", "叫教较"),
    ("jie", "姐接节"),
    ("jin", "进今金近"),
    ("jing", "经京精"),
    ("jiu", "就九酒"),
    ("kai", "开"),
    ("kan", "看"),
    ("ke", "可课客"),
    ("lai", "来"),
    ("lao", "老"),
    ("le", "了乐"),
    ("li", "里理力"),
    ("liang", "两亮"),
    ("mai", "买卖"),
    ("man", "慢满"),
    ("mao", "毛猫"),
    ("me", "么"),
    ("mei", "没美每妹"),
    ("men", "们门"),
    ("mian", "面"),
    ("ming", "名明"),
    ("na", "那拿哪"),
    ("nan", "南男难"),
    ("ne", "呢"),
    ("neng", "能"),
    ("ni", "你尼泥"),
    ("nian", "年念"),
    ("nin", "您"),
    ("peng", "朋"),
    ("qi", "七起气期"),
    ("qian", "前钱千"),
    ("qing", "请情清青"),
    ("qu", "去取区"),
    ("ren", "人认"),
    ("ri", "日"),
    ("san", "三"),
    ("shang", "上商"),
    ("shao", "少"),
    ("shei", "谁"),
    ("shen", "什身深"),
    ("sheng", "生声"),
    ("shi", "是时十事"),
    ("shou", "手首"),
    ("shu", "书数"),
    ("shui", "水谁睡"),
    ("shuo", "说"),
    ("si", "四思死"),
    ("ta", "他她它"),
    ("tai", "太台"),
    ("tian", "天"),
    ("ting", "听"),
    ("tong", "同"),
    ("wai", "外"),
    ("wan", "完晚万"),
    ("wang", "王往"),
    ("wei", "为位"),
    ("wen", "问文"),
    ("wo", "我"),
    ("wu", "五无午"),
    ("xi", "西系喜"),
    ("xia", "下夏"),
    ("xian", "先现"),
    ("xiang", "想向"),
    ("xiao", "小笑"),
    ("xie", "谢些写"),
    ("xin", "新心"),
    ("xing", "行星"),
    ("xue", "学雪"),
    ("yao", "要"),
    ("ye", "也夜"),
    ("yi", "一以已"),
    ("you", "有又"),
    ("yu", "鱼雨语"),
    ("yue", "月"),
    ("zai", "在再"),
    ("zao", "早"),
    ("zen", "怎"),
    ("zhe", "这着"),
    ("zhen", "真"),
    ("zheng", "正"),
    ("zhi", "只知"),
    ("zhong", "中种"),
    ("zi", "字自"),
    ("zou", "走"),
    ("zui", "最"),
    ("zuo", "做作坐"),
];

/// Common words of several syllables: all their letters, the word.
const PHRASES: &[(&str, &str)] = &[
    ("nihao", "你好"),
    ("women", "我们"),
    ("nimen", "你们"),
    ("tamen", "他们"),
    ("zhongguo", "中国"),
    ("zhongwen", "中文"),
    ("xiexie", "谢谢"),
    ("pengyou", "朋友"),
    ("shenme", "什么"),
    ("zaijian", "再见"),
    ("mingtian", "明天"),
    ("jintian", "今天"),
    ("xuesheng", "学生"),
    ("laoshi", "老师"),
    ("dianhua", "电话"),
    ("dongxi", "东西"),
    ("xiansheng", "先生"),
    ("shijian", "时间"),
    ("keyi", "可以"),
    ("meiyou", "没有"),
    ("zhidao", "知道"),
    ("xianzai", "现在"),
    ("gongzuo", "工作"),
    ("daxue", "大学"),
    ("xihuan", "喜欢"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{terminal_bytes, KeyEvent};

    fn typed(ime: &mut Ime, text: &str) -> Outcome {
        let mut last = Outcome::Pass;
        for c in text.chars() {
            last = ime.key(Key::Char(c));
        }
        last
    }

    fn shown(ime: &Ime) -> Vec<std::string::String> {
        let mut out = [EMPTY; CANDIDATES_MAX];
        ime.shown(&mut out).iter().map(|c| c.text().into()).collect()
    }

    #[test]
    fn a_phrase_comes_first_then_the_first_syllable_s_characters() {
        let mut ime = Ime::new(Method::Pinyin);
        assert_eq!(typed(&mut ime, "nihao"), Outcome::Shown);
        assert_eq!(ime.composition(), "nihao");
        assert_eq!(shown(&ime), ["你好", "你", "尼", "泥"]);
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "你好".as_bytes());
        assert!(!ime.composing());
    }

    #[test]
    fn a_character_takes_its_syllable_and_the_rest_stay() {
        let mut ime = Ime::new(Method::Pinyin);
        typed(&mut ime, "nihao");
        assert_eq!(ime.key(Key::Char('2')), Outcome::Commit { composing: true });
        assert_eq!(ime.committed(), "你".as_bytes());
        assert_eq!(ime.composition(), "hao");
        assert_eq!(shown(&ime), ["好", "号"]);
        assert_eq!(ime.key(Key::Char('1')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "好".as_bytes());
    }

    #[test]
    fn the_longest_syllable_is_taken_not_the_first() {
        let mut ime = Ime::new(Method::Pinyin);
        typed(&mut ime, "xianzai");
        // "xian" (先, 现), not "xi" then "an".
        assert_eq!(shown(&ime), ["现在", "先", "现"]);
        typed(&mut ime, "x");
        assert_eq!(shown(&ime), ["先", "现"], "no phrase is all of xianzaix");
    }

    #[test]
    fn keys_with_nothing_composed_pass_to_the_window() {
        let mut ime = Ime::new(Method::Pinyin);
        for key in [Key::Char(' '), Key::Char('1'), Key::Char('A'), Key::Enter, Key::Backspace, Key::Escape, Key::Up] {
            assert_eq!(ime.key(key), Outcome::Pass, "{key:?}");
        }
    }

    #[test]
    fn enter_commits_the_letters_escape_and_backspace_give_them_up() {
        let mut ime = Ime::new(Method::Pinyin);
        typed(&mut ime, "abc");
        assert_eq!(ime.key(Key::Enter), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), b"abc");
        typed(&mut ime, "wo");
        assert_eq!(ime.key(Key::Escape), Outcome::Closed);
        assert!(!ime.composing());
        typed(&mut ime, "wo");
        assert_eq!(ime.key(Key::Backspace), Outcome::Shown);
        assert_eq!(ime.composition(), "w");
        assert_eq!(ime.key(Key::Backspace), Outcome::Closed);
        // Letters that are no syllable: space commits them as they are.
        typed(&mut ime, "qx");
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), b"qx");
    }

    #[test]
    fn pages_turn_and_numbers_count_from_the_page_shown() {
        let mut ime = Ime::new(Method::Pinyin);
        // Fewer than a page: = stays on the first.
        typed(&mut ime, "shi");
        assert_eq!(ime.key(Key::Char('=')), Outcome::Shown);
        assert_eq!(ime.page(), 0);
        assert_eq!(ime.key(Key::Char('9')), Outcome::Shown, "no ninth: nothing committed");
        assert_eq!(ime.key(Key::Char('-')), Outcome::Shown);
        assert_eq!(ime.key(Key::Char('4')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "事".as_bytes());
        // A sign is held back while composing; a key that is no text
        // commits the letters as they are, then goes on (ime-3).
        typed(&mut ime, "wo");
        assert_eq!(ime.key(Key::Char(',')), Outcome::Shown);
        assert_eq!(ime.composition(), "wo");
        assert_eq!(ime.key(Key::Up), Outcome::CommitAndPass);
        assert_eq!((ime.committed(), ime.composition()), (&b"wo"[..], ""));
    }

    #[test]
    fn the_letters_are_bounded() {
        let mut ime = Ime::new(Method::Pinyin);
        for _ in 0..LETTERS_MAX + 5 {
            ime.key(Key::Char('a'));
        }
        assert_eq!(ime.composition().len(), LETTERS_MAX);
    }

    #[test]
    fn every_table_entry_is_well_formed() {
        for &(syllable, chars) in SYLLABLES {
            assert!(!syllable.is_empty() && syllable.bytes().all(|b| b.is_ascii_lowercase()), "{syllable}");
            assert!(!chars.is_empty() && chars.chars().all(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)), "{syllable}: {chars}");
            assert!(chars.chars().count() <= PAGE, "{syllable}: one page");
        }
        for &(spelled, phrase) in PHRASES {
            assert!(spelled.bytes().all(|b| b.is_ascii_lowercase()) && spelled.len() <= LETTERS_MAX, "{spelled}");
            assert!(phrase.chars().count() >= 2 && phrase.len() <= COMMIT_MAX, "{phrase}");
        }
        let mut names: Vec<_> = SYLLABLES.iter().map(|s| s.0).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), SYLLABLES.len(), "each syllable once");
    }

    fn deva(latin: &str) -> std::string::String {
        let mut out = [0u8; COMMIT_MAX];
        let n = devanagari(latin, &mut out);
        std::string::String::from_utf8(out[..n].to_vec()).unwrap()
    }

    #[test]
    fn devanagari_by_itrans_spelling() {
        assert_eq!(deva("namaste"), "नमस्ते");
        assert_eq!(deva("hindI"), "हिन्दी");
        assert_eq!(deva("bhaarat"), "भारत");
        assert_eq!(deva("dhanyavaad"), "धन्यवाद");
        assert_eq!(deva("aap"), "आप", "a vowel at the start is its own letter");
        assert_eq!(deva("kRRiShNa"), "कृष्ण");
        assert_eq!(deva("saMskRRitam"), "संस्कृतम", "the anusvara; a final consonant keeps its a");
        assert_eq!(deva("duHkha"), "दुःख");
        assert_eq!(deva("TaTa"), "टट", "capitals are their own letters: T is retroflex");
        assert_eq!(deva("kShatriya"), "क्षत्रिय");
        assert_eq!(deva("GYaan"), "ज्ञान");
        assert_eq!(deva("auraiu"), "औरैउ");
        assert_eq!(deva("q"), "q", "not a spelling: kept");
        // More than a commit holds: cut where it stopped fitting, no
        // virama after a letter left out (k234-scripts-1, bug 2).
        assert!(!deva(&"x".repeat(LETTERS_MAX)).contains("््"));
    }

    /// Every key of `text`, the text committed along the way gathered.
    fn hangul_typed(ime: &mut Ime, text: &str) -> std::string::String {
        let mut out = std::string::String::new();
        for c in text.chars() {
            if let Outcome::Commit { .. } = ime.key(Key::Char(c)) {
                out.push_str(core::str::from_utf8(ime.committed()).unwrap());
            }
        }
        out
    }

    #[test]
    fn a_windows_key_bytes_are_read_as_the_key_they_are() {
        // Every key the display sends bytes for comes back as itself.
        let keys = [Key::Enter, Key::Backspace, Key::Tab, Key::Escape, Key::Up, Key::Down, Key::Right, Key::Left, Key::Home, Key::End, Key::Insert, Key::Delete, Key::PageUp, Key::PageDown, Key::Char('a'), Key::Char(' '), Key::Char('~'), Key::Char('ü'), Key::Char('€')];
        for key in keys {
            let bytes = terminal_bytes(KeyEvent { key, pressed: true }, false, false).unwrap();
            assert_eq!(key_of(bytes.as_bytes()), Some(key), "{key:?}");
        }
        // Other terminals' spellings of the same keys.
        assert_eq!(key_of(b"\x1bOA"), Some(Key::Up));
        assert_eq!(key_of(b"\x1b[1~"), Some(Key::Home));
        assert_eq!(key_of(b"\x1b[8~"), Some(Key::End));
        assert_eq!(key_of(b"\r"), Some(Key::Enter));
        assert_eq!(key_of(b"\x7f"), Some(Key::Backspace));
        // With Ctrl or Alt, or Alt and a letter, or Ctrl and a letter: no
        // text - an input method commits before them (`is_command`).
        for control in [false, true] {
            for key in [Key::Left, Key::Home] {
                let bytes = terminal_bytes(KeyEvent { key, pressed: true }, control, !control).unwrap();
                assert!(key_of(bytes.as_bytes()).is_some_and(is_command), "{key:?} {control}");
            }
        }
        for n in 1..=12 {
            let bytes = terminal_bytes(KeyEvent { key: Key::Function(n), pressed: true }, false, false).unwrap();
            assert_eq!(key_of(bytes.as_bytes()), Some(Key::Function(n)));
        }
        // A sequence of that shape that is no key here: no text either.
        assert_eq!(key_of(b"\x1b[16~"), Some(Key::Unknown(b'[')));
        let alt_b = terminal_bytes(KeyEvent { key: Key::Char('b'), pressed: true }, false, true).unwrap();
        assert_eq!(key_of(alt_b.as_bytes()), Some(Key::Unknown(b'b')));
        let ctrl_k = terminal_bytes(KeyEvent { key: Key::Char('k'), pressed: true }, true, false).unwrap();
        assert_eq!(key_of(ctrl_k.as_bytes()), Some(Key::Unknown(0x0b)));
        // Nothing, broken UTF-8, two characters: never text by mistake.
        assert_eq!(key_of(b""), None);
        assert_eq!(key_of(&[0xC3]), Some(Key::Unknown(0xC3)));
        assert_eq!(key_of(b"ab"), Some(Key::Unknown(b'a')));
    }

    #[test]
    fn a_key_that_is_no_text_commits_then_passes_in_every_method() {
        let keys = [Key::Left, Key::Right, Key::Up, Key::Down, Key::Home, Key::End, Key::Tab, Key::PageUp, Key::PageDown, Key::Delete, Key::Insert, Key::Function(5), Key::Unknown(0)];
        for (method, typed_keys, committed) in [(Method::Pinyin, "ni", "ni"), (Method::Devanagari, "nam", "नम"), (Method::Hangul, "rk", "가"), (Method::Kana, "kan", "かん")] {
            for key in keys {
                let mut ime = Ime::new(method);
                // Nothing composed: the window's, as ever.
                assert_eq!(ime.key(key), Outcome::Pass, "{method:?} {key:?}");
                for c in typed_keys.chars() {
                    ime.key(Key::Char(c));
                }
                assert_eq!(ime.key(key), Outcome::CommitAndPass, "{method:?} {key:?}");
                assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), committed, "{method:?} {key:?}");
                assert!(!ime.composing() && ime.preview().is_empty(), "{method:?} {key:?}: nothing left composed");
            }
            // Modifiers alone change keys to come: not committed.
            let mut ime = Ime::new(method);
            for c in typed_keys.chars() {
                ime.key(Key::Char(c));
            }
            for key in [Key::Shift, Key::Control, Key::Alt, Key::CapsLock] {
                assert_eq!(ime.key(key), Outcome::Shown, "{method:?} {key:?}");
            }
            assert!(ime.composing());
        }
        // Escape: given up in pinyin and Devanagari, committed in Hangul.
        for (method, typed_keys, outcome) in [(Method::Pinyin, "ni", Outcome::Closed), (Method::Devanagari, "nam", Outcome::Closed), (Method::Hangul, "rk", Outcome::CommitAndPass), (Method::Kana, "kan", Outcome::Closed)] {
            let mut ime = Ime::new(method);
            for c in typed_keys.chars() {
                ime.key(Key::Char(c));
            }
            assert_eq!(ime.key(Key::Escape), outcome, "{method:?}");
            assert!(!ime.composing());
        }
    }

    #[test]
    fn kana_is_shown_as_typed_and_committed_in_hiragana_or_katakana() {
        let mut ime = Ime::new(Method::Kana);
        assert_eq!(Method::from_name(b"japanese"), Some(Method::Kana));
        assert_eq!(ime.key(Key::Char('1')), Outcome::Pass, "nothing composed: the window's");
        for c in "konnichiha".chars() {
            assert_eq!(ime.key(Key::Char(c)), Outcome::Shown);
        }
        assert_eq!((ime.composition(), ime.preview()), ("konnichiha", "こんにちは"));
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "こんにちは", "no space: Japanese has none");
        // An n at the end: shown as n, committed as ん.
        typed(&mut ime, "nihon");
        assert_eq!(ime.preview(), "にほn");
        assert_eq!(ime.key(Key::Enter), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "にほん");
        // Ctrl+K: katakana.
        typed(&mut ime, "ko-hi-");
        assert_eq!(ime.key(Key::Unknown(0x0b)), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "コーヒー");
        // F7, the Windows IME's key, the same - and both, with nothing
        // composed, are the window's: Ctrl+K kills to the end of the line
        // in the shell.
        typed(&mut ime, "tesuto");
        assert_eq!(ime.key(Key::Function(7)), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "テスト");
        assert_eq!(ime.key(Key::Function(7)), Outcome::Pass);
        assert_eq!(ime.key(Key::Unknown(0x0b)), Outcome::Pass);
        // As the window's bytes: F7 is ESC [ 18 ~, and is F7.
        let f7 = terminal_bytes(KeyEvent { key: Key::Function(7), pressed: true }, false, false).unwrap();
        assert_eq!(key_of(f7.as_bytes()), Some(Key::Function(7)));
        // Japanese punctuation, after the kana and alone.
        typed(&mut ime, "desu");
        assert_eq!(ime.key(Key::Char('.')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "です。");
        assert_eq!(ime.key(Key::Char(',')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "、");
        assert_eq!(ime.key(Key::Char('[')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "「");
        // A digit: the kana, then it.
        typed(&mut ime, "ni");
        assert_eq!(ime.key(Key::Char('2')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "に2");
        // Backspace a letter; Escape gives it up.
        typed(&mut ime, "kana");
        assert_eq!(ime.key(Key::Backspace), Outcome::Shown);
        assert_eq!(ime.preview(), "かn");
        assert_eq!(ime.key(Key::Escape), Outcome::Closed);
        assert_eq!(ime.preview(), "");
        // A long sentence: when the letters are full, the kana already
        // whole are committed, and no letter is lost.
        let mut text = std::string::String::new();
        for c in "watashihanihongowobenkyoushiteimasu".chars() {
            if let Outcome::Commit { composing } = ime.key(Key::Char(c)) {
                assert!(composing);
                text.push_str(core::str::from_utf8(ime.committed()).unwrap());
            }
        }
        assert_eq!(ime.key(Key::Char('.')), Outcome::Commit { composing: false });
        text.push_str(core::str::from_utf8(ime.committed()).unwrap());
        assert_eq!(text, "わたしはにほんごをべんきょうしています。");
        // Even letters that make no kana: bounded, all committed.
        for _ in 0..LETTERS_MAX + 3 {
            ime.key(Key::Char('n'));
        }
        assert!(ime.composition().len() <= LETTERS_MAX);
        assert_eq!(ime.key(Key::Enter), Outcome::Commit { composing: false });
        assert!(ime.committed().len() <= COMMIT_MAX);
    }

    #[test]
    fn hangul_commits_each_syllable_as_it_is_finished() {
        let mut ime = Ime::new(Method::Hangul);
        assert_eq!(Method::from_name(b"korean"), Some(Method::Hangul));
        assert_eq!(ime.key(Key::Char('1')), Outcome::Pass, "nothing composed: the window's");
        // 안녕: 안 is finished, and committed, when the second ㄴ can't
        // join it - a vowel after that ㄴ takes only it.
        assert_eq!(ime.key(Key::Char('d')), Outcome::Shown);
        assert_eq!(ime.preview(), "ㅇ");
        assert_eq!(hangul_typed(&mut ime, "ks"), "");
        assert_eq!(ime.preview(), "안", "its ㄴ may still move on");
        assert_eq!(ime.key(Key::Char('s')), Outcome::Commit { composing: true });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "안");
        assert_eq!((ime.composition(), ime.preview()), ("s", "ㄴ"));
        assert_eq!(ime.key(Key::Char('u')), Outcome::Shown);
        assert_eq!((ime.composition(), ime.preview()), ("su", "녀"));
        // 가 then ㅂ then ㅏ: the final moved on, 가 committed then.
        assert_eq!(hangul_typed(&mut ime, " rkq"), "녀 ");
        assert_eq!(ime.key(Key::Char('k')), Outcome::Commit { composing: true });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "가");
        assert_eq!(ime.preview(), "바");
        // Escape commits the syllable, then goes on (vi leaves its
        // insert mode with it typed).
        assert_eq!(ime.key(Key::Escape), Outcome::CommitAndPass);
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "바");
        hangul_typed(&mut ime, "sud");
        assert_eq!(ime.preview(), "녕");
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "녕 ");
        // A whole sentence, as typed: what reaches the window.
        let mut text = hangul_typed(&mut ime, "gksrnrdj dbslzhem.");
        assert_eq!(text, "한국어 유니코드.");
        // Enter commits the syllable only; Enter again is the window's.
        text = hangul_typed(&mut ime, "rk");
        assert_eq!(text, "");
        assert_eq!(ime.key(Key::Enter), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "가");
        assert_eq!(ime.key(Key::Enter), Outcome::Pass);
        // Backspace takes back a jamo, not the syllable.
        hangul_typed(&mut ime, "rkq");
        assert_eq!(ime.preview(), "갑");
        assert_eq!(ime.key(Key::Backspace), Outcome::Shown);
        assert_eq!(ime.preview(), "가");
        assert_eq!(ime.key(Key::Left), Outcome::CommitAndPass);
        assert_eq!((core::str::from_utf8(ime.committed()).unwrap(), ime.preview()), ("가", ""));
        // A long run of keys that never finish a syllable is bounded.
        for _ in 0..LETTERS_MAX + 3 {
            ime.key(Key::Char('k'));
        }
        assert!(ime.composition().len() <= LETTERS_MAX);
    }

    #[test]
    fn the_devanagari_method_commits_with_a_space_or_a_danda() {
        let mut ime = Ime::new(Method::Devanagari);
        assert_eq!(Method::from_name(b"hindi"), Some(Method::Devanagari));
        assert_eq!(ime.key(Key::Char('1')), Outcome::Pass, "nothing composed: the window's");
        for c in "namaste".chars() {
            assert_eq!(ime.key(Key::Char(c)), Outcome::Shown);
        }
        assert_eq!((ime.composition(), ime.preview()), ("namaste", "नमस्ते"));
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "नमस्ते ");
        assert_eq!(ime.preview(), "");
        for c in "bhaarat".chars() {
            ime.key(Key::Char(c));
        }
        ime.key(Key::Backspace);
        assert_eq!(ime.preview(), "भार", "\"bhaara\": its last a inherent");
        ime.key(Key::Char('t'));
        assert_eq!(ime.key(Key::Char('.')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "भारत।");
        for c in "abc".chars() {
            ime.key(Key::Char(c));
        }
        assert_eq!(ime.key(Key::Enter), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), b"abc", "Enter: the letters as they are");
        ime.key(Key::Char('k'));
        assert_eq!(ime.key(Key::Escape), Outcome::Closed);
        // The longest composition fits a commit.
        for _ in 0..LETTERS_MAX + 3 {
            ime.key(Key::Char('k'));
        }
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert!(ime.committed().ends_with(b" "));
    }

    fn written(script: Script, latin: &str) -> std::string::String {
        let mut out = [0u8; COMMIT_MAX];
        let n = transliterate(script, latin, &mut out);
        std::string::String::from_utf8(out[..n].to_vec()).unwrap()
    }

    /// The other Indic scripts (k234-ime-2), each on words of ttf's
    /// shaping reference (tests/shaping.txt, HarfBuzz's) and the rules of
    /// its own.
    #[test]
    fn bengali_by_itrans_spelling() {
        let b = |latin| written(Script::Bengali, latin);
        for (latin, word) in [
            ("bAMlA", "বাংলা"),
            ("AmAr", "আমার"),
            ("sonAr", "সোনার"),
            ("bhAShA", "ভাষা"),
            ("prem", "প্রেম"),
            ("karma", "কর্ম"),
            ("shrI", "শ্রী"),
            ("rabIndranAth", "রবীন্দ্রনাথ"),
            ("GYAn", "জ্ঞান"),
            ("byAMk", "ব্যাংক"),
            ("ki", "কি"),
            ("kau", "কৌ"),
        ] {
            assert_eq!(b(latin), word, "{latin}");
        }
        // No va: v and w are ব, as b; L is ল.
        assert_eq!(b("vAMlA"), "বাংলা");
        assert_eq!(b("wa"), "ব");
        assert_eq!(b("La"), "ল");
        // y: য after a consonant or first, য় (য and the nukta) after a vowel.
        assert_eq!(b("yoga"), "যোগ");
        assert_eq!(b("AmAy"), "আমায়");
        assert_eq!(b("aye"), "অয়ে");
        // The inherent a kept at the end, as Devanagari's.
        assert_eq!(b("bhArat"), "ভারত");
    }

    #[test]
    fn gurmukhi_by_itrans_spelling() {
        let g = |latin| written(Script::Gurmukhi, latin);
        for (latin, word) in [
            ("paMjAbI", "ਪੰਜਾਬੀ"),
            ("gurmukhI", "ਗੁਰਮੁਖੀ"),
            ("pra", "ਪ੍ਰ"),
            ("sati", "ਸਤਿ"),
            ("shrI", "ਸ਼੍ਰੀ"),
            ("dhaMnvAd", "ਧੰਨਵਾਦ"),
            ("pakkA", "ਪੱਕਾ"),
            ("dRRi", "ਦ੍ਰਿ"),
            ("ki", "ਕਿ"),
        ] {
            assert_eq!(g(latin), word, "{latin}");
        }
        // The tippi after a consonant's a and ਿ ੁ ੂ, the bindi after ਾ ੀ ...
        assert_eq!(g("gAM"), "ਗਾਂ");
        assert_eq!(g("kIM"), "ਕੀਂ");
        assert_eq!(g("muMDA"), "ਮੁੰਡਾ");
        assert_eq!(g("aM"), "ਅੰ");
        // Only ਰ and ਹ are joined under; Sh is ਸ਼; ऋ alone ਰਿ.
        assert_eq!(g("parhA"), "ਪਰ੍ਹਾ");
        assert_eq!(g("ShaTa"), "ਸ਼ਟ");
        assert_eq!(g("RRi"), "ਰਿ");
        assert_eq!(g("La"), "ਲ਼");
        // A doubled consonant at the end, and its aspirate kept apart.
        assert_eq!(g("sachch"), "ਸੱਚ");
    }

    #[test]
    fn tamil_by_itrans_spelling() {
        let t = |latin| written(Script::Tamil, latin);
        for (latin, word) in [
            ("tamizh", "தமிழ்"),
            ("vaNakkam", "வணக்கம்"),
            ("selvan", "செல்வன்"),
            ("ponniyin", "பொன்னியின்"),
            ("ko", "கொ"),
            ("kO", "கோ"),
            ("kau", "கௌ"),
            ("kai", "கை"),
            ("kSh", "க்ஷ்"),
            ("kSha", "க்ஷ"),
            ("SrI", "ஸ்ரீ"),
            ("te", "தெ"),
        ] {
            assert_eq!(t(latin), word, "{latin}");
        }
        // Tamil's two n's: ந first and before a dental, ன elsewhere.
        assert_eq!(t("nAn"), "நான்");
        assert_eq!(t("pandhu"), "பந்து");
        // One letter for each place's stops.
        assert_eq!(t("gaDaba"), t("kaTapa"));
        assert_eq!(t("bhIdhi"), "பீதி");
        // f is ஃப, the anusvara ம், the vocalic r ரு; R ற; L ள.
        assert_eq!(t("fan"), "ஃபன்");
        assert_eq!(t("kaM"), "கம்");
        assert_eq!(t("kRRiShNa"), "க்ருஷ்ண");
        assert_eq!(t("kaRi"), "கறி");
        assert_eq!(t("vaLLi"), "வள்ளி");
        // q spells nothing: kept, the consonant before it with its virama.
        assert_eq!(t("kq"), "க்q");
    }

    #[test]
    fn telugu_kannada_and_malayalam_by_itrans_spelling() {
        for (latin, word) in [
            ("telugu", "తెలుగు"),
            ("ki", "కి"),
            ("kSha", "క్ష"),
            ("rka", "ర్క"),
            ("kra", "క్ర"),
            ("shrI", "శ్రీ"),
            ("bhASha", "భాష"),
            ("strI", "స్త్రీ"),
            ("rki", "ర్కి"),
            ("kko", "క్కొ"),
            ("namaskAraM", "నమస్కారం"),
        ] {
            assert_eq!(written(Script::Telugu, latin), word, "{latin}");
        }
        for (latin, word) in [
            ("kannaDa", "ಕನ್ನಡ"),
            ("ki", "ಕಿ"),
            ("kSha", "ಕ್ಷ"),
            ("rka", "ರ್ಕ"),
            ("ko", "ಕೊ"),
            ("shrI", "ಶ್ರೀ"),
            ("karnATaka", "ಕರ್ನಾಟಕ"),
            ("strI", "ಸ್ತ್ರೀ"),
            ("kai", "ಕೈ"),
            ("rki", "ರ್ಕಿ"),
        ] {
            assert_eq!(written(Script::Kannada, latin), word, "{latin}");
        }
        for (latin, word) in [
            ("malayALaM", "മലയാളം"),
            ("ki", "കി"),
            ("kSha", "ക്ഷ"),
            ("ko", "കൊ"),
            ("kra", "ക്ര"),
            ("nRa", "ന്റ"),
            ("kka", "ക്ക"),
            ("tra", "ത്ര"),
            ("strI", "സ്ത്രീ"),
            ("kai", "കൈ"),
            ("kau", "കൌ"),
        ] {
            assert_eq!(written(Script::Malayalam, latin), word, "{latin}");
        }
        // The long e and o, E and O; a last consonant's virama.
        assert_eq!(written(Script::Telugu, "kEkO"), "కేకో");
        assert_eq!(written(Script::Kannada, "nIr"), "ನೀರ್");
        // No nukta in Malayalam (U+0D3C is its circular virama) or
        // Telugu (U+0C3C is newer than the disk's font); Kannada keeps it.
        assert_eq!(written(Script::Malayalam, "fa"), "ഫ");
        assert_eq!(written(Script::Telugu, "za"), "జ");
        assert_eq!(written(Script::Kannada, "fa"), "ಫ಼");
        // Malayalam's zh, and Devanagari's own spelling of it unchanged.
        assert_eq!(written(Script::Malayalam, "kOzhi"), "കോഴി");
        assert_eq!(devanagari_of("zh"), "ज़्ह");
    }

    /// Oriya (k234-k232-rest-1): the shaping reference's Odia words
    /// (`ttf/tests/shaping.txt`), and the script's own: v ବ and w ୱ, the
    /// flapped R Rh, y two ways, the inherent a kept at the end.
    #[test]
    fn oriya_by_itrans_spelling() {
        let o = |latin: &str| written(Script::Oriya, latin);
        assert_eq!(o("oRiA"), "ଓଡ଼ିଆ");
        assert_eq!(o("oRiA"), "\u{0B13}\u{0B21}\u{0B3C}\u{0B3F}\u{0B06}", "the nukta decomposed, as the reference spells it");
        assert_eq!(o("ki"), "କି");
        assert_eq!(o("rka"), "ର୍କ");
        assert_eq!(o("ksha"), "କ୍ଷ");
        assert_eq!(o("x"), "କ୍ଷ");
        assert_eq!(o("ko"), "କୋ");
        assert_eq!(o("bhAShA"), "ଭାଷା");
        assert_eq!(o("prema"), "ପ୍ରେମ");
        assert_eq!(o("kta"), "କ୍ତ");
        assert_eq!(o("shrI"), "ଶ୍ରୀ");
        // v is ବ as b is; w is ୱ; never ଵ.
        assert_eq!(o("vidyA"), "ବିଦ୍ୟା");
        assert_eq!(o("bidyA"), "ବିଦ୍ୟା");
        assert_eq!(o("weba"), "ୱେବ");
        // y: ଯ first, ୟ after a vowel and after a consonant (the
        // ya-phala, virama and ୟ).
        assert_eq!(o("bijaya"), "ବିଜୟ");
        assert_eq!(o("yoga"), "ଯୋଗ");
        // Y: ଯ after the first letter too (review of k234-k232-rest-1).
        assert_eq!(o("sUrYya"), "ସୂର୍ଯ୍ୟ");
        assert_eq!(o("kArYya"), "କାର୍ଯ୍ୟ");
        assert_eq!(o("shaYyA"), "ଶଯ୍ୟା");
        assert_eq!(o("sUrYya"), "\u{0B38}\u{0B42}\u{0B30}\u{0B4D}\u{0B2F}\u{0B4D}\u{0B5F}");
        assert_eq!(o("Yoga"), "ଯୋଗ");
        assert_eq!(o("Rhaka"), "ଢ଼କ");
        // Not Dravidian: the last consonant keeps its a, no virama.
        assert_eq!(o("bhArata"), "ଭାରତ");
        assert_eq!(o("bhArat"), "ଭାରତ");
        assert!(!Script::Oriya.dravidian());
        // ITRANS's common letters land in the block: L ଳ, NG ଙ, JN ଞ,
        // M ଂ, H ଃ, RRi ଋ, f the nukta's ଫ଼.
        assert_eq!(o("LaNGaJNa"), "ଳଙଞ");
        assert_eq!(o("aMaH"), "ଅଂଅଃ");
        assert_eq!(o("RRikRRi"), "ଋକୃ");
        assert_eq!(o("fa"), "ଫ଼");
    }

    fn devanagari_of(latin: &str) -> std::string::String {
        written(Script::Devanagari, latin)
    }

    /// Every letter each script's rules can make is a letter of its
    /// block: every spelling of one to three letters, first in the word,
    /// after a consonant and after a vowel (so every vowel sign, every
    /// contextual form: Tamil's ன, Bengali's য়, Gurmukhi's tippi and
    /// addak), none landing outside the block or on one of its places
    /// Unicode 16 leaves unassigned (Python's unicodedata, 16.0.0).
    #[test]
    fn every_script_s_letters_are_its_own() {
        const SCRIPTS: &[(Script, u32, &[u32])] = &[
            (
                Script::Bengali,
                0x980,
                &[
                    0x984, 0x98D, 0x98E, 0x991, 0x992, 0x9A9, 0x9B1, 0x9B3, 0x9B4, 0x9B5, 0x9BA, 0x9BB, 0x9C5, 0x9C6, 0x9C9, 0x9CA, 0x9CF, 0x9D0, 0x9D1, 0x9D2, 0x9D3, 0x9D4, 0x9D5,
                    0x9D6, 0x9D8, 0x9D9, 0x9DA, 0x9DB, 0x9DE, 0x9E4, 0x9E5, 0x9FF,
                ],
            ),
            (
                Script::Gurmukhi,
                0xA00,
                &[
                    0xA00, 0xA04, 0xA0B, 0xA0C, 0xA0D, 0xA0E, 0xA11, 0xA12, 0xA29, 0xA31, 0xA34, 0xA37, 0xA3A, 0xA3B, 0xA3D, 0xA43, 0xA44, 0xA45, 0xA46, 0xA49, 0xA4A, 0xA4E, 0xA4F,
                    0xA50, 0xA52, 0xA53, 0xA54, 0xA55, 0xA56, 0xA57, 0xA58, 0xA5D, 0xA5F, 0xA60, 0xA61, 0xA62, 0xA63, 0xA64, 0xA65, 0xA77, 0xA78, 0xA79, 0xA7A, 0xA7B, 0xA7C, 0xA7D,
                    0xA7E, 0xA7F,
                ],
            ),
            (
                Script::Tamil,
                0xB80,
                &[
                    0xB80, 0xB81, 0xB84, 0xB8B, 0xB8C, 0xB8D, 0xB91, 0xB96, 0xB97, 0xB98, 0xB9B, 0xB9D, 0xBA0, 0xBA1, 0xBA2, 0xBA5, 0xBA6, 0xBA7, 0xBAB, 0xBAC, 0xBAD, 0xBBA, 0xBBB,
                    0xBBC, 0xBBD, 0xBC3, 0xBC4, 0xBC5, 0xBC9, 0xBCE, 0xBCF, 0xBD1, 0xBD2, 0xBD3, 0xBD4, 0xBD5, 0xBD6, 0xBD8, 0xBD9, 0xBDA, 0xBDB, 0xBDC, 0xBDD, 0xBDE, 0xBDF, 0xBE0,
                    0xBE1, 0xBE2, 0xBE3, 0xBE4, 0xBE5, 0xBFB, 0xBFC, 0xBFD, 0xBFE, 0xBFF,
                ],
            ),
            (
                Script::Telugu,
                0xC00,
                &[
                    0xC0D, 0xC11, 0xC29, 0xC3A, 0xC3B, 0xC45, 0xC49, 0xC4E, 0xC4F, 0xC50, 0xC51, 0xC52, 0xC53, 0xC54, 0xC57, 0xC5B, 0xC5C, 0xC5E, 0xC5F, 0xC64, 0xC65, 0xC70, 0xC71,
                    0xC72, 0xC73, 0xC74, 0xC75, 0xC76,
                ],
            ),
            (
                Script::Kannada,
                0xC80,
                &[
                    0xC8D, 0xC91, 0xCA9, 0xCB4, 0xCBA, 0xCBB, 0xCC5, 0xCC9, 0xCCE, 0xCCF, 0xCD0, 0xCD1, 0xCD2, 0xCD3, 0xCD4, 0xCD7, 0xCD8, 0xCD9, 0xCDA, 0xCDB, 0xCDC, 0xCDF, 0xCE4,
                    0xCE5, 0xCF0, 0xCF4, 0xCF5, 0xCF6, 0xCF7, 0xCF8, 0xCF9, 0xCFA, 0xCFB, 0xCFC, 0xCFD, 0xCFE, 0xCFF,
                ],
            ),
            (Script::Malayalam, 0xD00, &[0xD0D, 0xD11, 0xD45, 0xD49, 0xD50, 0xD51, 0xD52, 0xD53, 0xD64, 0xD65]),
            (
                Script::Oriya,
                0xB00,
                &[
                    0xB00, 0xB04, 0xB0D, 0xB0E, 0xB11, 0xB12, 0xB29, 0xB31, 0xB34, 0xB3A, 0xB3B, 0xB45, 0xB46, 0xB49, 0xB4A, 0xB4E, 0xB4F, 0xB50, 0xB51, 0xB52, 0xB53, 0xB54, 0xB58,
                    0xB59, 0xB5A, 0xB5B, 0xB5E, 0xB64, 0xB65, 0xB78, 0xB79, 0xB7A, 0xB7B, 0xB7C, 0xB7D, 0xB7E, 0xB7F,
                ],
            ),
        ];
        let letters: std::vec::Vec<char> = ('a'..='z').chain('A'..='Z').collect();
        for &(script, start, unassigned) in SCRIPTS {
            // Malayalam's U+0D3C is assigned, but as the circular virama,
            // not a nukta: no rule may make it. Oriya's U+0B35 (va) is
            // assigned but not written (`Script`'s doc).
            let never: &[u32] = match script {
                Script::Malayalam => &[0xD3C],
                Script::Oriya => &[0xB35],
                _ => &[],
            };
            // Every one or two letters, and every spelling of the tables
            // (the three-letter ones: chh, shh, ksh, RRi).
            let mut spellings = std::vec::Vec::new();
            for &a in &letters {
                spellings.push(std::format!("{a}"));
                for &b in &letters {
                    spellings.push(std::format!("{a}{b}"));
                }
            }
            let tables = VOWELS.iter().map(|v| v.0).chain(CONSONANTS.iter().map(|c| c.0)).chain(MARKS.iter().map(|m| m.0)).chain(script.own().iter().map(|o| o.0));
            spellings.extend(tables.map(std::string::String::from));
            for spelling in &spellings {
                for latin in [spelling.clone(), std::format!("k{spelling}"), std::format!("ka{spelling}")] {
                    for c in written(script, &latin).chars().filter(|c| !c.is_ascii_alphabetic()) {
                        let c = u32::from(c);
                        assert!((start..start + 0x80).contains(&c), "{script:?} {latin}: U+{c:04X} is not in its block");
                        assert!(!unassigned.contains(&c) && !never.contains(&c), "{script:?} {latin}: U+{c:04X} is no letter");
                    }
                }
            }
        }
    }

    #[test]
    fn the_new_indic_methods_are_named_and_end_a_sentence_as_written() {
        for (name, method, full_stop) in [
            (&b"bengali"[..], Method::Bengali, "।"),
            (b"bangla", Method::Bengali, "।"),
            (b"punjabi", Method::Gurmukhi, "।"),
            (b"gurmukhi", Method::Gurmukhi, "।"),
            (b"tamil", Method::Tamil, "."),
            (b"telugu", Method::Telugu, "."),
            (b"kannada", Method::Kannada, "."),
            (b"malayalam", Method::Malayalam, "."),
            (b"oriya", Method::Oriya, "।"),
            (b"odia", Method::Oriya, "।"),
        ] {
            assert_eq!(Method::from_name(name), Some(method));
            assert_eq!(Method::from_name(method.name().as_bytes()), Some(method));
            assert!(method.is_indic());
            let mut ime = Ime::new(method);
            for c in "ka".chars() {
                assert_eq!(ime.key(Key::Char(c)), Outcome::Shown);
            }
            assert_eq!(ime.candidate_count(), 0, "{method:?}: no candidates");
            assert!(!ime.preview().is_empty());
            assert_eq!(ime.key(Key::Char('.')), Outcome::Commit { composing: false });
            let committed = core::str::from_utf8(ime.committed()).unwrap();
            assert!(committed.ends_with(full_stop) && committed.chars().count() == 2, "{method:?}: {committed}");
        }
        assert!(!Method::Pinyin.is_indic() && !Method::Hangul.is_indic() && !Method::Kana.is_indic());
    }

    /// Tamil's longest commit: f is two letters (ஃப) for one typed, and
    /// a virama after each; what fits is committed whole, the space after.
    #[test]
    fn a_tamil_commit_too_long_is_cut_between_letters() {
        let mut ime = Ime::new(Method::Tamil);
        for _ in 0..LETTERS_MAX {
            ime.key(Key::Char('f'));
        }
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        let committed = core::str::from_utf8(ime.committed()).unwrap();
        assert!(committed.len() <= COMMIT_MAX && committed.ends_with(' '));
        let text = committed.strip_suffix(' ').unwrap();
        assert!(text.starts_with("ஃப்ஃப்") && text.ends_with("ப்"), "{committed}");
        assert!(!text.contains("்்"), "{committed}");
    }

    fn guj(latin: &str) -> std::string::String {
        let mut out = [0u8; COMMIT_MAX];
        let n = gujarati(latin, &mut out);
        std::string::String::from_utf8(out[..n].to_vec()).unwrap()
    }

    #[test]
    fn gujarati_by_itrans_spelling() {
        // The words of the shaping reference's Gujarati (ttf's
        // tests/shaping.txt), and Devanagari's own spellings moved.
        assert_eq!(guj("namaste"), "નમસ્તે");
        assert_eq!(guj("gujarAtI"), "ગુજરાતી");
        assert_eq!(guj("dharma"), "ધર્મ");
        assert_eq!(guj("strI"), "સ્ત્રી");
        assert_eq!(guj("shrI"), "શ્રી");
        assert_eq!(guj("draShTi"), "દ્રષ્ટિ");
        assert_eq!(guj("kSha"), "ક્ષ");
        assert_eq!(guj("saMskRRitam"), "સંસ્કૃતમ");
        assert_eq!(guj("duHkha"), "દુઃખ");
        assert_eq!(guj("auraiu"), "ઔરૈઉ");
        assert_eq!(guj("fa"), "ફ઼", "the nukta moves too: ફ and ઼");
        assert_eq!(guj("q"), "q", "not a spelling: kept");
        // Every letter the rules make is a Gujarati letter: none of the
        // block's unassigned places (Unicode 16's) - Devanagari letters
        // Gujarati lacks, such as the short e (U+090E), would land there.
        const UNASSIGNED: &[u32] = &[
            0xA80, 0xA84, 0xA8E, 0xA92, 0xAA9, 0xAB1, 0xAB4, 0xABA, 0xABB, 0xAC6, 0xACA, 0xACE, 0xACF, 0xAD1, 0xAD2, 0xAD3, 0xAD4, 0xAD5,
            0xAD6, 0xAD7, 0xAD8, 0xAD9, 0xADA, 0xADB, 0xADC, 0xADD, 0xADE, 0xADF, 0xAE4, 0xAE5, 0xAF2, 0xAF3, 0xAF4, 0xAF5, 0xAF6, 0xAF7, 0xAF8,
        ];
        let spellings = VOWELS.iter().map(|v| v.0).chain(CONSONANTS.iter().map(|c| c.0)).chain(MARKS.iter().map(|m| m.0));
        for spelling in spellings {
            // After a consonant too, for the vowel signs.
            for latin in [std::string::String::from(spelling), std::format!("k{spelling}")] {
                for c in guj(&latin).chars() {
                    assert!(('\u{0A80}'..='\u{0AFF}').contains(&c), "{latin}: {c:?} is not Gujarati");
                    assert!(!UNASSIGNED.contains(&u32::from(c)), "{latin}: U+{:04X} is no letter", u32::from(c));
                }
            }
        }
    }

    #[test]
    fn the_gujarati_method_commits_with_a_space_or_a_full_stop() {
        let mut ime = Ime::new(Method::Gujarati);
        assert_eq!(Method::from_name(b"gujarati"), Some(Method::Gujarati));
        assert_eq!(Method::Gujarati.name(), "gujarati");
        assert!(Method::Gujarati.is_indic() && Method::Devanagari.is_indic() && !Method::Kana.is_indic());
        assert_eq!(ime.key(Key::Char('1')), Outcome::Pass, "nothing composed: the window's");
        for c in "namaste".chars() {
            assert_eq!(ime.key(Key::Char(c)), Outcome::Shown);
        }
        assert_eq!((ime.composition(), ime.preview()), ("namaste", "નમસ્તે"));
        let mut shown = [EMPTY; CANDIDATES_MAX];
        assert_eq!(ime.candidates(&mut shown), 0, "no pinyin characters");
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "નમસ્તે ");
        for c in "gujarAtI".chars() {
            ime.key(Key::Char(c));
        }
        // A full stop, not Hindi's danda.
        assert_eq!(ime.key(Key::Char('.')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "ગુજરાતી.");
        for c in "abc".chars() {
            ime.key(Key::Char(c));
        }
        assert_eq!(ime.key(Key::Enter), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), b"abc", "Enter: the letters as they are");
        ime.key(Key::Char('k'));
        assert_eq!(ime.key(Key::Escape), Outcome::Closed);
        // A key that is no text: the Gujarati, then the key.
        let _ = typed(&mut ime, "ka");
        assert_eq!(ime.key(Key::Left), Outcome::CommitAndPass);
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "ક");
        // The worst spelling, "x" (ક્ષ, three letters for one), 24 times
        // is more than a commit holds (as in Devanagari): what fits is
        // committed, the text cut where the first piece did not fit -
        // ક્ષ and eleven ્ક્ષ (141 bytes), the next virama (144), and
        // the space; no second virama after the ક્ષ left out (bug 2).
        for _ in 0..LETTERS_MAX + 3 {
            ime.key(Key::Char('x'));
        }
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        let committed = core::str::from_utf8(ime.committed()).unwrap();
        let expected = std::format!("ક્ષ{}્ ", "્ક્ષ".repeat(11));
        assert_eq!(committed, expected);
        assert!(!committed.contains("્્"), "{committed}");
    }

    #[test]
    fn methods_are_named_in_order_once_and_pinyin_with_none() {
        let methods = Methods::from_names([&b"hangul"[..], b"japanese", b"korean"]).unwrap();
        assert_eq!(methods.all(), &[Method::Hangul, Method::Kana]);
        assert_eq!(methods.current(), Method::Hangul);
        assert!(methods.several());
        let none: [&[u8]; 0] = [];
        let alone = Methods::from_names(none).unwrap();
        assert_eq!((alone.all(), alone.current(), alone.several()), (&[Method::Pinyin][..], Method::Pinyin, false));
        assert_eq!(Methods::from_names([&b"pinyin"[..], b"klingon", b"kana"]), Err(&b"klingon"[..]));
        let every = Methods::from_names([
            &b"pinyin"[..],
            b"hindi",
            b"hangul",
            b"kana",
            b"devanagari",
            b"gujarati",
            b"bangla",
            b"punjabi",
            b"tamil",
            b"telugu",
            b"kannada",
            b"malayalam",
            b"odia",
        ])
        .unwrap();
        assert_eq!(every.all().len(), METHODS_MAX);
        assert_eq!(
            every.all(),
            &[
                Method::Pinyin,
                Method::Devanagari,
                Method::Hangul,
                Method::Kana,
                Method::Gujarati,
                Method::Bengali,
                Method::Gurmukhi,
                Method::Tamil,
                Method::Telugu,
                Method::Kannada,
                Method::Malayalam,
                Method::Oriya
            ]
        );
    }

    #[test]
    fn f8_turns_through_the_methods_and_back_to_the_first() {
        let mut methods = Methods::from_names([&b"pinyin"[..], b"devanagari", b"kana"]).unwrap();
        assert_eq!([methods.next(), methods.next(), methods.next(), methods.next()], [Method::Devanagari, Method::Kana, Method::Pinyin, Method::Devanagari]);
        // One method: next stays on it.
        let mut one = Methods::from_names([&b"hangul"[..]]).unwrap();
        assert_eq!(one.next(), Method::Hangul);
        assert_eq!(NEXT_METHOD, Key::Function(8));
        assert_eq!(key_of(b"\x1b[19~"), Some(NEXT_METHOD), "F8 as terminal_bytes sends it");
    }

    #[test]
    fn a_switch_commits_what_is_composed_and_starts_the_next_method_empty() {
        // What each method commits when turned from mid-word: as a key
        // that is no text would commit it (pinyin its letters).
        for (from, letters, committed) in [(Method::Pinyin, "ni", "ni"), (Method::Devanagari, "nam", "नम"), (Method::Hangul, "rk", "가"), (Method::Kana, "kan", "かん"), (Method::Gujarati, "nam", "નમ")] {
            for to in [Method::Pinyin, Method::Devanagari, Method::Hangul, Method::Kana, Method::Gujarati] {
                let mut ime = Ime::new(from);
                let _ = typed(&mut ime, letters);
                assert_eq!(ime.switch(to), Outcome::Commit { composing: false }, "{from:?} to {to:?}");
                assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), committed, "{from:?} to {to:?}");
                assert_eq!(ime.method(), to);
                assert!(!ime.composing() && ime.preview().is_empty() && ime.page() == 0, "{from:?} to {to:?}: nothing left");
            }
        }
        // Nothing composed: nothing committed, not even an older commit.
        let mut ime = Ime::new(Method::Devanagari);
        let _ = typed(&mut ime, "namaste");
        ime.key(Key::Char(' '));
        assert!(!ime.committed().is_empty());
        assert_eq!(ime.switch(Method::Kana), Outcome::Shown);
        assert!(ime.committed().is_empty());
    }

    #[test]
    fn after_a_switch_the_new_method_types_as_it_does_alone() {
        // `ime hangul kana`, as the boot test types it: 가, F8, か.
        let mut methods = Methods::from_names([&b"hangul"[..], b"kana"]).unwrap();
        let mut ime = Ime::new(methods.current());
        let _ = typed(&mut ime, "rk");
        assert_eq!(ime.switch(methods.next()), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "가".as_bytes());
        let _ = typed(&mut ime, "ka");
        assert_eq!(ime.preview(), "か");
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "か".as_bytes());
        // And back: Hangul again, with its own state, not kana's.
        assert_eq!(ime.switch(methods.next()), Outcome::Shown);
        let _ = typed(&mut ime, "gks");
        assert_eq!(ime.preview(), "한");
        // Pinyin after Devanagari: candidates again, page 0.
        let mut ime = Ime::new(Method::Devanagari);
        let _ = typed(&mut ime, "na");
        ime.switch(Method::Pinyin);
        let _ = typed(&mut ime, "ni");
        let mut out = [EMPTY; CANDIDATES_MAX];
        assert!(!ime.shown(&mut out).is_empty());
        assert_eq!(ime.page(), 0);
    }

    #[test]
    fn kana_offers_the_kanji_of_the_whole_reading_and_a_digit_commits_one() {
        let mut ime = Ime::new(Method::Kana);
        let _ = typed(&mut ime, "nihon");
        let mut out = [EMPTY; CANDIDATES_MAX];
        let shown: Vec<&str> = ime.shown(&mut out).iter().map(|c| c.text()).collect();
        assert_eq!(shown, ["日本"], "only the dictionary's word - not pinyin's 你 for its \"ni\"");
        assert_eq!(ime.key(Key::Char('1')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "日本".as_bytes());
        assert!(!ime.composing());
        // Three words for one reading; the third chosen.
        let _ = typed(&mut ime, "kami");
        assert_eq!(ime.key(Key::Char('3')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "神".as_bytes());
        // A digit past the words shown: the kana, then the digit, as ime-4.
        let _ = typed(&mut ime, "kami");
        assert_eq!(ime.key(Key::Char('5')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "かみ5".as_bytes());
        // No word: digits as before; space and Enter still the kana.
        let _ = typed(&mut ime, "nuno");
        assert_eq!(ime.key(Key::Char('1')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "ぬの1".as_bytes());
        let _ = typed(&mut ime, "nihongo");
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "にほんご".as_bytes());
        // A final n is ん for the reading: "kanji" and "hon".
        let _ = typed(&mut ime, "hon");
        assert_eq!(ime.key(Key::Char('1')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "本".as_bytes());
    }

    /// k234-ime-2: a composition whose whole reading is no word offers
    /// the words of its longest first part, standing for that part's
    /// letters; the rest stays composed, so a phrase converts a word at a
    /// time.
    #[test]
    fn kana_converts_a_phrase_a_word_at_a_time() {
        let mut ime = Ime::new(Method::Kana);
        let _ = typed(&mut ime, "watashiha");
        let mut out = [EMPTY; CANDIDATES_MAX];
        let shown: Vec<(&str, usize)> = ime.shown(&mut out).iter().map(|c| (c.text(), c.letters)).collect();
        assert_eq!(shown, [("私", 7)]);
        assert_eq!(ime.key(Key::Char('1')), Outcome::Commit { composing: true });
        assert_eq!(ime.committed(), "私".as_bytes());
        assert_eq!(ime.composition(), "ha");
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(ime.committed(), "は".as_bytes());
        // Two words in a row: 日本 then 人 (the longest first part with
        // a word is "nihon"; "nihonjinno" as a whole is none).
        let _ = typed(&mut ime, "nihonnohito");
        let shown: Vec<&str> = ime.shown(&mut out).iter().map(|c| c.text()).collect();
        assert_eq!(shown, ["日本"]);
        assert_eq!(ime.key(Key::Char('1')), Outcome::Commit { composing: true });
        assert_eq!(ime.composition(), "nohito");
        // Only where a kana ends: "kan|a" is not かな's first part, and
        // "kit|te" would leave a Latin t: no candidates for either.
        for letters in ["kanaxa", "kitte"] {
            let mut ime = Ime::new(Method::Kana);
            let _ = typed(&mut ime, letters);
            for c in ime.shown(&mut out) {
                let mut first = [0u8; COMMIT_MAX];
                let n = crate::kana::kana(&letters[..c.letters], true, false, &mut first);
                assert!(!first[..n].is_ascii(), "{letters}: {} for {:?}", c.text(), &letters[..c.letters]);
                assert!(!first[..n].iter().any(u8::is_ascii_alphabetic), "{letters}: {} for {:?}", c.text(), &letters[..c.letters]);
            }
        }
        let mut ime = Ime::new(Method::Kana);
        let _ = typed(&mut ime, "kana");
        assert!(ime.shown(&mut out).iter().all(|c| c.letters != 3), "かん is no first part of かな");
        assert_eq!(ime.key(Key::Escape), Outcome::Closed);
        // A whole word still offers only itself (ime-6's lists unchanged).
        let _ = typed(&mut ime, "nihon");
        let shown: Vec<&str> = ime.shown(&mut out).iter().map(|c| c.text()).collect();
        assert_eq!(shown, ["日本"]);
    }

    #[test]
    fn devanagari_and_hangul_show_no_pinyin_candidates() {
        // Bug 1 (ime-6): their letters were looked up as pinyin.
        for (method, letters) in [(Method::Devanagari, "nam"), (Method::Devanagari, "ri"), (Method::Hangul, "rk")] {
            let mut ime = Ime::new(method);
            let _ = typed(&mut ime, letters);
            let mut out = [EMPTY; CANDIDATES_MAX];
            assert!(ime.shown(&mut out).is_empty(), "{method:?} {letters}");
        }
        // Pinyin's own still there.
        let mut ime = Ime::new(Method::Pinyin);
        let _ = typed(&mut ime, "nan");
        let mut out = [EMPTY; CANDIDATES_MAX];
        assert_eq!(ime.shown(&mut out)[0].text(), "南");
    }

    /// A small dictionary, as `ime` gives one (k234-2).
    // Kept in a static, not leaked: Miri's leak check (bigendian-input)
    // counts leaked boxes, not what a static still holds.
    fn dictionary() -> &'static imedict::Dictionary<'static> {
        static DICTIONARY: std::sync::OnceLock<imedict::Dictionary<'static>> = std::sync::OnceLock::new();
        DICTIONARY.get_or_init(|| imedict::Dictionary::parse("imedict 1\n@pinyin\nzhong\t中忠钟\nzhuai\t拽\n@kana\nちゅう\t中虫\nなか\t中仲\n@hangul\n중\t中重衆\n").unwrap())
    }

    #[test]
    fn pinyin_offers_the_dictionarys_characters_after_its_own() {
        let mut ime = Ime::new(Method::Pinyin);
        typed(&mut ime, "zhuai");
        assert!(shown(&ime).is_empty(), "no built-in zhuai");
        ime.set_dictionary(dictionary());
        assert_eq!(shown(&ime), ["拽"]);
        assert!(matches!(ime.key(Key::Char('1')), Outcome::Commit { composing: false }));
        assert_eq!(ime.committed(), "拽".as_bytes());
        // Built-in first, the dictionary's after, none twice.
        typed(&mut ime, "zhong");
        assert_eq!(shown(&ime), ["中", "种", "忠", "钟"]);
        // A syllable then more letters: the syllable's characters stand
        // for its letters only.
        let mut ime = Ime::new(Method::Pinyin);
        ime.set_dictionary(dictionary());
        typed(&mut ime, "zhuaiz");
        assert!(matches!(ime.key(Key::Char(' ')), Outcome::Commit { composing: true }));
        assert_eq!((ime.committed(), ime.composition()), ("拽".as_bytes(), "z"));
    }

    #[test]
    fn kana_offers_single_kanji_and_pages_them() {
        let mut ime = Ime::new(Method::Kana);
        typed(&mut ime, "chuu");
        assert!(shown(&ime).is_empty());
        ime.set_dictionary(dictionary());
        assert_eq!(shown(&ime), ["中", "虫"]);
        assert!(matches!(ime.key(Key::Char('2')), Outcome::Commit { composing: false }));
        assert_eq!(ime.committed(), "虫".as_bytes());
        // Space still commits the kana.
        typed(&mut ime, "naka");
        assert_eq!(shown(&ime), ["中", "仲"]);
        assert!(matches!(ime.key(Key::Char(' ')), Outcome::Commit { .. }));
        assert_eq!(ime.committed(), "なか".as_bytes());
        // A digit with no candidate there: the kana, then the digit.
        typed(&mut ime, "naka");
        ime.key(Key::Char('9'));
        assert_eq!(ime.committed(), "なか9".as_bytes());
    }

    #[test]
    fn kana_pages_turn_when_there_are_more() {
        let many: String = (0x4E00u32..0x4E00 + 20).filter_map(char::from_u32).collect();
        static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        static D: std::sync::OnceLock<imedict::Dictionary<'static>> = std::sync::OnceLock::new();
        let text: &'static str = TEXT.get_or_init(|| format!("imedict 1\n@kana\nなか\t{many}\n"));
        let d: &'static imedict::Dictionary<'static> = D.get_or_init(|| imedict::Dictionary::parse(text).unwrap());
        let mut ime = Ime::new(Method::Kana);
        ime.set_dictionary(d);
        typed(&mut ime, "naka");
        let first = shown(&ime);
        assert_eq!(first.len(), PAGE);
        ime.key(Key::PageDown);
        assert_eq!(ime.page(), 1);
        ime.key(Key::Char('1'));
        // The first of the second page (the built-in words came first).
        let mut all = [EMPTY; CANDIDATES_MAX];
        let n = ime.candidates(&mut all);
        assert!(n == 0, "committed: nothing composed");
        let committed = core::str::from_utf8(ime.committed()).unwrap();
        assert!(!first.iter().any(|c| c == committed), "{committed} was on the first page");
        typed(&mut ime, "naka");
        ime.key(Key::PageDown);
        ime.key(Key::PageUp);
        assert_eq!(ime.page(), 0);
    }

    #[test]
    fn f9_offers_a_syllables_hanja() {
        let mut ime = Ime::new(Method::Hangul);
        // Without the dictionary F9 is a key that is no text, as before.
        typed(&mut ime, "wnd");
        assert_eq!(ime.preview(), "중");
        assert_eq!(ime.key(HANJA), Outcome::CommitAndPass);
        assert_eq!(ime.committed(), "중".as_bytes());
        ime.set_dictionary(dictionary());
        typed(&mut ime, "wnd");
        assert_eq!(ime.key(HANJA), Outcome::Shown);
        assert!(ime.hanja());
        assert_eq!(shown(&ime), ["中", "重", "衆"]);
        assert!(matches!(ime.key(Key::Char('3')), Outcome::Commit { composing: false }));
        assert_eq!(ime.committed(), "衆".as_bytes());
        assert!(!ime.hanja());
        // Escape goes back to the syllable; then space commits it.
        typed(&mut ime, "wnd");
        ime.key(HANJA);
        assert_eq!(ime.key(Key::Escape), Outcome::Shown);
        assert!(!ime.hanja() && shown(&ime).is_empty());
        assert!(matches!(ime.key(Key::Char(' ')), Outcome::Commit { .. }));
        assert_eq!(ime.committed(), "중 ".as_bytes());
        // A letter while offered: back to typing, the letter taken.
        typed(&mut ime, "wnd");
        ime.key(HANJA);
        ime.key(Key::Char('k'));
        assert!(!ime.hanja());
        // A syllable the dictionary does not have: F9 as before.
        let mut ime = Ime::new(Method::Hangul);
        ime.set_dictionary(dictionary());
        typed(&mut ime, "gks");
        assert_eq!(ime.key(HANJA), Outcome::CommitAndPass);
    }

    /// The real word dictionary (k234-k232-rest-1), read once.
    fn ipadic() -> &'static imedict::words::Words<'static> {
        static TEXT: std::sync::OnceLock<std::string::String> = std::sync::OnceLock::new();
        static WORDS: std::sync::OnceLock<imedict::words::Words<'static>> = std::sync::OnceLock::new();
        let text = TEXT.get_or_init(|| {
            // Made by `make ipadic-words` (tools/ipadic.sh), not kept in
            // the repository; IMEWORDS names another copy.
            let path = std::env::var("IMEWORDS").unwrap_or_else(|_| std::string::String::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../build/ipadic.imewords")));
            std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error} - run `make ipadic-words` first"))
        });
        WORDS.get_or_init(|| imedict::words::Words::parse(text).unwrap())
    }

    fn kana_with_words() -> Ime {
        let mut ime = Ime::new(Method::Kana);
        ime.set_dictionary(dictionary());
        ime.set_words(ipadic());
        assert!(ime.has_words());
        ime
    }

    #[test]
    fn kana_converts_a_sentence_phrase_by_phrase() {
        let mut ime = kana_with_words();
        typed(&mut ime, "watashihagakkouniikimasu");
        // The sentence cut into three phrases; the first marked.
        let (text, first) = ime.conversion().unwrap();
        assert_eq!((text.as_str(), &text[..first]), ("私は学校に行きます", "私は"));
        // The first phrase's candidates: its best words, other spellings
        // of 私 with は, then kana and katakana - each for "watashiha".
        let mut out = [EMPTY; CANDIDATES_MAX];
        let n = ime.candidates(&mut out);
        let all: Vec<(&str, usize)> = out[..n].iter().map(|c| (c.text(), c.letters)).collect();
        assert_eq!(all[0], ("私は", 9));
        assert!(all.contains(&("わたしは", 9)) && all.contains(&("ワタシハ", 9)) && all.contains(&("渡しは", 9)), "{all:?}");
        assert!(all.iter().all(|&(_, letters)| letters == 9));
        // 1 commits the phrase; the rest is cut again.
        assert_eq!(ime.key(Key::Char('1')), Outcome::Commit { composing: true });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "私は");
        assert_eq!(ime.composition(), "gakkouniikimasu");
        assert_eq!(shown(&ime)[0], "学校に");
        // Space commits all that is left, converted.
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "学校に行きます");
        // Enter is the kana as typed.
        typed(&mut ime, "nihongo");
        assert_eq!(ime.key(Key::Enter), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "にほんご");
    }

    #[test]
    fn kana_converts_only_whole_kana_and_keeps_the_rest() {
        let mut ime = kana_with_words();
        // "k" is not a kana yet: the conversion stops before it, and
        // space writes it as typed.
        typed(&mut ime, "mizuwok");
        assert_eq!(ime.conversion().unwrap().0, "水をk");
        let mut out = [EMPTY; CANDIDATES_MAX];
        let n = ime.candidates(&mut out);
        assert_eq!((out[0].text(), out[0].letters), ("水を", 6));
        assert!(out[..n].iter().all(|c| c.letters == 6));
        ime.key(Key::Escape);
        // A last n is ん once committed, as without the dictionary.
        typed(&mut ime, "hon");
        assert_eq!(ime.conversion().unwrap().0, "本");
        // One letter that is no kana: nothing to convert.
        ime.key(Key::Escape);
        typed(&mut ime, "k");
        assert_eq!(ime.conversion(), None);
        assert_eq!(ime.candidate_count(), 0);
    }

    #[test]
    fn a_long_sentence_commits_its_first_phrase_when_full() {
        let mut ime = kana_with_words();
        // 24 letters fill the composition; the 25th commits the first
        // phrase, converted, and keeps the rest.
        typed(&mut ime, "watashihagakkouniikimasu");
        assert_eq!(ime.composition().len(), LETTERS_MAX);
        assert_eq!(ime.key(Key::Char('y')), Outcome::Commit { composing: true });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "私は");
        assert_eq!(ime.composition(), "gakkouniikimasuy");
    }

    #[test]
    fn kana_sentences_convert_as_written() {
        // Sentences the cut gets right (the journal lists those it does
        // not: 今日 read as 教, して居ます's 鋳).
        for (latin, written) in [
            ("watashihagakkouniikimasu", "私は学校に行きます"),
            ("ashitatomodachitoeigawomimasu", "明日友達と映画を見ます"),
            ("konohonhatotemoomoshiroi", "この本はとても面白い"),
            ("densyagaekinitsuita", "電車が駅に付いた"),
            ("mizuwonomitai", "水を飲みたい"),
            ("ko-hi-wokudasai", "コーヒーをください"),
            ("nihongowobenkyou", "日本語を勉強"),
        ] {
            let mut ime = kana_with_words();
            let mut committed = std::string::String::new();
            for c in latin.chars() {
                if let Outcome::Commit { .. } = ime.key(Key::Char(c)) {
                    committed.push_str(core::str::from_utf8(ime.committed()).unwrap());
                }
            }
            ime.key(Key::Char(' '));
            committed.push_str(core::str::from_utf8(ime.committed()).unwrap());
            assert_eq!(committed, written, "{latin}");
        }
    }

    #[test]
    fn without_the_word_dictionary_kana_is_as_before() {
        let mut ime = Ime::new(Method::Kana);
        ime.set_dictionary(dictionary());
        typed(&mut ime, "watashiha");
        assert_eq!(ime.conversion(), None);
        assert_eq!(ime.key(Key::Char(' ')), Outcome::Commit { composing: false });
        assert_eq!(core::str::from_utf8(ime.committed()).unwrap(), "わたしは");
        // And the other methods never cut: pinyin with the words given.
        let mut pinyin = Ime::new(Method::Pinyin);
        pinyin.set_words(ipadic());
        typed(&mut pinyin, "nihao");
        assert_eq!(pinyin.conversion(), None);
        assert_eq!(shown(&pinyin)[0], "你好");
    }

    fn step(ime: &mut Ime, letters: &str, key: Key) -> std::string::String {
        typed(ime, letters);
        assert!(matches!(ime.key(key), Outcome::Commit { .. }), "{letters}");
        std::string::String::from(core::str::from_utf8(ime.committed()).unwrap())
    }

    /// gui64-test's kana steps, with the dictionary its disk has (Unihan's,
    /// not the words): what each key commits.
    #[test]
    fn gui64_test_s_kana_steps_commit_what_it_expects() {
        let mut ime = Ime::new(Method::Kana);
        ime.set_dictionary(dictionary());
        assert_eq!(step(&mut ime, "ka", Key::Enter), "か");
        assert_eq!(step(&mut ime, "nihon", Key::Char('1')), "日本");
        assert_eq!(step(&mut ime, "watashiha", Key::Char('1')), "私");
        assert_eq!(step(&mut ime, "", Key::Char(' ')), "は");
        assert_eq!(step(&mut ime, "chuu", Key::Char('1')), "中");
    }

    /// languages64-test's kana steps (k234-k232-rest-1), with the words
    /// its disk has: what each key commits.
    #[test]
    fn languages64_test_s_kana_steps_commit_what_it_expects() {
        let mut ime = kana_with_words();
        assert_eq!(step(&mut ime, "watashihagakkouniikimasu", Key::Char('1')), "私は");
        assert_eq!(step(&mut ime, "", Key::Char(' ')), "学校に行きます");
        // ちゅう alone is 宙 (IPAdic's 中 read so is a suffix); 中 is the
        // fifth candidate.
        typed(&mut ime, "chuu");
        assert_eq!(shown(&ime)[..5], ["宙", "駐", "注", "忠", "中"]);
        assert_eq!(step(&mut ime, "", Key::Char('5')), "中");
    }
}
