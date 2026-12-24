# k234-scripts-1 (M8, K234): Greek and Ukrainian keyboards, xkb's fourth level, Gujarati input

*Journal entry · MaK-WSL/desktop, 2026-12-24. On `m8-1` (6b3970017). TheTaaJ: `input` (the layouts, the decoder's fourth level and dead keys, the Gujarati method), `ttf`'s `ime_words` test, `user/src/bin/ime.rs`, `settings.rs`, `search.rs`, `shell.rs` (lists and help), chapter 15, K234's row. No kernel change. Not booted: a full test was running on the machine, so only host tests, capped to one CPU.*

## Why

K234's row listed what was left after layouts-2 and the IMEs: "other Indic scripts, Japanese phrases, xkb level 4, Greek/Cyrillic" (Russian was already in, from layouts-2). This branch does three of them, in this order:

1. **xkb's fourth level**, AltGr with Shift. The decoder had three levels: AltGr+Shift was AltGr alone.
2. **Greek and Ukrainian.** Both need the fourth level to be whole: Greek keeps Φ ϱ ‰ ¹ there, Ukrainian its capital Ј Ё Ў and ₴.
3. **One more Indic script.** Gujarati, because its Unicode block is laid out as Devanagari's, letter for letter. So ime-2's rules serve it unchanged, with nothing new to get wrong.

Japanese phrase conversion is not done here (see the end).

## What changed

- **The fourth level** (`input/src/lib.rs`).
  - `Layout::tables` gives a fourth table, AltGr+Shift's, or None.
  - Seven layouts have one: the five of layouts-2 (colemak, se, fi, pt, ch), whose AltGr is already xkb's whole third level, and the two new ones.
  - The first five (de, fr, uk, es, it) keep their hand-picked subset of AltGr and get no fourth level. Their AltGr+Shift is AltGr alone, as before; a test checks German's.
  - **Caps Lock on the third and fourth levels** works as on the first two. Where the fourth is the third's capital (ä Ä, ј Ј), Caps Lock flips them; elsewhere it does nothing. This is xkb's `FOUR_LEVEL_ALPHABETIC` and `_SEMIALPHABETIC`.
    - Checked against libxkbcommon with Lock set, on the 301 keys of the seven layouts that have a third or fourth level: 270 agree.
    - Of the 31 that differ, one is Ukrainian's combining acute, left out (below). The other 30 are xkb upper-casing a lone letter by its own rule (AltGr's đ is Đ and µ is Μ under Caps Lock even with no Đ on the key), or Colemak's semi-alphabetic keys keeping the capital with Shift too.
    - The decoder's rule is the one it already had for the first two levels: a key whose Shift is its capital.
- **The tables come from xkb, generated as layouts-2's were.**
  - libxkbcommon 1.13.1 compiled xkeyboard-config 2.46's `gr(basic)`, `ua` (its default, `unicode`), `us(colemak)`, `se(basic)`, `fi`, `pt(basic)` and `ch(de)`. Then, key by key, it was asked which keysym and level Shift, Mod5 (AltGr) and both give.
  - A level xkb gives only by falling back to a lower one makes nothing. So does a dead key other than `compose`'s five (ring, caron, macron, iota, psili...).
  - The generator was first run on the existing layouts. It gave layouts-2's 15 tables back character for character (se, colemak, pt, ch: plain, Shift, AltGr; ru: plain, Shift; fi: AltGr). Then it made the 13 new ones. All 28 match the source.
