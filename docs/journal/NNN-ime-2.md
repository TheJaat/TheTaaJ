# ime-2: a second input method - Devanagari by transliteration, its words shaped as HarfBuzz shapes them (K234)

ime-1 made the input method's framework and its first method, pinyin. This is the second, on the same framework: Devanagari typed in Latin letters as ITRANS spells them - the way Hindi, Marathi, Nepali and Sanskrit are most often typed on a Latin keyboard. The disk has the Noto Sans Devanagari subset (K117), and the toolkit's text shapes it, so what the method commits joins as it does in print.

## What changed

- **`input::ime`:**
  - `Method::Devanagari`, named `devanagari` (or `hindi`);
  - `devanagari(latin, out)`: the rules, host-tested;
  - `Ime::preview()`: the composition in Devanagari, kept up to date on every key.
- **The rules:**
  - The longest spelling at each place wins: "kh" before "k", "aa" before "a", "RRi" before "R".
  - Capitals are their own letters: T ट, t त; A आ; Sh ष; N ण; M the anusvara; H the visarga.
  - A consonant after a consonant is joined by a virama (्), so the font's conjuncts and half forms form.
  - A vowel after a consonant is its vowel sign (the inherent "a" is none); elsewhere it is its own letter.
  - A consonant at the end keeps its inherent "a", as Hindi is written and its input methods do ("bhaarat" is भारत, not भारत्).
  - A letter that spells nothing is kept as it is.
- **Its keys:**
  - letters compose;
  - space commits the Devanagari and a space (an Indic method's word ends there; pinyin's space only chooses);
  - "." commits it and a danda (।);
  - Enter commits the letters as they are;
  - Backspace and Escape are as pinyin's.
- **`COMMIT_MAX`** is `6 * LETTERS_MAX + 4` (it was 64). A Devanagari character is three bytes, with a virama between consonants, so 24 letters can make up to 144 bytes. Nothing outside the crate used it.
- **The `ime` program:** `ime devanagari &`, or any method by its name (`Method::from_name`). Its window shows the letters, then `space: नमस्ते   Enter: namaste`, drawn by the toolkit's text (K117's fonts, shaped). The struct is `Composer`, no longer `Pinyin`.
- **Tests:**
  - **Host, `input`:** the rules on 13 words, among them नमस्ते, हिन्दी, धन्यवाद, कृष्ण, संस्कृतम, दुःख, क्षत्रिय and ज्ञान; and the method's keys (space, danda, Enter, Backspace, Escape, the longest composition).
  - **Host, `ttf/tests/ime_words.rs` (new; `input` a dev-dependency of `ttf`):** what the method commits for "namaste", "hindI" and "kShatriya" must be exactly the words in the shaping reference (`tests/shaping.txt`, HarfBuzz's output for the disk's font). It must shape to the very glyphs and positions HarfBuzz gives - the conjuncts स्त, न्द, क्ष, त्र, and the i sign before its cluster - with fewer glyphs than characters and none missing.
  - **Boot:** `gui-test.sh`'s last boot ends pinyin's input method (`kill 1`, its job) and starts `ime devanagari &`, which becomes the input method. Then "echo ", Ctrl+Space, "namaste", space: `[ime] committed "नमस्ते "`. Then Ctrl+Space and Enter: `[shell] line: "echo नमस्ते ..."`.

## Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The scheme | ITRANS (with common alternatives: ee, oo, c, w, x) | Inscript (the Indian keyboard layout): needs no method at all, only a layout - a different item. A phonetic dictionary (as Google's): data this lane does not have |
| The final consonant | Its inherent a kept | A virama shown (strict ITRANS): every Hindi word ending in a consonant would need a different spelling |
| Candidates | None: one result, shown as typed | A list as pinyin's: transliteration has one answer; the list is a dictionary's |
| The check of shaping | Against HarfBuzz's reference glyphs | Counting glyphs alone: a wrong conjunct would pass |

## Bugs

1. **A borrow of the preview buffer while reading the composition.**
   - **Evidence:** a compile error (E0502) in `Ime::key`.
   - **Cause:** `composition()` borrows the whole `Ime`.
   - **Fix:** the letters are copied first (24 bytes).
   - **Proof:** it builds; the tests pass.
2. **The test's own expectation was wrong, not the method.**
   - **Evidence:** "bhaara" was expected to be भारा.
   - **Cause:** its last "a" is the inherent one, so it is भार.
   - **Fix:** the expectation.
   - **Proof:** 93 tests pass in `input`.
3. **gui-test looked for the plain word in the shell's line.**
   - **Evidence:** the first full run's gui64-test said "the shell did not get "echo नमस्ते" from the Devanagari input method". Its log had `[ime] committed "नमस्ते "` and the shell had echoed नमस्ते, but the shell's line was logged as `[shell] line: "echo नमस\u{94d}त\u{947} "`.
   - **Cause:** the shell logs its line with Rust's `{:?}`, which escapes combining marks (the virama U+094D and the vowel sign E U+0947). The word reached the shell whole.
   - **Fix:** `gui-test.sh` looks for the escaped form the shell writes, with a comment saying why.
   - **Proof:** the logged line matches the new check, and the rerun of gui64-test passes (see Testing).

## Limits

- One input method at a time: the display keeps the first that asks (ime-1's design), so a second needs the first ended. Switching methods within one program is for later.
- No nukta letters but f (फ़) and z (ज़), and no candrabindu: ITRANS's rarer spellings.

## Testing note

- Host: `cd input && cargo test` (93), `cd ttf && cargo test --test ime_words`.
- Boots: see Testing notes.
