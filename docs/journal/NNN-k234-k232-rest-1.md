# k234-k232-rest-1 (K234, K232): Japanese sentences, Oriya, xkb's whole AltGr for the first five; the full-screen terminal at its monitor's scale

*Journal entry · TheJat-WSL, 2026-12-25. Handed over by MaK-WSL (mails 583, 584). On `k234-ime-2` (5fff0d0bd / TheKernel 23e1e4f7), with `desktop-k232-2` (290105779 / TheKernel e6cbf2f1) merged in; `main` (831046758 / e5ffca9b) was already in both; later `gui64-stall-1` (ebe6c8084 / TheKernel 951ae2c3, MaK-WSL's mail 594: the stricter gui-test) merged in both, gui-test.sh merging cleanly with this branch's steps. TheTaaJ: `input` (`ime.rs`, `lib.rs`), `imedict` (`words.rs`, a test, the word file and its licence), `tools/mkimewords`, `tools/ipadic.sh`, `tools/xkb-tables.py`, `tools/put-fonts.sh`, `tools/shaping-reference.py`, `ttf`'s shaping reference and `ime_words` test, `user/src/bin/ime.rs`, `display.rs`, `bochs.rs`, `gui/src/screen.rs` (its doc), the Makefile, chapter 15, the K234 and K232 rows. TheKernel: `gui-test.sh`, `screen-test.sh`, `compose-bench.sh`.*

## Why

The rest of two rows, by MaK-WSL's hand-over. Step 0, what was built already (the journals of k234-ime-2, desktop-k232-1 and desktop-k232-2, and the K234 and K232 rows):

1. **Japanese:** kana (ime-4), 151 everyday words (ime-6), Unihan's single kanji (k234-2), a phrase a word at a time, left to right, the longest first part (k234-ime-2). Left: a sentence converted at once - a segmenter and a dictionary with costs. **Built here.**
2. **Indian scripts:** Devanagari, Gujarati and k234-ime-2's six. Left: Oriya ("its v and w are written two ways today"). **Built here.**
3. **Layouts:** the first five (de, fr, uk, es, it) kept a hand-picked subset of AltGr and no fourth level; every later layout is generated from xkb. **Generated here, with the generator kept in the tree** (k234-ime-2 wrote it again and did not commit it).
4. **K232:** a scale per monitor by hand (desktop-k232-1), by the dpi (desktop-k232-2). Left, by desktop-k232-2's "What is next": the full-screen terminal still sized by the size rule; the standard VGA tells no size; composebench64's gpu-2560 boot doubled by hand but never booted. **All three done here.**

No window event, display message or abi number was needed: the terminal is fitted with the existing `Event::Resize`.

## What changed

### Japanese sentences (`imedict::words`, `input::ime`)

- **The dictionary: IPAdic 2.7.0** (mecab-ipadic-2.7.0-20070801), MeCab's standard Japanese dictionary. Its licence (ICOT's, then NAIST's: use, copy, change and give away, the notice kept) is in `imedict/data/LICENSE-ipadic`, its COPYING as ASCII (two stray 0xF7 bytes in the original). `tools/ipadic.sh` downloads Debian's copy of the original tarball, checks its SHA-256 (b62f527d...3523), converts EUC-JP to UTF-8, checks the licence against the kept one and runs `tools/mkimewords`.
  - Rejected: Mozc's dictionary (larger and tuned for input, but its data mixes sources and licences); SKK's (readings only - no costs to choose a cut by).
- **`tools/mkimewords`** (a host crate, three unit tests) makes `build/ipadic.imewords` (6.1 MiB, 88533 readings; `make ipadic-words`, which the disks and host tests needing it depend on - not kept in the repository since the review, below):
  - Left out: names, organisations, proper nouns other than places, symbols; places other than countries unless common (cost under 6000); a surface with a kanji not Jōyō (unihan.imedict's kana section) or not in the disk's CJK font.
  - Kana-only verbs and adjectives only for the lemmas people write in kana (いる ある する なる できる ...); their kanji forms (居る 有る 為る 成る ...) and katakana surfaces cost 3000 more, as do two rare lemmas (逝く, 鋳る) - IPAdic's costs are for reading text, where 居ます is as likely as います.
  - IPAdic's 1316 x 1316 connection matrix clustered to 500 x 500 classes (k-means, a fixed seed, xorshift; context 0, the sentence's ends, kept alone): seven times smaller, the same cuts on the test sentences (192 and 320 classes cut them worse). Made twice: the same bytes.
- **`imedict::words::Words`** reads the "imewords 1" format strictly (out of order, a class out of range, a short or wide matrix row, a missing section, a bad flag: refused). `cut_preferring` is MeCab's lowest-cost path: every way to split the reading at the given stops, word costs plus connection costs, at most 24 words a reading (`PER_READING`), a kana no word covers one stop on at unk.def's hiragana cost. `phrases` groups the pieces into bunsetsu: a phrase begins at a word that does not attach (particles, auxiliaries, suffixes and non-independent verbs and adjectives attach; an unknown kana attaches).
- **The method** (`Ime::set_words`, `cut`, `conversion`, `phrase_candidates`):
  - Stops only where the kana of the first letters is clean - the whole's beginning, no Latin left - so only kana already whole are converted; an n or a consonant at the end stays.
  - ime-6's everyday words are preferred (cost at most 3000) where they stand alone: にほん is 日本, not 二本, and 本 the counter is not.
  - **Space** commits the whole conversion; **Enter** the kana. The candidates are the first phrase's: its best text, the other words of its head's reading, ime-6's, Unihan's single kanji (each with the phrase's tail), hiragana, katakana. A digit commits that phrase and leaves the rest composed. A full composition commits its first phrase's best text.
  - `Candidate` holds its text (a fixed buffer, cut at a char boundary), no longer a `&'static str`.
- **`ime`** loads `fonts/ime/ipadic.imewords` (8 MiB at most, one allocation of its size) at the kana method's first key (`[ime] words: 88533 readings`), and shows " space: [first]rest".

### Oriya (`input::ime`)

- `ime oriya` (or `odia`), `Script::Oriya` at +0x200 from Devanagari.
- v is ବ (U+0B35 ଵ is in Unicode but in no Oriya text, keyboard or the disk's font), w ୱ, R and Rh ଡ଼ ଢ଼ (the nukta decomposed, as HarfBuzz's reference spells them).
- y is ଯ first in a word and ୟ after: the ya-phala of ବିଦ୍ୟା is the virama and ୟ, which HarfBuzz forms into the ya-phala glyph; with ଯ it is a plain conjunct.
- `.` commits a danda.
- The shaping reference (`tools/shaping-reference.py`, uharfbuzz 0.57.0 / HarfBuzz 15.0.0) has six Oriya words; `ttf`'s `ime_words` test shapes 15.

### The first five layouts (`input/src/lib.rs`, `tools/xkb-tables.py`)

- `tools/xkb-tables.py LAYOUT[(VARIANT)]...` prints the Rust tables from the host's xkeyboard-config (2.46) through libxkbcommon (1.13.1, ctypes); `--check input/src/lib.rs` makes every generated table again and fails on a difference. Before any change it gave all 26 earlier tables back exactly.
- de, fr, gb, es, it: AltGr is xkb's whole third level, AltGr+Shift its fourth (new `*_ALTGR_SHIFT` tables). French Shift+² is ~, as xkb's TLDE.
- A test quotes each symbols file's lines (de's @ ſ \ µ and Ω ẞ ¿ º; fr's æ ~ µ and Æ ⅛ º ~; uk's € ß and ¼ ẞ â; es's ñ a ⅛; it's @ [ € and { ¢; Caps Lock on fr's AltGr+A: Æ æ).

### K232's rest

- **The terminal at its monitor's scale** (`display.rs`, `fit_terminal`): the terminal knows only the framebuffer and sizes its window by the size rule. When the first monitor's part of the desktop changes (`use_layout`: hot-plug, the dpi told, `display scale`), and when its window opens on a desktop the size rule does not describe (bug 6), the display moves it to where `gui::terminal::place` puts it on the first monitor's part of the desktop and, if its size differs, asks for that size (`ask_size`, `Event::Resize` - answered as any resize, its text wrapped again). No wider or taller than a window may be (2048). Logged `[display] the terminal's window fitted to a WxH desktop: ...`. When the terminal has the new size the window manager is told every window again (bug 7).
- **No size known:** the rule is written in `gui::screen`'s doc. ramfb has no EDID; the standard VGA's EDID is always an emulator's (QEMU's millimetres are the mode at 100 dpi, whatever the host's monitor), so a dpi from it would describe no screen. Both keep the size rule (`Physical::Unknown`). `bochs` logs `its size, WxH mm, is an emulator's: the display keeps the size rule`.
- **composebench64's gpu-2560** now checks the scale 1 from QEMU's 100 dpi and the bench's 1280x720 desktop doubled by hand.

## Bugs

1. **にほん was 二本.**
   - **Evidence:** the first conversion test: `nihon` space gave 二本.
   - **Cause:** IPAdic files 日本 (ニホン, cost 11395) under places, which the first filter left out; then ime-6's preference first reached 本 the counter too.
   - **Fix:** countries and common places kept; only words that do not attach preferred, their cost clamped to 3000, not lowered by it.
   - **Proof:** `kana_sentences_convert_as_written` and the gui64 steps test pass; mutants 0 and 4 below are caught.
2. **Katakana and kanji of kana verbs won** (ホン, アリガトウ, 居ます), and 逝った, 鋳ます: IPAdic's costs are an analyser's. **Fix:** the 3000 penalties above. **Proof:** the sentence tests.
3. **Oriya's ya-phala written as ଯ** at first. **Evidence:** HarfBuzz's reference for ବିଦ୍ୟା uses ୟ (its glyph 211, the ya-phala). **Fix:** ୟ after the first letter. **Proof:** `oriya_by_itrans_spelling`; mutant 5.
4. **gui64-test's disk had no room** for the 6.1 MiB words: `put: no free blocks`. **Fix:** its disk 48 MiB (`GUI64_DISK_BLOCKS`). **Proof:** the boot below. (Undone after the review: the words are languages64-test's now, gui64's disk 32 MiB again - review item 2.)
5. **A terminal fitted to a 2560-wide monitor at scale 1 would ask past SIZE_MAX** (141 columns of 18 pixels, 2550): found reading the diff before the boot - `Window::resize` refuses past 2048 and the terminal would have stayed at its old size. **Fix:** columns and rows cut to what fits in 2048, still centred. **Proof:** screen64-test's two-monitor boot below: `fitted to a 2560x1440 desktop: 2040x1252 at (259, 136), 169x62 cells`.
6. **A terminal started again lost the size its user gave it.**
   - **Evidence:** gui64-test's first boot under the merged test: `FAIL: the wallpaper was not drawn, or not taken away (K231)` - 98041 desk pixels changed, under its 100000. The log: window 7, the terminal started again with its kept 80x30 (972x612), then `the terminal's window fitted to a 1024x768 desktop: 984x632 ..., 81x31 cells` - bigger, covering more of the desk.
   - **Cause:** `fit_terminal` ran whenever the terminal's window opened, also where the size rule was right (the standard VGA), so a kept size was thrown away; and on every `use_layout`, also a layout told again as it was.
   - **Fix:** on opening only where the first monitor's part is not `gui::screen::desktop` of the framebuffer; in `use_layout` only when that part changed.
   - **Proof:** gui64-test passed (wallpaper: 125393 desk pixels changed, 0 left after); screen64-test's fits still made.
7. **Alt+Tab passed the fitted terminal by** (composebench64's gpu-2560).
   - **Evidence:** `FAIL: gpu-2560: the bench did not run on a 2560x1440 screen with four windows`; after `display scale 2 0` the log has `key for the window manager: Cycle`, `focus: window 2 "counter"` - "display bench compose" typed into counter.
   - **Cause:** `use_layout`'s Hello told the window manager the terminal at its size fitted for the 2560x1440 desktop (2040x1252) just after the desktop became 1280x720; the manager's copy (`Desktop::open`) refused it as too big, so it had no window 1 and its cycle went 4 -> 2. A window bigger than a desktop made smaller is refused there in general (desktop-k232-1 keeps windows' sizes across scales); only the terminal is made that big by this branch.
   - **Fix:** when the terminal answers a fit, the display sends Hello again (`terminal_refit`), now that it fits.
   - **Proof:** `composebench64-test COMPOSE_BOOTS=gpu-2560` passed: `Cycle`, `focus: window 1 "terminal"`, the bench on the 1280x720 desktop doubled.

## Bugs found by review

The branch's independent review (TheJat-WSL's reviewer, before push) found no blocking bug; these seven changes were asked for and made in new commits:

1. **The 6.4 MB word file was committed.** It would have been the repository's largest file, and every tuning of mkimewords another 6 MB of history. **Fix:** removed from the tree; `make ipadic-words` makes `build/ipadic.imewords` from the pinned download (tools/ipadic.sh takes the output path, writes it beside and moves it, and unsets MKIMEWORDS_CLASSES); kernel64-test (the host tests), languages64-test and aarch64-languages-test depend on it; put-fonts.sh takes it from build/ (or IMEWORDS) and leaves it out, saying so, where it was not made; the host tests read it there and say to run `make ipadic-words` when it is missing. **Proof:** the made file is byte for byte the one committed before (md5 a10c7a52...); the host tests pass on it.
2. **gui64's disk grew to 48 MiB for it.** **Fix:** back to TEST_DISK_BLOCKS, the words not put there; gui64-test's kana steps are k234-ime-2's again (watashiha 1 私, space は, chuu 1 中) with a check that no words were read; the sentence steps (私は, 学校に行きます, chuu 5 中, the `[ime] words` line) moved to languages64-test, whose disk has the words (`ime` added to it). The disk-size comments were stale ("24 MiB" for gui64's 32, "16" and "20 MiB" for languages' 32): written as they are.
3. **The words were read at the first key whenever kana was held** (a 14 MB peak: a vector doubling, then copied to fit; and a pause for a Korean typist who never turns to kana). **Fix:** read at the kana method's first key (`look_for_words`), into one allocation of the file's size (`stat` first) kept as it is (`String::leak`, no copy to fit). **Proof:** languages64-test's `[ime] words` line comes after `ime kana`'s first key; gui64's ime, which never finds the file, starts as before.
4. **`cut_preferring` trusted its stops to rise** (`to - from` would wrap) and **`get` read a reading's whole line**, however long a replaced file made it. **Fix:** stops that do not rise cut nothing; a line of more than LINE_WORDS_MAX (128; IPAdic's longest has 90) is refused by `parse`, and `get` reads no more. **Proof:** `stops_that_do_not_rise_cut_nothing`, `a_line_of_too_many_words_is_refused`.
5. **A terminal started again on two monitors always refitted** - the open-time test compared the first monitor with the size rule of the whole framebuffer, two monitors wide. **Fix:** fitted on opening when its window is not inside the first monitor's part, or when that monitor is at another scale than the size rule gives its own pixels and the window is the size the rule made; a size its user gave it, that fits, is kept.
6. **Oriya could not write ଯ after a word's first letter** (ସୂର୍ଯ୍ୟ, କାର୍ଯ୍ୟ, ଶଯ୍ୟା). **Fix:** Y is ଯ anywhere ("sUrYya", "kArYya", "shaYyA"). **Proof:** `oriya_by_itrans_spelling`, with the code points of ସୂର୍ଯ୍ୟ.
7. **Whether the fitted terminal is sharp** was not said. It is not: the terminal does not declare `scales` (`Window::scales`), so the display asks it for the logical size and shows its pixels at the monitor's scale - at scale 2 doubled, never a buffer past 2048 (the cap is on the logical size).

### The second review

It found the lazy load, the bounds, the refit and Oriya's Y right, and one real bug, fixed with four small items in a new commit:

8. **`make coverage` (in test64) ran input's tests without the word file.** On a fresh tree, or racing its build, six tests panicked "run `make ipadic-words` first" (seen again by hand with the file moved away). **Fix:** `coverage` and `coverage-raise` depend on `$(IPADIC_WORDS)` (the fuzz targets read no file; no make target runs mutants). **Proof:** the file moved away, `make coverage` made it again (md5 a10c7a52..., the same) and ran input's tests: 97.3 % of lines, above its floor. `make coverage` as a whole still says FAILED, for `heap` alone: 98.4 % under its floor of 99 - not this branch's (heap is unchanged here since its base; malloc-large-1's, which came with desktop-k232-2, moved it), for MaK-WSL.
9. **The run disks** (`run-disk`, `run-aarch64-disk`, `riscv64-disk`) and `repro-disks` put the words only if made: now they depend on them, so the disk tested by hand has them, and the repro disks do not race the build. `aarch64-languages-test` depends on them only where its boot runs (HAVE_A64=yes).
10. **The word rule's inputs** now include what mkimewords reads or is built from: fonts/disk/NotoSansCJK-Regular.ttf, imedict/src/lib.rs, the ttf crate's sources, mkimewords' Cargo.lock.
11. **`Words::parse`:** a side of `@matrix` past 2048 classes (`CLASSES_MAX`; IPAdic has 1316 contexts) is refused and the matrix reserved once at its size; a surface with a control character (C0, DEL, C1) is refused, so a replaced dictionary cannot commit escape bytes. **Proof:** `a_matrix_past_classes_max_is_refused`, `a_surface_with_a_control_character_is_refused` (ESC [2J, BEL, DEL, CSI, NUL).
12. **The network:** on a fresh tree `kernel64-test`, `coverage`, `languages64-test` and the run disks need deb.debian.org once (12 MB, mecab-ipadic's tarball, checked against the SHA-256 in tools/ipadic.sh, kept in host-tools/ipadic after), as the ports' downloads do.

## Tests

On the host:

- `cd input && cargo test --lib`: 244 pass. New: `kana_converts_a_sentence_phrase_by_phrase`, `kana_converts_only_whole_kana_and_keeps_the_rest`, `a_long_sentence_commits_its_first_phrase_when_full`, `kana_sentences_convert_as_written` (私は学校に行きます, 明日友達と映画を見ます, この本はとても面白い, 電車が駅に付いた, 水を飲みたい, コーヒーをください, 日本語を勉強), `without_the_word_dictionary_kana_is_as_before`, `gui64_test_s_kana_steps_commit_what_it_expects`, `oriya_by_itrans_spelling`, `the_first_five_have_xkb_s_whole_altgr_and_fourth_level`; Oriya in the every-letter and named-methods tests.
- `cd imedict && cargo test`: 9 unit tests (the format refused in each way, the cut, phrases) and `tests/ipadic.rs` (the real file's sentences, its known misses written down).
- `cd tools/mkimewords && cargo test`: 3 pass.
- `cd ttf && cargo test --release`: passes (the shaping reference with Oriya; `ime_words`' Oriya words in the font).
- `python3 tools/xkb-tables.py --check input/src/lib.rs`: "every table as xkb makes it".
- **Hand mutants,** each alone on a copy of the crates (`build/mut`), the crate's tests run, then put back - **13, all caught:** a preferred word that attaches preferred; the sentence's end costing nothing; an unknown kana beginning a phrase; one word a reading; the preferred cost not clamped; Oriya's y rule reversed; Oriya's v not ବ; Oriya's `.` a full stop; space committing the kana; a full composition committing no phrase; a stop where Latin is left; de's fourth level lost; it's AltGr changed.
- `make user64`: no warnings.

Boots (x86_64 under KVM), one at a time through the boot slot:

- `gui64-test` (under gui64-stall-1's stricter test): failed once (bug 6), then passed. Its input-method boot: `[ime] words: 88533 readings`, `[ime] committed "私は"`, `[ime] committed "学校に行きます"`, `[ime] committed "ଓଡ଼ିଆ "`, and the shell's `echo 衆한국가か日本私は学校に行きます中வணக\u{bcd}கம\u{bcd} ଓଡ\u{b3c}\u{b3f}ଆ `; its first boot `[display] keyboard layout: de`, `[shell] line: "echo @€"` (AltGr+Q, AltGr+E), US back by `displaz lazout us`. (Its first attempt before that, on 32 MiB: bug 4.)
- `screen64-test`: passed, twice (after bug 6's fix, and again after bug 7's). The 2560x1600 VGA: `[bochs] its size, 650x406 mm, is an emulator's: the display keeps the size rule`, the terminal still at (21, 82). The two-output GPU: `the terminal's window fitted to a 2560x1440 desktop: 2040x1252 at (259, 136), 169x62 cells`, `[term] window 1: now 169x62`; after `display scale 2 0`, `fitted to a 1280x720 desktop: 1236x592 at (21, 76), 102x29 cells`, `now 102x29`.
- `composebench64-test COMPOSE_BOOTS=gpu-2560` (the doubling by hand, first booted): failed once (bug 7), then passed - `output 0: 2560x1440, 650x365 mm, 100 dpi: scale 1`, then the bench on `a 2560x1440 screen, the desktop 1280x720 (each pixel 2x2), 4 windows`; solid, the whole screen: median 3242 us; translucent, the whole screen: median 3130 us (KVM, a loaded host: a dozen other boots queued). The other five screens of the bench were not run here (unchanged by this branch).
- `aarch64-gui-test`: passed (ramfb: the size rule, as before).
- `boot64-test`, `quickboot64-test`: passed.
- **After the review's changes** (1fcc28a51 / TheKernel 3e92fa06), one at a time: `make ipadic-words` (md5 a10c7a52..., the bytes of the file removed); host tests input 245 (`gui64_test_s_kana_steps_commit_what_it_expects` without the words, `languages64_test_s_kana_steps_commit_what_it_expects` with them), imedict 11 + 2. Boots all passed:
  - `gui64-test` on its 32 MiB disk: `[ime] no fonts/ime/ipadic.imewords (no such file or directory): kana converts a word at a time`, `committed "私"`, `committed "は"`, the shell's `echo 衆한국가か日本私は中வணக\u{bcd}கம\u{bcd} ଓଡ\u{b3c}\u{b3f}ଆ `; wallpaper 125393 desk pixels changed, 0 left.
  - `languages64-test`: `[ime] words: 88533 readings` after `ime kana`'s first key, `committed "私は"`, `committed "学校に行きます"`, `committed "中"`, `[shell] line: "echo 私は学校に行きます中"`; the rows checked as before.
  - `aarch64-languages-test` (the words on its disk, no ime steps), `screen64-test` (the two fits as before), `aarch64-gui-test`, `quickboot64-test`.
- **After the second review** (9c22ed0ff): input 245 and imedict 13 + 2 pass with the word file; with it moved away input's six word tests stop with "run `make ipadic-words` first", and `make coverage` makes it again and runs them (above). Boots, one at a time, all passed: `languages64-test` (`[ime] words: 88533 readings`, `echo 私は学校に行きます中`), `gui64-test`, `quickboot64-test`.
- `monitors64-test`: **not passed here, twice, neither time on this branch's code.** First: `QEMU was not given the monitor's size over D-Bus: ... The name org.qemu was not provided` - QEMU took longer than the test's 30 s to own its name on the test's bus (the host had about twenty boots queued). Second: the dpi was told (`output 0: 2560x1440, 294x165 mm, 221 dpi: scale 2`), but four `next:` waits ran their ten seconds each (`"focus: window 1" was in the log before the last key`: a click's focus comes at the press, the wait is marked after the release) and `the GPU's outputs changed` was not seen in time; the 150 s boot ended before the VNC resize step (`vnc-resize.py`: no socket). The terminal was never fitted in it (no `fitted` line: the dpi's scale 2 gives the size rule's 1280x720), so `fit_terminal` and the second Hello did not run. Left for MaK-WSL's next run (the `next:` steps are desktop-k232-2's).

## Testing note

```
cd input && cargo test --lib
cd imedict && cargo test
python3 tools/xkb-tables.py --check input/src/lib.rs   # needs libxkbcommon and xkeyboard-config
make ipadic-words        # build/ipadic.imewords, from the pinned download
make gui64-test          # kana a word at a time, Oriya, German AltGr
make languages64-test    # the kana sentence, with the words
make screen64-test       # the terminal fitted at scale 1 and 2
make composebench64-test COMPOSE_BOOTS=gpu-2560
make aarch64-gui-test boot64-test quickboot64-test
```

By hand: `ime kana &`, Ctrl+Space, type `watashihagakkouniikimasu` - the window shows "space: [私は]学校に行きます"; space commits it, 1 commits 私は alone. `ime oriya &`, `oRiA` space: ଓଡ଼ିଆ. `display layout de`, AltGr+Shift+Q: Ω.

The word file: `make ipadic-words` (tools/ipadic.sh: downloads 12 MB once into host-tools/ipadic, checks its SHA-256, writes build/ipadic.imewords).

Reviewed: the whole `git diff --cached` of both repositories, before each commit, as a reviewer - the lattice's bounds (stops past the reading, char boundaries, an empty composition, a reading with no stop), `Words::parse` on bad input (each refusal tested), `Candidate::new` cutting at a char boundary, the 8 MiB cap on the file `ime` reads, the display's fit for a monitor with no room (`place` None: nothing done) and past SIZE_MAX (bug 5), no new capability or handle (the terminal is asked through its existing window channel), no debug output left (the `debug_nihon` test removed). Found by that reading: bug 5 (a fit past SIZE_MAX). Then the independent review's seven items ("Bugs found by review"), each change's diff read again before its commit: the build-time rule's prerequisites (the variable defined before kernel64-test uses it - make expands prerequisites as it reads them), put-fonts.sh without the file, the read's single allocation and its cap on a file that grows, the refit test for the terminal only. Found by the boots, not by reading: bugs 6 and 7 - the fit's effect on a kept window size and on the window manager's copy; each fix's diff was read again before its commit.

## Not done

- **Conversion quality:** IPAdic's costs are an analyser's, not an input method's. Known misses, written in `imedict/tests/ipadic.rs`: きょうはいいてんきですね is 教は|いい|天気ですね (今日 is a noun of time IPAdic ranks below 教), and a phrase boundary cannot yet be moved by hand (Shift+arrows in other IMEs).
- **Only the first phrase's candidates** are offered; the other phrases take their best text.
- Greek polytonic, Serbian Latin (K234's row).
- The window manager's copy of the screen refuses any window bigger than the desktop (`Desktop::open`'s TooBig): after a desktop is made smaller, another big window would be missed by Alt+Tab as the terminal was (bug 7); the terminal is told again here, the general case is the window manager's (MaK's K233 lane).
- K232: the toolkit drawing at scale, a monitor removed from between two others, touch per monitor, pinch.