- **Greek, `gr`** (`Layout::Gr`, place 13).
  - `gr(simple)`'s letters: `;` on Q, ς on W, « » on the ISO key.
  - The key right of Λ is the dead **tonos**, Shift's the dead **dialytika**. AltGr and AltGr+Shift give xkb's third and fourth levels: archaic letters ϛ ϝ ϟ ϡ, signs € ® § © ‰ ¹ ½, arrows.
  - `compose` knows the Greek pairs from X11's Compose (en_US and el_GR): the tonos on α ε η ι ο υ ω and their capitals, the dialytika on ι υ Ι Υ.
  - **Both marks together**, in either order, then ι or υ make ΐ or ΰ, and then a space ΅ (`<dead_acute> <dead_diaeresis> <Greek_iota>` and the reverse).
    - The decoder now keeps the mark before the last one (`Decoder::dead_before`).
    - With the tonos and dialytika both waiting, it tries `DIALYTIKA_TONOS` (U+0344, an internal mark never in a table) first.
    - For any other base the newer mark wins, as it always did, so Spanish's ´ ¨ u is still ü. X11 would give ǘ, which `compose` does not know.
  - A tonos alone with a space gives ´, the same mark the Latin layouts use; a Greek X11 locale gives ΄ (U+0384).
- **Ukrainian, `ua`** (`Layout::Ua`, place 14).
  - `ua(legacy)`'s ЙЦУКЕН with ї і є, ґ on the backslash key, `'` left of 1 (ʼ U+02BC with Shift).
  - AltGr and AltGr+Shift: other Slavic Cyrillic (ё ъ ы э, ј џ ў љ њ ђ ћ), ₴ on AltGr+Shift+3, — – ≠ ± « » „ “.
  - **Left out:** AltGr+` is xkb's U+0301, a combining acute typed as a character (a stress mark). In these tables a combining mark is a dead key, so it makes nothing; AltGr+Shift+` is `~` as xkb has it.
- **Greek and Ukrainian keep Ctrl and Alt** (`Layout::latin_shortcuts`), as Russian does. Ctrl+ψ is Ctrl-C and Alt+α is ESC a. AltGr alone keeps their third level, since AltGr is not Alt.
- **Every list of layouts:**
  - the settings window's "Others" row adds `gr` and `ua` (values 13, 14). Seven buttons of 37 pixels hold two characters of 12, so the window keeps its size;
  - `search` adds "keyboard gr" and "keyboard ua" (`SETTINGS` is 41 long);
  - the shell's `help display` adds them; `display layout` with no name lists `Layout::ALL`, as before;
  - chapter 15 has the layouts, the fourth level, the dead-key fix, and two rows in the design table.
- **Gujarati by transliteration** (`input/src/ime.rs`): `Method::Gujarati`, `ime gujarati &`.
  - `gujarati(latin, out)` is ime-2's `devanagari` with every letter of the Devanagari block moved 0x180 on (क U+0915 → ક U+0A95; the virama and the nukta move too). Both are now `brahmic(latin, offset, out)`.
  - A host test checks every spelling in the tables, alone and after a consonant, against the Gujarati block's unassigned places (Unicode 16): none lands there. Python's `unicodedata` gave the same answer before the test was written: all 57 code points the tables use have a GUJARATI letter 0x180 on. Bengali lacks व, which is why it is not done the same way here.
  - `Method::is_indic` (Devanagari, Gujarati) chooses the rules, the preview, no pinyin candidates, and the `ime` window's line.
  - `.` commits a full stop, as Gujarati is written today, where Devanagari's commits a danda.
  - `METHODS_MAX` is 5.
  - `ime`'s usage line names it.

## Bugs

1. **A letter let go took a dead key's mark** (pre-existing since desktop-5; found while building Greek's two marks).
   - **Evidence:** the first run of `greek_types_its_letters_and_tonos_and_dialytika` gave "ϊύ¨" for tonos+dialytika+ι, dialytika+tonos+υ, tonos+dialytika+space, where "ΐΰ΅" was asked for.
   - **Cause:** `Decoder::character` runs for a key's up as well as its down. A dead key's up set the mark again, so the "mark before" was always the same mark. A letter's up ran `self.dead.take()`. So rolled-over typing (a down, ´ down and up, a up, e down) lost the mark at a's up, and the e came out plain on German, Spanish or any layout with dead keys.
   - **Fix:** `character` takes `pressed`. An up names its character and changes no dead-key state.
   - **Proof:** `a_letter_let_go_after_a_dead_key_leaves_the_mark` (German: a, ´ down/up, a up, e makes "aé"; ´ ´ space e makes "´e") and the Greek test pass. With the `if !pressed` block removed, both fail (mutant 1 below).
