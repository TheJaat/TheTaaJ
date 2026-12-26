# k234-ime-2 (K234): six more Indian scripts, kana phrases a word at a time, Korean against Unicode's own algorithm, Bulgarian and Serbian

*Journal entry · MaK-WSL/desktop, 2026-12-25. On `k234-scripts-1` (e10784eec, unmerged). TheTaaJ: `input` (`ime.rs`: the Indic scripts and kana's phrase step; `hangul.rs`: a test; `lib.rs`: two layouts), `ttf`'s `ime_words` test, `user/src/bin/ime.rs`, `settings.rs`, `search.rs`, `shell.rs` (names and lists), chapter 15, K234's row. TheKernel: `gui-test.sh`'s input-method boot.*

## Why

K234 asked for five parts, in this order: Korean, Japanese, Chinese, the Indian scripts beyond Devanagari and Gujarati, and more layouts. Each was checked first against what is built (`git log --all -i --grep='K234\|ime-\|pinyin\|kana\|hangul\|layout'`, the journals of ime-1..6, k234-1, k234-2, layouts-2, layout-shown-1 and k234-scripts-1):

1. **Korean:** built (ime-3, entry 586): the two-set layout, Unicode's arithmetic, Backspace a jamo at a time, and F9's hanja (k234-2, 882). Not built: a test against Unicode's own algorithm and example. Added here.
2. **Japanese:** kana (ime-4, 587), kanji by numbered candidates (ime-6, 606), Unihan's single kanji and paging (k234-2). Left, per the row: phrase conversion. A first step is built here (a phrase a word at a time); a real segmenter is not.
3. **Chinese:** built (ime-1, 409; k234-2): pinyin, Unihan's 6,801 characters ordered by frequency, candidates in pages. Nothing left for this branch.
4. **Indian scripts:** Devanagari (ime-2) and Gujarati (k234-scripts-1) built. **Bengali, Gurmukhi, Tamil, Telugu, Kannada and Malayalam are built here.**
5. **Layouts:** 15 built. **Bulgarian and Serbian are built here.** Left: a fourth level for de, fr, uk, es, it; Greek polytonic.

No dictionary was added, so no new licence: the kanji and hanzi are k234-1's Unihan (the Unicode License V3, `imedict/data/LICENSE-unicode`) and ime-6's 151 words; the layouts come from xkeyboard-config, whose licence is Expat (MIT) (Debian's `xkb-data` copyright file; `bg`'s own header is Anton Zinoviev's permissive notice).

## What changed

### Six more Indian scripts (`input/src/ime.rs`)

- **`Script`** (new, public): Devanagari, Gujarati, Bengali, Gurmukhi, Tamil, Telugu, Kannada, Malayalam. `Method::script()` gives a method's; `is_indic` is now "has a script".
- **`transliterate(script, latin, out)`** replaces k234-scripts-1's `brahmic(latin, offset, out)`; `devanagari` and `gujarati` call it.
  - **A block offset.** Unicode laid every block out in ISCII's order, so a letter is Devanagari's moved: Bengali +0x80, Gurmukhi +0x100, Tamil +0x280, Telugu +0x300, Kannada +0x380, Malayalam +0x400.
  - **`Script::instead`**: the Devanagari letters a script has not, and what it writes. Found with Python's `unicodedata` (Unicode 16.0.0), by moving every letter the tables make and listing those that land on unassigned places:
    - Bengali: va (v, w) is ব, as ITRANS's Bengali has it; lla is ল.
    - Gurmukhi: ऋ is ਰਿ and its sign ੍ਰਿ (the reference's ਦ੍ਰਿ); sh and Sh are ਸ਼; lla ਲ਼. The nukta forms decomposed (ਸ + ਼), as the shaping reference spells ਸ਼੍ਰੀ: U+0A33 and U+0A36 are composition exclusions.
    - Tamil: one letter for each place of the stops (kh g gh are க, d dh th are த, b bh ph are ப...), no nukta, ऋ as ரு, and M as ம் (U+0B82 is only for Sanskrit in Tamil script).
    - Telugu: no nukta. U+0C3C is Unicode 14's, newer than the disk's Noto Sans Telugu, which has no glyph for it; so f and z are ఫ and జ.
    - Malayalam: no nukta. U+0D3C, where it would land, is assigned, but as the circular virama.
  - **`Script::own`**: spellings of the script's own, looked up before the common tables at each length.
    - The Dravidian four: e o the short vowels (ऎ ऒ in ISCII's order), E O the long ones, as Baraha's and Google's methods for these languages spell them. R is ऱ (ற റ ఱ ಱ).
    - Tamil and Malayalam: zh is ऴ (ழ ഴ).
    - Tamil: s ச (செல்வன் "selvan"), S ஸ, sh ஷ, f ஃப (the aytham before pa).
  - **Rules of their own:**
    - **Dravidian:** a consonant with no vowel typed after it takes a virama, at the end of a word too ("vaNakkam" வணக்கம்). Hindi, Bengali and Punjabi keep ime-2's rule: the inherent a stays at the end ("bhArat" ভারত).
    - **Tamil's two n's:** ந at the start of a word and before t th d dh (பந்து "pandhu"); ன elsewhere (பொன்னியின் "ponniyin", நான் "nAn").
    - **Bengali's y:** after a vowel য় (য and the nukta: আমায় "AmAy"); after a consonant or first, য (ব্যাংক "byAMk", যোগ "yoga").
    - **Gurmukhi:** consonants stand side by side (ਗੁਰਮੁਖੀ "gurmukhI"). Only ਰ and ਹ are joined under the one before (ਪ੍ਰ, ਪਰ੍ਹਾ): the two "pairin" letters Punjabi writes today. A doubled consonant is the addak ੱ before it (ਪੱਕਾ "pakkA"). M is the tippi ੰ after a consonant's own a, after ਿ ੁ ੂ and after ਅ ਇ ਉ ਊ (ਪੰਜਾਬੀ "paMjAbI", ਮੁੰਡਾ), and the bindi ਂ elsewhere (ਗਾਂ).
  - **Three more common spellings**, ITRANS's: L ळ (Marathi's, and Tamil ள, Malayalam ള...), NG ङ, JN ञ (ITRANS's ~N and ~n, spelt in letters, since only letters compose).
  - The "written whole or not at all, nothing after the first that does not fit" rule (k234-scripts-1's bug 2) now counts a piece's bytes after it is put in the script, since `instead` can make one letter two (ஃப).
- **Methods:** `bengali` (or `bangla`), `gurmukhi` (or `punjabi`), `tamil`, `telugu`, `kannada`, `malayalam`. `METHODS_MAX` is 11. `.` commits a danda in Bengali and Punjabi, as in Hindi, and a full stop in the Dravidian four, as in Gujarati.
- **`ime`:** its doc and its "no input method" line name them.
- **Oriya is not done:** its v and w are written two ways today (ବ, ୱ), a choice for its readers.

### Kana: a phrase a word at a time

- **`Ime::candidates`, kana:** when the whole composition's reading has no word (ime-6's or Unihan's single kanji), the longest first part that has one is offered, standing for that part's letters only. `watashiha` shows 1.私; 1 commits it and leaves `ha` composed; space commits は. So a sentence converts left to right, word by word, as pinyin's syllables do.
- **Only where a kana ends:** a part counts if its kana and the rest's, joined, are the whole's kana, and it has no Latin letter left. "kan|a" is かん and あ, not かな's first part; "kit|te" would leave a Latin t.
- **A whole word offers only itself,** as before: ime-6's lists (`nihon`: 1.日本) are unchanged.
- **Not built:** converting a sentence at once (a segmenter, a big dictionary: Mozc's or SKK's licences and size). The row keeps it.

### Korean, against Unicode's own algorithm (`input/src/hangul.rs`, test only)

- The Unicode Standard 16.0, section 3.12, "Conjoining Jamo Behavior": its worked example, U+D4DB 퓛 = ᄑ ᅱ ᆶ, typed as "vnlfg" and taken back by Backspace a jamo at a time (퓔 퓌 푸 ㅍ), the double vowel ㅟ and double final ㅀ each a key at a time; the standard's decomposition of U+D4DB (LIndex 17, VIndex 16, TIndex 15) checked against the tables' places.
- **Every one of the 11172 syllables** decomposed by the standard's arithmetic (SBase U+AC00, VCount 21, TCount 28), its jamo turned into the keys that type them (a double one as its two halves), typed, and composed back to itself.
- Nothing needed fixing: the composition was right.

### Bulgarian and Serbian (`input/src/lib.rs`)

- **Generated from xkb**, as layouts-2's and k234-scripts-1's: libxkbcommon 1.13.1 (through ctypes) compiled xkeyboard-config 2.46's layouts and was asked, key by key, which keysym and level plain, Shift, Mod5 (AltGr) and both give.
  - That generator was not in the tree, so it was written again. **It was first run on the existing layouts: it gave all 26 generated tables back, character for character** (ua and gr: four each; ru: two; se, pt, ch(de), us(colemak): four each). Only then were the new ones made.
  - Its rules are the earlier ones: a level given only by falling back to a lower one makes nothing; a dead key other than `compose`'s five makes nothing; and (as ua's left-out AltGr+`) a combining mark typed as a character makes nothing, since these tables read a mark as a dead key.
- **`bg`** (`Layout::Bg`, place 15): xkb's default `bg(bds)`, BDS 5237:2006. xkb's `bg` leaves the right Alt as `Alt_R` (its file asks maintainers not to include `level3(ralt_switch)`; the third and fourth levels are for those who choose the lv3 option), so it has no AltGr here, as Russian. Its ISO key is ѝ.
- **`rs`** (`Layout::Rs`, place 16): xkb's default `rs(basic)`, Cyrillic on QWERTZ, with `rs(cyrlevel3)` on AltGr and AltGr+Shift (€ £, ¶ ®, ← ¥, „ », “ «, [ ] { } @, and the dead ^ ` ´ on 3, 7, 9).
- Both make the US keys with Ctrl or Alt held (`latin_shortcuts`).
- **Every list:** the settings window's "Others" row (now nine buttons of 27 pixels, still more than two characters' 24, so the window keeps its size), `search`'s "keyboard bg" and "keyboard rs", the shell's `help display`, chapter 15.

## Bugs

1. **Three of my first test expectations were wrong**, not the code:
   - "gaDaBa" for Tamil: B spells nothing (Latin B kept); the test now types "gaDaba".
   - The phrase test's last step typed "nihon" onto a composition still holding "kana", so it saw "kananihon"; an Escape before it was missing.
   - Malayalam's "kozhi" first had a needless rewrite of the expected word; it is now "kOzhi", കോഴി, as the word is spelt.
2. **The first tippi rule missed the inherent a** (found by the first run of `gurmukhi_by_itrans_spelling`):
   - **Evidence:** "paMjAbI" gave "ਪ\u{a02}ਜਾਬੀ" (the bindi), where the reference has ਪੰਜਾਬੀ (U+0A70, the tippi).
   - **Cause:** the vowel before M was kept as the sign written, and the inherent a writes no sign, so it looked like no vowel at all.
   - **Fix:** the inherent a is kept as "अ", which the tippi's list has.
   - **Proof:** the test passes; with the old line back (mutant "tippi after inherent a lost") it fails.
3. **The exhaustive "every letter is its block's" test took 25 s** with every three-letter string (8 scripts x 3 contexts x 140,000). It now takes every one- and two-letter string and every spelling of the tables (the only three-letter ones: chh, shh, ksh, RRi), in 0.25 s for the whole module.
4. **The generator's first run did not give the existing tables back** (two differences, both in my generator):
   - the ISO key (evdev 86) made nothing: I copied the US table for keys whose US character is NUL, and the US table has none there;
   - the keypad and ua's combining acute appeared on AltGr.
   - **Fix:** which keys are characters is now by key code (the four rows and the ISO key), not by the US table; a combining mark makes nothing.
   - **Proof:** then all 26 tables came back unchanged, before the two new layouts were made.

## Tests

- **`cd input && cargo test --lib`: 231 pass** (220 on k234-scripts-1). New:
  - `bengali_by_itrans_spelling`: the shaping reference's Bengali words (বাংলা আমার সোনার ভাষা প্রেম কর্ম শ্রী রবীন্দ্রনাথ জ্ঞান ব্যাংক কি কৌ), v w and L, y three ways, the inherent a kept.
  - `gurmukhi_by_itrans_spelling`: ਪੰਜਾਬੀ ਗੁਰਮੁਖੀ ਪ੍ਰ ਸਤਿ ਸ਼੍ਰੀ ਧੰਨਵਾਦ ਪੱਕਾ ਦ੍ਰਿ ਕਿ, the tippi and bindi four ways, ਪਰ੍ਹਾ, Sh, RRi, L, a doubled consonant at the end.
  - `tamil_by_itrans_spelling`: தமிழ் வணக்கம் செல்வன் பொன்னியின் கொ கோ கௌ கை க்ஷ் க்ஷ ஸ்ரீ தெ; the two n's; the stops; f, M, RRi, R, L; a letter that spells nothing.
  - `telugu_kannada_and_malayalam_by_itrans_spelling`: the reference's words of all three (తెలుగు నమస్కారం, ಕನ್ನಡ ಕರ್ನಾಟಕ, മലയാളം ന്റ...), E and O, a last virama, the nukta dropped in Malayalam and Telugu and kept in Kannada, zh, and Devanagari's "zh" unchanged (ज़्ह).
  - `every_script_s_letters_are_its_own`: every letter any spelling makes - first in a word, after a consonant, after a vowel - is in its script's block and on none of the block's places Unicode 16 leaves unassigned (Malayalam's circular virama excluded too).
  - `the_new_indic_methods_are_named_and_end_a_sentence_as_written`: the names, `is_indic`, no candidates, a preview, the danda or full stop.
  - `a_tamil_commit_too_long_is_cut_between_letters`: 24 f's (ஃப், two letters and a virama each) commit what fits, whole, with no double virama.
  - `kana_converts_a_phrase_a_word_at_a_time`: 私 then は; 日本 of "nihonnohito" leaving "nohito"; no part that is not a whole kana ("kanaxa", "kitte", "kana"); a whole word offers only itself.
  - `unicode_s_composition_and_decomposition` (hangul): above.
  - `bulgarian_types_its_letters_and_has_no_altgr`, `serbian_types_its_letters_and_xkb_s_third_and_fourth_levels`: the rows, Shift, (rs) AltGr and AltGr+Shift, the dead keys, a sentence each ("Здравей, свят", "Здраво, свете"), Ctrl-C.
  - Changed: the list of every method holds eleven; the list of layouts seventeen, at their places.
- **`cd ttf && cargo test --test ime_words`: 6 pass** (5). New: `the_other_indic_methods_words_shape_as_harfbuzz_shapes_them` - 52 words of the shaping reference (`tests/shaping.txt`, HarfBuzz 15.0.0 on the disk's Noto fonts), 8-10 a script, typed by the methods: each is the reference's very characters and shapes to its glyphs and advances, no glyph missing. Then every character any one- or two-letter spelling makes, in four contexts, is in the script's disk font (K117's subsets keep each script's whole block: nothing to extend).
- **Hand mutants: 21 tried, 21 caught** (each applied, `cargo test --lib` run, the file restored and compared): Bengali's va kept; Tamil's n always ன; no addak; never the tippi; no final virama; Telugu and Kannada without the short e; Malayalam's nukta kept; no Bengali য়; Gurmukhi joining every cluster; kana parts anywhere; kana parts after whole words; Tamil's anusvara kept; Kannada's offset Telugu's; the tippi's inherent a lost; "bangla" unknown; Punjabi's full stop; bg with AltGr; rs without a fourth level; bg without Latin shortcuts; ш and щ swapped; ㅟ made of the wrong pair.
- **clippy** (`cd input && cargo clippy --all-targets`): the same 10 older warnings as on k234-scripts-1, none in new code.
- **`make user64` and `make user-aarch64`:** built, no warnings.
- **Boot: `gui64-test`** (its input-method boot, `gui-test.sh`): `ime hangul kana tamil &` in place of `ime hangul kana &`, and after 衆 the keys "gksrnr" (한, then 국 as "rk" begins 가), "watashiha" 1 (私) and space (は), F8 to Tamil, "vaNakkam" and space (வணக்கம்); the shell must get `echo 衆한국가か日本私は中வணக்கம் `. **Passed, the first boot** (2026-12-25, under KVM, `flock /tmp/taaj-test64.lock nice -n 19 make gui64-test`, all three of its boots). Its `build/gui64.log.ime` has, in order: `[ime] hangul in window 10: Ctrl+Space to turn it on, F8 for kana tamil`, `committed "衆"`, `"한"`, `"국"`, `"가" before turning to kana`, `"か"`, `"日本"`, `"私"`, `"は"`, `"中"`, `tamil now`, `committed "வணக்கம் "`, and `[shell] line: "echo 衆한국가か日本私は中வணக\u{bcd}கம\u{bcd} "` (Rust's `{:?}` escapes the Tamil virama, U+0BCD).

## The goals

| Goal | Kept, and how |
|---|---|
| The microkernel's line | Nothing in the kernel: rules and tables in the display's `input` crate and the `ime` program |
| Correctness | Each script's words are HarfBuzz's reference words, shaped to its glyphs; every letter any spelling makes checked against Unicode 16's blocks and the disk's fonts; Hangul round-tripped through all 11172 syllables by the standard's own arithmetic; layouts generated by a generator that first gave back every earlier table; 21 hand mutants, all caught |
| Security | Nothing new crosses a boundary: a method is chosen by name from a fixed list, a layout by `Layout::ALL.get`; commits stay within `COMMIT_MAX` (the cut tested) |
| Speed | Indic: one more table lookup a spelling; kana: at most 23 extra kana conversions of a 24-letter composition, only when the whole has no word |

## What is still missing

- **Japanese:** converting a sentence at once (a segmenter and a dictionary of hundreds of thousands of readings: Mozc's or SKK's, their licences and size to weigh).
- **Oriya** by ITRANS (its v and w written two ways); Bengali's khanda ta (ৎ, "utsab" উৎসব gives উত্সব).
- **Tamil:** an explicit spelling for ந mid-word (ஸ்ரீநிவாசன்: "n" there is ன).
- **Gurmukhi:** ਯ and ਵ joined under (archaic; typed with an explicit a they stand apart).
- **Layouts:** a fourth level for de, fr, uk, es, it; Greek polytonic; Serbian Latin (`rs(latin)`) and Bulgarian phonetic; Bulgarian's third and fourth levels (xkb gives them only with the lv3 option).

## Testing note

- Host: `cd input && cargo test --lib` (231), `cd ttf && cargo test --test ime_words` (6); `make user64`, `make user-aarch64`.
- Boot: `flock /tmp/taaj-test64.lock make gui64-test`; its input-method boot's log is `build/gui64.log.ime`.
- **By hand** (`make run64`):
  1. `ime tamil bengali punjabi &`, then `echo `, Ctrl+Space, `vaNakkam`, space: வணக்கம்; F8, `bAMlA`, space: বাংলা; F8, `paMjAbI`, `.`: ਪੰਜਾਬੀ and a danda; Ctrl+Space, Enter.
  2. `ime kana &`, Ctrl+Space, `watashiha`: the window shows 1.私; 1, then space: 私は.
  3. `ime hangul &`, Ctrl+Space, `vnlfg`: 퓛; Backspace four times: 퓔 퓌 푸 ㅍ.
  4. `display layout bg`, the keys labelled P O , D (Shift on P): Здра; `display layout rs`, right Alt+E: €, right Alt+Shift+E: £. Alt+Shift alone: us and back.
