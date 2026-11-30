# Text in every language

*Journal entry #243 · a step, MaK-WSL/desktop of 2026-11-30: K117 (text for every language) in full - its first part was entry 228 - written on MaK-WSL.*

## Why

Since entry 228 the terminal and the editor drew everything beyond ASCII from DejaVu: Latin, Greek, Cyrillic, Hebrew's and Arabic's letters. What was left:
- **Chinese, Japanese, Korean, Thai and the Indian scripts** showed as boxes: no font TheTaaJ carries has them.
- **A Chinese character takes two cells** in a terminal, but every cell held one character.
- **The Indian scripts and Arabic need shaping.** A Devanagari syllable is several characters drawn as one: a conjunct, a vowel sign drawn before its consonant, a repha above. Arabic's letters join, each in the form its neighbours ask for. Drawn one by one, both were unreadable.
- **Hebrew and Arabic run right to left**, and a line mixing them with numbers or Latin needs Unicode's bidirectional algorithm to put each part in its place.

The user chose on 2026-11-30 how the fonts come: Noto subsets on the disk, in `/fonts`, loaded when first needed, not built into the kernel's image.

## How it works

**The fonts** (`tools/make-fonts.py`, `fonts/README.txt`, `fonts/LICENSE-OFL.txt`).
- One script makes every font TheTaaJ carries, from Ubuntu's packages, with fontTools.
- On the disk, 4.1 MB in all: Noto Sans for nine Indian scripts and Thai (each script's block, with its shaping tables), and Noto Sans CJK SC.
- The CJK font holds 13155 glyphs (3.4 MB): every Chinese character of GB 2312, JIS X 0208 and Big5's first level (10269), KS X 1001's 2350 Hangul syllables, kana, punctuation and the fullwidth forms.
- Noto Sans CJK's outlines are CFF (cubic curves), which `ttf` does not read. They are made TrueType's quadratic curves, within 2 units of the 1000 to an em - a twentieth of a pixel at the terminal's size.
- The built-in DejaVu subsets gain Arabic's presentation forms (U+FB50-FDFF, U+FE70-FEFF): the joined shapes the shaper gives.
- `tools/put-fonts.sh` puts them in `/fonts`; `make run64`'s disk gets them.

**`script`, a new crate** (no_std; its tables made from Unicode 16.0's data by `tools/make-script-tables.py`):
- **Cells:** what each character takes - two for East Asian wide ones, none for marks and joiners.
- **Clusters:** a letter with its marks, an Indian syllable whose consonants a virama joins, a Hangul syllable's jamo. Each takes the cells its characters take, at least one.
- **The bidirectional algorithm, whole** (UAX #9): explicit embeddings and isolates, weak and neutral types, paired brackets, the levels, a line's reordering, mirrored brackets. It passes every one of Unicode's own 91,000 BidiCharacterTest cases; a sample of every 40th (2296) is committed and run.
- **Arabic joining:** each letter's form from its neighbours, as a presentation form; lam-alef ligatures.
- **Indic syllabic and positional categories** for the shaper.

**Shaping** (`ttf::layout`, `ttf::shape`).
- **OpenType layout:** GDEF's glyph classes; GSUB lookups 1-7; GPOS lookups 1, 2, 4-9, with lookup flags, mark filtering sets and nested context lookups.
- **The Indic shaper**, as HarfBuzz's works:
  - syllables found, split vowel signs decomposed, a dotted circle for a mark with no consonant;
  - the base consonant found;
  - repha, pre-base vowel signs and pre-base forms moved;
  - each basic feature applied in its own stage, on the glyphs it is for;
  - the final reordering;
  - the presentation features and positioning.
- **Thai:** sara am split. **Everything else:** the generic shaper.
- `tools/shaping-reference.py` wrote what HarfBuzz 15 gives for 150 words across the scripts (`ttf/tests/shaping.txt`). `ttf`'s test shapes the same words: all 150 equal, glyph for glyph and position for position.

**Drawing** (`gui::glyphs`).
- **Laying a line out** (`line`): Arabic joined, the text cut into clusters, levels found and the line reordered, mirrored brackets swapped at odd levels. Each cluster is an `Item`: its characters, its cells, where it is shown.
- **Drawing a line** (`draw_line`):
  - a cluster is shaped and drawn in its cells, shrunk if it is wider;
  - consecutive clusters of one disk font are shaped as one run, so a word's conjuncts and ligatures are whole;
  - ASCII stays the bitmap font's.
- **Arabic in the terminal's cells:** a cell is wider than DejaVu Sans Mono's letters, so a joined letter gets its joining stroke (the tatweel's) drawn across the gap on the sides it joins (bug 8).
- **A disk font's size:** fitted to the cell by its typographic ascent and descent.
- **The fonts on the disk** (`FontFiles`, implemented over the file service by `taaj::fonts`):
  - The first character no built-in font has lists `/fonts`. Then each font's character map, and only that, is read.
  - The font with the character is read whole the first time it is needed, and kept.
  - A disk that cannot be asked, or a read that fails, is tried again later, not at every character (bugs 6, 7).
  - Each font loaded is said once in the log: `[term] loaded NotoSansCJK-Regular.ttf: 13155 glyphs`.

**The terminal** (`console::Grid`, `term`).
- **The grid:** a wide character's second cell is marked as its tail. Writing over either half blanks the other half. A wide character that would not fit at a line's end goes to the next line.
- **Marks:** a mark, a joiner or a variation selector goes with the character before it. It is kept with that character in a table of 4096 entries beside the cells, up to three marks each. An entry is freed when its cell is written over, scrolled away or cleared.
- **The kept grid:** the table is kept with the cells across a terminal's crash, so `KEPT_SIZE` is 256 KiB (TheKernel's `abi`). `adopt` checks every entry as it checks every cell.
- **Drawing:** a row of printable ASCII is drawn a cell at a time, as before. A row with anything else is drawn whole when anything on it changes - its characters, the selection on it, the cursor - through `line` and `draw_line`, cut at the row's edges (bug 9).
- **Its fonts:** init gives `term` the file service, read-only (grant 21), for its fonts. It waits at most 2 s for an answer: a terminal must go on drawing when the file service is the thing that is stuck.
- **Copying:** a selection copies each cell's characters and marks, nothing for a wide character's tail.
- **Erasing:** the line discipline erases a wide character's two cells. A mark rubbed out takes the terminal back to its letter, drawn again without it.

**The editor and the toolkit** (`gui::text`, `edit`, `gui::widgets`).
- **The cursor** moves by clusters: Right goes over a whole syllable. Backspace takes off one character (a vowel sign before its consonant), Delete a whole cluster.
- **Columns and wrapping are cells:** wrapped lines break between clusters, Up and Down keep the column in cells, and Tab counts cells.
- **A line of characters below U+0300** - most text - takes the short way: one character, one cell, exactly as before.
- **`edit`'s rows:** laid out and drawn as the terminal's, the selection and the block cursor over whole clusters. A click on right-to-left text goes where it is shown.
- **The toolkit's `text_line`** lays out any text beyond one-cell characters: menus, fields, dialogs, `fileman`, `view`.
- **The disk's fonts:** `edit`, `fileman` and `view` read them through their file service.
- **The display's notifications** are laid out too, but with the built-in fonts only. The display is given no file service, so that it never waits for the disk while it draws; a notification in Chinese or an Indian script shows boxes.

## Bugs

**1. The shaper did not match HarfBuzz** (found by `shaping_matches_harfbuzz`, while writing it).
- **Evidence:** the first run, 73 of 89 words equal; then 86 of 89; then 147 of 150 with more words.
- **Causes, one by one:**
  - Devanagari's repha stopped before a vowel sign; it stops only at post-base consonants.
  - Bengali's `init` was applied before reordering; it belongs on the syllable's first glyph after.
  - The marks' advances were zeroed for the Indian scripts; HarfBuzz zeroes them only by GDEF for other scripts.
  - Syllables were not sorted by position: vowel signs' positions per script (`matra_place`) and a stable sort.
  - Malayalam's pre-base form stayed after the base; it moves before it.
  - In Telugu and Kannada a halant takes the position of the consonant after it.
  - A pre-base form was missed when a ligature had changed the syllable's length: found again by a "was substituted" flag.
  - ZWJ and ZWNJ: HarfBuzz draws them as the space glyph with no advance.
- **Fix:** each as said.
- **Proof:** 150 of 150.

**2. A lam-alef ligature drew its alef as well** (found by looking at a picture of the drawing).
- **Cause:** the alef taken into the ligature was still a character of the line.
- **Fix:** it becomes a zero-width space in the laid-out line, in the lam's cluster.
- **Proof:** the drawing test; `languages64-test`'s Arabic row.

**3. Indian words drawn a cluster at a time were broken, and wide Tamil glyphs ran over their cells** (by looking).
- **Cause:** a conjunct across clusters, and a ligature's glyph wider than its cluster's cells.
- **Fix:** consecutive clusters of one disk font are shaped as one run across their cells; a single character from a disk font goes through the shaper and is shrunk to fit.
- **Proof:** `a_syllable_is_shaped_into_its_cells`; the rows found on the screen.

**4. The console's tests overflowed their stack** ("thread ... has overflowed its stack").
- **Cause:** the grid is now about 220 KB with its table of marks, and the tests make several on the stack; a test thread has 2 MiB.
- **Fix:** `console/.cargo/config.toml` gives the tests 32 MiB (`RUST_MIN_STACK`). In TheTaaJ the grid is in kept memory or static, never on a stack.
- **Proof:** its 16 tests pass.

**5. Tests that were wrong, found by running them.**
- `indic_script` gave Tamil 4: Oriya is 4, Tamil 5.
- A bidi test wanted the brackets unmirrored; at an odd level they are mirrored, as Unicode's tests say.
- An emoji is two cells: the old grid test wanted one.
- A conjunct of two consonants is two cells (one each, as the terminal's grid has them), not one.
- A grid test wrote over a mark that was in a cell of its own, which has no entry to free.
- A retry test ran one draw too many.
- Each now says what the code does, and why.

**6. A font whose read failed once was given up for good** (found reading my own code).
- **Cause:** a read that did not answer marked the font broken, like one that is not a font.
- **Fix:** only a font that does not parse is broken. A failed read is tried again after 64 more characters want it; until then they are boxes.
- **Proof:** `a_disk_that_does_not_answer_is_asked_again_later`.

**7. Fonts asked for before the file service is up would never be found** (by reading).
- **Cause:** the list of `/fonts` was asked for once.
- **Fix:** a list that cannot be had (the service did not answer) is asked for again after 64 characters; `/fonts` not being there is an answer (no fonts).
- **Proof:** the same test.

**8. Joined Arabic letters did not touch in the terminal** (by looking at the host's drawing of the test's rows).
- **Cause:** the terminal's cell is 18 pixels at scale 2 on a big screen, DejaVu Sans Mono's letters 11, so each was in the middle of its cell with gaps between.
- **Fix:** the joining stroke (tatweel) drawn across the gap on the sides a presentation form joins (`script::joining_sides`). For a lam-alef across two cells, as many as the gap takes.
- **Proof:** `joined_arabic_letters_touch_across_wide_cells` (one row lit from the first letter's tail to the second's end); the Arabic rows found on the screen.

**9. A glyph taller than its row was left on the row above** (found by `languages64-test`).
- **Evidence:** the first run, `build/languages64.log`: "term.5.ppm is not on the screen; at best 19 of its 20 pixel rows matched". The Hebrew row's last pixel row had ink at x 13, 25 and 115 that is not Hebrew.
- **Cause:** the Arabic row below it drew its lam and alef a pixel above its cells. In the terminal a row is drawn only when it changes, so such a pixel stays where it does not belong.
- **Fix:** `term` and `edit` draw each row through `Surface::region`, cut at the row's edges.
- **Proof:** the second run: every row found.

**10. A closed menu was left in the editor's left edge** (since entry 239, mine; found looking at `languages64-test`'s picture).
- **Evidence:** `build/languages64.log.edit.ppm`, after F10 and Esc: amber (the File menu's chosen entry) at x 99-104, beside the first row of text, in the window's 6-pixel edge.
- **Cause:** a menu or a dialog closed makes `edit` draw everything again - but of the edges round the text, only the top one; the menu had lain over the left one.
- **Fix:** all four edges are painted again.
- **Proof:** `languages-test.sh` checks the left edge after the menu closed: on the first run's picture the check fails (`e8a838, not 283044`); with the fix it passes.

**11. The test disks were full** (found by the first full `make test64`: `boot64-test`, `boot64-uefi-test`, `kill64-test`, `aarch64-keys-test`).
- **Evidence:** `build/serial64-uefi.log`: "[fs] cannot write the disk: the file system is full", "cat: bin/ls: the file system is full"; `build/kill64.log.blk`: "killcheck: b2: the file system is full - trying again", so blk died mid-write twice, not three times; `build/aarch64/keys.log`: the same, 15 times.
- **Cause:** every program that draws text now carries the shaper and Unicode's tables: the programs on a test disk are 1.2 MB bigger (`term` 666 KB to 901 KB, `edit` 374 KB to 521 KB, `view` 78 KB to 369 KB; 5.0 MB to 6.2 MB in all). At 2048 blocks (8 MiB) they took 1931, and the tests' own files no longer fit.
- **Fix:** the Makefile's test disk is 3072 blocks (12 MiB) unless a test asks for another size.
- **Proof:** the second full test64: the disks were no longer full (no "file system is full" in any log); the size checks then needed bug 15.

**12. The big-image kernel no longer booted through UEFI** (found by `big64-test`).
- **Evidence:** `build/big64-uefi.log`: "TheTaaJBoot: physical memory at 0x100000 is taken by the firmware", "cannot load the kernel (status 0x800000000000000e)".
- **Cause:** `term` and `display` are built into the kernel's image, and are 370 KB bigger. With its 4 MiB of ballast (K130), the test's kernel ended at 0x825800 - past 8 MiB, where OVMF keeps memory of its own.
- **Fix:** the ballast is 3 MiB (`kernel64/build.rs`). The kernel still ends near 7 MiB, far past the 3 MiB that test is about. The normal kernel ends at 0x424800, so there is still room.
- **Proof:** `big64-test` passes, both ways.

**13. Coverage fell below its floors** (found by `make coverage` in test64).
- **Evidence:** `ttf` 86.2% (floor 90), `gui` 94.9% (floor 95).
- **Cause:** the layout lookups no font TheTaaJ carries uses (GSUB 2, 3, 5 format 3, 7; GPOS 1, 5, 9), and `widgets::text_line`, had no tests.
- **Fix:** `ttf::layout::tests` builds those tables by hand, as the specification lays them out, and checks each lookup; `a_line_beyond_ascii_is_laid_out_in_its_cells` in `gui`. `script` is measured too now, with its floor (85).
- **Proof:** `ttf` 92.1%, `gui` 95.3%, `script` 85.4%.

**14. The AArch64 test looked at the screen before the fonts were read** (found by `aarch64-languages-test` in test64; it had passed alone).
- **Evidence:** `build/aarch64/languages.log`: "qmp-type: never saw 'loaded NotoSansThai-Regular.ttf'", then no rows on the screen. The log has the eleven loads for both programs, later.
- **Cause:** `see:` waits ten seconds. Reading 4 MB of fonts on an emulated AArch64, while test64's other boots run, took longer.
- **Fix:** `see~~:TEXT` waits up to ninety (`qemu-boot.sh`, `qmp-type.py`, like `~~`). The test waits that way for each program's last font, and for the editor's "window 2 open": the editor says that after its first drawing, which reads the fonts (the second run's log: the CJK font at line 247, the window at 258, and that wait gave up once).
- **Proof:** the second full test64 (passed, with the one wait given up); the third.

**15. The disk tests expected 8 MiB** (found by the second full test64: `boot64-test`, `boot64-uefi-test`, `aarch64-keys-test`, `ahci64-test`, `nvme64-test`, `usb64-test`).
- **Evidence:** "FAIL: no output matching "^disk: 16384 sectors of 512 bytes \(8192 KiB\)"", "the disk's size, from its IDENTIFY answer, is wrong", "the USB stick was not started".
- **Cause:** bug 11's fix. These tests check that each driver reads the disk's size right, and that size was written in them.
- **Fix:** 24576 sectors, 12288 KiB, 12 MiB in `EXPECT_DISK` and in `ahci-test.sh`, `nvme-test.sh`, `usb-test.sh`.
- **Proof:** `make test64-again`.

Also in that run, and not this item's: `ipcbench64-test`'s x86 2-CPU boot panicked in the timer self-test ("10 timer interrupts took 420 ms, expected 100": the host was loaded), and `gdb64-test`'s gdb could not connect ("Connection timed out"), a flake seen before.

## How I checked it

- **Host tests:**
  - `script`: 14 tests - cells, clusters, the bidirectional algorithm (the 2296 cases of Unicode's own), Arabic joining, the sides a form joins.
  - `ttf`: 16 tests, with the 150 words equal to HarfBuzz's, and each lookup no carried font uses, in a table made by hand.
  - `gui`: 126 tests:
    - the fonts found on a disk, loaded when needed, retried;
    - lines laid out (bidi, Arabic, clusters, wide);
    - drawing;
    - the editor's moves, wrapping and scrolling by cells and clusters.
  - `console`: 16 tests - wide characters, marks, the table never used up, a kept grid checked.
  - `input`: 95 tests, with erasing a wide character and a mark.
  - `kernel/abi`: 56 tests.
- **`languages64-test`, `aarch64-languages-test`** (new):
  - `cat languages` in the terminal, then `edit languages`.
  - Each program loads all eleven fonts from `/fonts`, once each.
  - Every row of the terminal (7) and of the editor (6; its first has the cursor) is found on QEMU's picture of the screen, pixel for pixel, as `gui/examples/rows.rs` draws it on the host.
  - In the editor, Right twice on हिन्दी क्षत्रिय and an `x`: on the disk the `x` is after the whole word.
- **`make test64`, under the lock (2026-11-30):**
  - first run: 10 parts failed - bugs 11-14, and `ipcbench64-test` (a loaded host) and `gdb64-test` (a flake);
  - second run: 7 - bug 15 and `gdb64-test`;
  - `make test64-again` on those 7: all passed. Then `languages64-test` and `aarch64-languages-test` again: passed, no wait given up.
- **`make coverage`:** every crate at or above its floor (`ttf` 92.1%, `gui` 95.3%, `script` 85.4%).

## What is still missing

- **Notifications in Chinese or an Indian script** show boxes: the display is given no file service (above). Giving it one would mean a display that can wait for the disk while it draws; that is the user's to decide.
- **A mark typed first on a line**, with nothing before it in the line, goes with the prompt's last character in the terminal's grid (the grid cannot tell the shell's prompt from what is typed). Rubbing it out leaves it drawn there until the line is drawn again.
- **Emoji** take two cells and come from no font TheTaaJ carries: a box.
- **Scripts with no font here** - Sinhala, Tibetan, Khmer, Myanmar, Ethiopic and others - are boxes; each is a font added to `tools/make-fonts.py`'s list (and, for the Brahmic ones, a row in `ttf::shape`'s table).

## Testing note

```
make languages64-test aarch64-languages-test
```

| Look for | You should see |
|---|---|
| `build/languages64.log` | `[term] loaded NotoSansCJK-Regular.ttf: 13155 glyphs`, and one line for each of the ten other fonts, for `term` and for `edit` |
| the test's output | `terminal: term.1.ppm at (x, y)` for rows 1-7, `editor: edit.2.ppm at ...` for rows 2-7, `languages64-test passed` |
| `build/languages64.log.term.ppm` | the terminal with the seven lines: CJK, Hindi, Tamil, Bengali, Punjabi, Gujarati, Oriya, Telugu, Kannada, Malayalam, Hebrew, Arabic, Thai |

By hand: `make run64`, then `cat` a file in any of those languages, or `edit` it.

Automated: `make languages64-test`, `make aarch64-languages-test`, `make test64`.