2. **An Indic commit too long ended in a stray virama** (pre-existing since ime-2, in `devanagari`; found by the Gujarati test's longest composition).
   - **Evidence:** 24 x's (ક્ષ each) then space committed text ending `"ક્ષ" + "્" + "્" + " "`: two viramas in a row, 148 bytes. A probe print in the test showed it.
   - **Cause:** each piece (a letter, a virama) is written whole or not at all. After one letter did not fit, a later, shorter virama still did, joining nothing that was typed.
   - **Fix:** once a piece does not fit, nothing after it is written (`full` in `brahmic`). The commit is then ક્ષ, eleven ્ક્ષ, one virama (144 bytes), and the space.
   - **Proof:** the Gujarati test asks for exactly that text, and `devanagari_by_itrans_spelling` asks that 24 x's hold no "््". With the `full ||` taken out, the tests fail (ime mutant 10).
3. **Two first runs of my own tests were wrong**, not the code. Colemak's Caps Lock is a Backspace, so a Caps Lock test of AltGr on Colemak typed nothing; it is now on Portuguese. And `search`'s `SETTINGS` array kept its old length, which the first `cargo check` refused.

## Tests

- `cd input && cargo test`: **220 pass** (211 on m8-1). New, in `lib.rs`:
  - `greek_types_its_letters_and_tonos_and_dialytika`:
    - the three rows, Shift, Caps Lock on ς;
    - the tonos on all seven vowels and two capitals, the dialytika on ι and Υ;
    - ΐ ΰ ΅ from both marks in either order, both then α (the newer mark), ´ alone, a mark on κ dropped;
    - AltGr's £ € € ® § © « ―, its dead tilde on α dropped, AltGr+Shift's ¹ ‰ ϱ Φ …, its dead macron nothing;
    - Ctrl-C, ESC a, Alt+Shift to US.
  - `a_greek_sentence_typed_comes_out_whole`: "Καλημέρα κόσμε!" key by key, as a Greek keyboard is printed. The decoder gives the sentence back, and `keyboard::Keyboard` gives its UTF-8 bytes through Linux key codes.
  - `ukrainian_types_its_letters_and_xkb_s_third_and_fourth_levels`:
    - the rows, Shift's Ї І Є Ґ ʼ № ; ? `,`;
    - Caps Lock;
    - AltGr's ј ё ы § — ≠ « \ and AltGr+Shift's Ј Ё Ы ₴ – ± „ |;
    - Caps Lock swapping ј and Ј but not § and ₴;
    - AltGr+` nothing, AltGr+Shift+` ~;
    - Ctrl-C.
  - `a_ukrainian_sentence_typed_comes_out_whole`: "Привіт, м'ята ґанок їжака є", both ways as the Greek one.
  - `altgr_with_shift_is_xkb_s_fourth_level`:
    - se's ² Ω ẞ ¦, fi's ” Q Ə, pt's and ch's ⅛ Ω Æ, colemak's Ä Ñ ¥ ÷;
    - Caps Lock on pt's æ/Æ and @/⅛;
    - Sweden's dead ring nothing;
    - German's AltGr+Shift still @ €;
    - AltGr+Shift never Alt+Shift's switch.
  - `a_letter_let_go_after_a_dead_key_leaves_the_mark` (bug 1).
  - `greek_and_cyrillic_marks_compose`: `compose`'s Greek pairs, U+0344, the Latin ý ÿ unchanged.
- New, in `ime.rs`:
  - `gujarati_by_itrans_spelling`:
    - the seven words of the shaping reference's Gujarati (નમસ્તે ગુજરાતી ધર્મ સ્ત્રી શ્રી દ્રષ્ટિ ક્ષ), સંસ્કૃતમ, દુઃખ, ઔરૈઉ;
    - the nukta moved (ફ઼), q kept;
    - every spelling clear of the block's unassigned places.
  - `the_gujarati_method_commits_with_a_space_or_a_full_stop`:
    - the name, `is_indic`, the preview, no candidates;
    - space, `.` as a full stop, Enter as the letters, Escape;
    - Left as CommitAndPass;
    - the longest commit exactly (bug 2).
  - Changed: the method list holds five, in order (`methods_are_named_in_order_once_and_pinyin_with_none`); the switch test turns to and from Gujarati; `devanagari_by_itrans_spelling` asks for no "््" (bug 2).
- `cd ttf && cargo test --test ime_words`: **5 pass** (4 before). New: `the_gujarati_methods_words_shape_as_harfbuzz_shapes_them`. The seven words typed must be the shaping reference's words (`tests/shaping.txt`, HarfBuzz 15.0.0 on the disk's Noto Sans Gujarati) and shape to its glyphs and advances, with no missing glyph.
- **Hand mutants**, each applied, `cargo test --lib` run, the file restored (`cmp` checked):
  - **layouts, 14 tried, 14 caught:**
    - the up's guard removed (bug 1);
    - Caps Lock ignored on levels 3-4;
    - no fourth level;
    - Greek, then Ukrainian, without `latin_shortcuts`;
    - ε and ρ swapped in `GR_PLAIN`;
    - ΐ and ΰ swapped;
    - only one order of the two marks;
    - ώ lost from `compose`;
    - ₴ made §;
    - ґ and ' swapped;
    - Greek's fourth table on Ukrainian;
    - Colemak's fourth table None;
    - `ALL` with Gr twice.
  - **Gujarati, 10 tried, 10 caught** (one by the compiler):
    - the offset 0x100;
    - a danda for Gujarati's `.`;
    - Gujarati not `is_indic`;
    - Gujarati left out of the no-candidates arm (refused by the compiler: a non-exhaustive match);
    - `indic` giving Devanagari for Gujarati;
    - the nukta not moved;
    - the name unknown;
    - `METHODS_MAX` 4;
    - pieces written letter by letter;
    - bug 2 back.
    - The last three were first missed. `METHODS_MAX` 4 passed because the test compared the list's length with `METHODS_MAX` itself. Writing letter by letter passed because the test asked only for Gujarati characters, and the bug-2 revert likewise. The tests now ask for the exact list and the exact commit, and catch them.
