# ime-4: Japanese kana typed in romaji (K234)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-11: development only). Stacked on `ime-3`. Boot tests: for a night test.*

## What was missing

K234's input methods had pinyin (ime-1), Devanagari (ime-2) and Hangul (ime-3); Japanese was the last of the four scripts the item names. Every branch, the mailbox and docs/items were searched first (`git log --remotes=origin -G` for hiragana, katakana, romaji, kana): nothing had begun it.

The coordinator also asked that the `ime` program's key mapping, whose gaps were ime-3's bug 2, be made a pure function with a host test.

## What changed

- **`input::ime::key_of`** (moved out of the `ime` program, host-tested): which key a window's key bytes are. Enter, Backspace, Escape, Tab, a character of any layout (ü is text), the moving keys by their VT100 sequences (and the other spellings terminals use: `ESC O A`, `ESC [ 1 ~`), and anything else as a key that is no text: `Key::Unknown` with the first byte after any ESC, a control byte as itself (Ctrl+K is `Unknown(0x0b)`). Broken UTF-8 or two characters are never taken for text. `ime` now calls it.
- **`input::kana`** (new, host-tested): romaji to kana.
  - **The table:** Hepburn's spellings and the Kunrei and Nihon-shiki ones every Japanese input method also takes (shi and si, tsu and tu, fu and hu, ji and zi, zya and jya), the combined sounds (kya, sha, cha, ja, nya...), fa fi fe fo, thi dhi, vu, the small kana (xa or la ぁ, xya ゃ, xtu, ltu, xtsu っ, xwa ゎ), and `-` for ー. The longest spelling at each place wins.
  - **The rules:** a doubled consonant (but n) is a small っ before it; t before ch is っ (matcha まっちゃ); n is ん before a consonant other than y; "nn" is ん, and when a vowel or y follows it the second n begins the next kana, so both "konnichiha" and "konnnichiha" are こんにちは, and "onna" is おんな. An n at the very end is ん only when the composition is finished (`finished`): while typing it may still become な or にゃ, so it is shown as n. A letter that begins nothing stays Latin.
  - **Katakana** is the same kana moved up by 0x60 (`katakana`).
- **`Method::Kana`** (`kana`, `japanese`, `hiragana`): letters and `-` compose; the composition is shown as kana. Space or Enter commits the hiragana, with no space (Japanese has none); Ctrl+K commits it in katakana; `.` `,` `[` `]` are 。、「」, after the kana or alone; a digit or another sign commits the kana and then itself; Backspace takes back a letter; Escape gives it up, as Japanese input methods do; a key that is no text commits the kana and then goes on (ime-3's rule). Turned off with letters composed, the kana are committed, as Hangul's syllable is.
- **`ime`, the program:** `ime kana &`. Its window shows the kana as typed, and "space or Enter: …   Ctrl+K: katakana".

## Bugs

1. **A long sentence lost its letters past the 24th** (found by `the_kana_methods_words_are_in_the_disks_font`, before any boot).
   - **Evidence:** typing "watashihanihongowobenkyoushiteimasu." committed "わたしはにほんごをべんきょ。": every letter after the 24th was dropped without a word.
   - **Cause:** the composition holds `LETTERS_MAX` (24) letters, and pinyin's rule at the limit is to ignore more. Pinyin words are short and end at a candidate; a Japanese sentence has no spaces, so it is typed in one breath.
   - **Fix:** when the composition is full, the kana method commits the kana already whole - up to the last vowel or ー, after which a kana can't change - and keeps the rest, then takes the letter. Nothing is lost, and nothing half-typed is committed (an n, or a consonant on its way to a kana).
   - **Proof:** `kana_is_shown_as_typed_and_committed_in_hiragana_or_katakana` types the sentence and gets "わたしはにほんごをべんきょうしています。" exactly; 27 n's in a row stay bounded; the ttf test passes.
2. **My katakana test spelled the word without its last ー** ("konpyu-ta" for コンピューター): the test's mistake, fixed to "konpyu-ta-".

## Limits

- **No kanji:** a dictionary of readings to kanji (SKK's or Mozc's) is large; converting is a later step. Space commits the kana as they are.
- **Romaji only:** the JIS kana layout (a kana on each key) isn't typed; few use it, and it needs a Japanese keyboard's extra keys.
- **Half-width katakana** and full-width Latin aren't offered.
- **The key mapping is tested, its use in `ime` is not:** the program runs only on TheTaaJ (the night test).

## Testing note

- **Host:**
  - `cd input && cargo test`: 108 passed.
    - `input::kana`'s 5: words as a Japanese input method types them (こんにちは both ways, ありがとう, とうきょう, にほんご, かんじ, おんな, きって, まっちゃ, ざっし, しんぶん, らーめん, ふじさん, the Kunrei spellings, っ by xtsu and ltu); an n at the end waiting until finished (かn, かん, かny, かにゃ); katakana (コーヒー, コンピューター, ヴ); capitals and bounded output; every table spelling letters and every kana kana, none twice.
    - `a_windows_key_bytes_are_read_as_the_key_they_are`: every key `terminal_bytes` sends bytes for reads back as itself (19, with ü and €); the other terminals' spellings; Ctrl and Alt with the arrows, Alt+B and Ctrl+K are keys that are no text; empty, broken UTF-8 and two characters never text.
    - `kana_is_shown_as_typed_and_committed_in_hiragana_or_katakana`, and the kana method in `a_key_that_is_no_text_commits_then_passes_in_every_method` (13 keys) and its Escape case.
  - `cd ttf && cargo test --test ime_words`: 3 passed. The new `the_kana_methods_words_are_in_the_disks_font` types a sentence and コーヒー and checks every character, and every hiragana and katakana the method can type, is in the disk's CJK font.
  - `make user64` and `make unsafe-check` (x86_64 and AArch64): passed. `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test's ime step could start `ime kana`, turn it on over the terminal, type "konnichiha" and space, and require こんにちは in the terminal; then "ko-hi-" and Ctrl+K for コーヒー; then "ka" and Left, for か before the cursor's move. Not added tonight (development only).
