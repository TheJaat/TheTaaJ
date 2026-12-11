# ime-6: kanji for the Japanese method - a small dictionary, offered as numbered candidates (K234)

*Journal entry #NNN · MaK-WSL/desktop (Track F), 2026-12-11. Stacked on `ime-5`. Development only: its boot step is written for the night.*

## What was missing

- **The kana method typed no kanji.** ime-4's Limits: "No kanji: a dictionary of readings to kanji (SKK's or Mozc's) is large; converting is a later step." So Japanese came out all in kana: 日本語 was にほんご.
- **Searched first:** every branch's history (`git log --all --grep=kanji`) and the `input` and `user/src/bin` trees of every origin branch. Nothing was found: the only mentions are ime-4's "later step".

## What changed

- **`input::kanji`** (new):
  - `WORDS`: 151 everyday words by their reading in hiragana: people, time, places, nature, the body, things, numbers, and common verbs and adjectives.
  - A reading may have several words, offered in the dictionary's order, for example かみ: 紙, 髪, 神.
  - `words(reading, out)` gives them.
  - Its tests check that every reading is hiragana, that every word has a kanji, that no line is there twice, and that no reading has more words than a page (9).
- **`input::ime`:**
  - **`Ime::candidates` knows its method.**
    - Kana: the words whose reading is the whole composition. The reading is made with a last n as ん, so `hon` is ほん, 本. A word stands for all the letters.
    - Pinyin: as before.
    - Devanagari and Hangul: none (bug 1).
  - **The kana method's digits:** a digit of a word shown commits that word, as pinyin's digits do. A digit with no word to choose is still the kana and the digit, as in ime-4.
  - **Kept as they were:** space and Enter (the kana), F7 and Ctrl+K (katakana), and everything else ime-4 did.
- **`ime`:**
  - **The window:** with words offered, its second line is "1.日本  space: にほん". Without them it is the same as ime-4's line.
- **The boot step (`gui-test.sh`, `gui64-test`, on ime-5's):**
  - After か, "nihon" and 1 commit 日本.
  - Enter runs `echo 가か日本`.
  - Checked: `[ime] committed "日本"` and the shell's line.
- **Chapter 15:** the kana list's "No kanji yet" became what is there now, and a decision row was added, "Kanji for the kana method (ime-6)".

## Bugs

1. **Devanagari and Hangul showed pinyin's characters.**
   - **Evidence:** on ime-5's tree, a test that typed "nam" in Devanagari and asked what the window shows got `["那", "拿", "哪"]`, Chinese characters, before "space: नम". The test was run once against that code and not kept.
     - Hangul's letters can match pinyin's syllables the same way: its "r" keys against pinyin's "ri", "ren".
   - **Cause:** `Ime::candidates` looked the letters up in pinyin's tables whatever the method was. `ime`'s `draw` shows `shown()`'s candidates for every method.
     - Digits never chose them: Devanagari's and Hangul's digit keys commit their own text. So it was only what the window showed.
   - **Fix:** candidates by method. Devanagari and Hangul have none; what their letters stand for is their preview.
   - **Proof:** `devanagari_and_hangul_show_no_pinyin_candidates` ("nam", "ri", "rk": nothing shown), and pinyin's "nan" still offers 南 first.
2. **The kanji test's first sentence was typed as no one types it** (found by the test itself).
   - **Evidence:** "watashiha1..." committed "わたしは1".
   - **Cause:** a word is offered only when the whole composition is its reading, so the particle は must be committed apart from 私.
   - **Fix:** the test types as a user would: "watashi1ha nihongo1wo benkyou1shiteimasu.", with space committing the kana between the words.
   - **Proof:** it gives 私は日本語を勉強しています。.

## Limits

- **Whole-composition readings only:** there is no splitting of a phrase into words, and no grammar. "nihongowo" offers nothing; "nihongo", then 1, then "wo" does.
- **A small dictionary:** 151 words. A real dictionary (SKK's has about 300,000 readings) on the disk, read by `ime` outside the display, is the next step. `ime` already has the file service for it.
- **Space does not convert.** Japanese input methods convert on space. Here space keeps ime-4's meaning (the kana), because most readings have no word in so small a dictionary.
- **No learning:** the order is the dictionary's, not the user's last choice.

## Testing note

- **Host:**
  - `cd input && cargo test --target x86_64-unknown-linux-gnu`: 123 tests pass.
    - New: `kanji`'s 3; `kana_offers_the_kanji_of_the_whole_reading_and_a_digit_commits_one` (日本, the third of かみ, a digit past the words, no word, space, a last n); `devanagari_and_hangul_show_no_pinyin_candidates`.
  - `cd ttf && cargo test --target x86_64-unknown-linux-gnu --test ime_words`: 4 pass. New: `the_kanji_dictionarys_words_are_in_the_disks_font`. Every reading and every word of the dictionary is in `fonts/disk/NotoSansCJK-Regular.ttf`, and a sentence typed with the method gives 私は日本語を勉強しています。.
- **`user`:** `cargo check --release --bin ime` for x86-64 and AArch64: clean.
- **`gui-test.sh`:** `bash -n` passes.
- **For the night:** `make gui64-test`: its ime part ends with `echo 가か日本`.