- **Fonts:** a cmap read of the built-in `fonts/DejaVuSansMono.ttf` and `DejaVuSans.ttf` (a short Python reader).
  - Every character of the 13 new tables, and every letter `compose` now makes, is in DejaVu Sans Mono, except three on fourth levels: Ϗ (Greek AltGr+Shift+7), ẞ (capital sharp s: colemak, se, fi, pt, ch) and 🄯 (Swedish AltGr+Shift+C).
  - Those three are typed and sent as they should be, but the terminal has no glyph for them.
- **clippy:**
  - `cd input && cargo clippy --all-targets`: no warning in `lib.rs` or the new code. The 10 it gives are older, in `access.rs`, `discipline.rs`, `kanji.rs`, `touch.rs` and `ime.rs`'s doc list and `Methods::next`.
  - `cd ttf && cargo clippy --test ime_words`: none in the test.
- **Builds:** `cd user && RUSTC_BOOTSTRAP=1 cargo check --release` of `display`, `shell`, `search`, `settings` and `ime`, for x86_64 (the hard-float target) and `aarch64-unknown-none`: no errors, no warnings.
- Everything ran under `systemd-run --user --scope -p CPUQuota=100% -p MemoryMax=3G nice -n 19`, `-j 1`, beside a full test on the same machine. **Not booted.**

## What is still missing

- **A fourth level for de, fr, uk, es, it.** Their AltGr is a subset chosen by hand. Giving them xkb's whole third and fourth levels is the generator's work, but it changes what their AltGr types today.
- **Bulgarian and Serbian**: tables only, the same way.
- **Greek's polytonic layout** (breathings, iota subscript, perispomeni) needs dead keys `compose` has no letters for. The tonos with a space is ´, not ΄ (U+0384).
- **Caps Lock on the third and fourth levels** differs from xkb on 30 keys of 301: xkb upper-cases lone letters (đ Đ, µ Μ) and keeps Colemak's capitals with Shift.
- **Ukrainian's AltGr+`** (a combining acute as a character) makes nothing. Typing a combining mark would need the tables to tell a mark that waits from one that is typed.
- **Three fourth-level characters have no glyph** in the built-in fonts: Ϗ, ẞ, 🄯.
- **Other Indic scripts.**
  - Bengali, Gurmukhi, Oriya: their blocks have gaps where Devanagari has letters (Bengali has no व; ITRANS writes v and b as ব), so each needs a table of its own differences, not a plain move.
  - Tamil, Telugu, Kannada, Malayalam need their own spellings (Tamil's short e and o, its few consonants).
  - The shaper and the disk's fonts already cover all of them.
- **Japanese phrase conversion** (a whole sentence of kana to kanji). This needs a dictionary of hundreds of thousands of readings and a segmenter. ime-6's 151 words are what there is.

## The goals

| Goal | Kept, and how |
|---|---|
| The microkernel's line | Nothing in the kernel: tables and rules in the display's `input` crate and the `ime` program |
| Correctness | Every table generated from xkb's own files, and the generator checked by giving the existing 15 back exactly; Greek's composition from X11's Compose; Gujarati shaped against HarfBuzz's reference; 24 hand mutants, all caught; two older bugs found and fixed |
| Security | Nothing new crosses a boundary: the layout is chosen through the display's `LAYOUT` setting as before (its value bounded by `Layout::ALL.get`), the method by name |
| Speed | The same lookup per key (`chars().nth` on 87 characters, one more table when AltGr and Shift are both down) |

## Testing note

- Host: `cd input && cargo test` (220), `cd ttf && cargo test --test ime_words` (5); `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bin display --bin shell --bin search --bin settings --bin ime`, and again with `--target aarch64-unknown-none`.
- **By hand on a booted system** (`make run64`, a US-printed keyboard):
  1. `display layout gr`; the panel shows `gr`. Type the keys labelled `Kalhm;era k;osme` (Shift on K), then Enter: the shell echoes `Καλημέρα κόσμε` (`;` before e and o is the tonos). Type `;` then Shift+`;` then `i`: ΐ. Hold Ctrl and press C at an empty prompt: a new prompt (Ctrl-C). Right Alt+E: €; right Alt+Shift+F: Φ.
  2. Alt+Shift alone: the panel shows `us` and the display logs `[display] layout: gr -> us (Alt+Shift)`; Alt+Shift again, `gr`.
  3. `display layout ua`, type the keys labelled `Ghbdsn` then Enter: `Привіт`. The key left of 1 is `'`, the backslash key ґ. Right Alt+Shift+3: ₴; Caps Lock on, right Alt+Q: Ј.
  4. `display layout se`, right Alt+Shift+Q: Ω; `display layout de`, right Alt+Shift+Q: still @.
  5. In the settings window, Tab to "gr" and "ua" in the "Others" row and press Enter: `[display] keyboard layout: gr` (and ua).
  6. `ime gujarati &`, then in the shell `echo `, Ctrl+Space, `namaste`, space: `[ime] committed "નમસ્તે "`, the word joined as printed (સ્ત one conjunct); `gujarAtI` then `.`: ગુજરાતી with a full stop. Ctrl+Space, Enter: the shell's line has both.
- **For a night test:** gui-test's layout step could add `display layout gr`, the keys `Kalhm;era`, and require `[shell] line: "Καλημέρα"`. Its ime step could start `ime gujarati` after devanagari's, as ime-5 does for hangul and kana, and require `[ime] committed "નમસ્તે "`.
