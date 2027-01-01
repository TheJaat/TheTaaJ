# small-term-1 (M8, K270, K271, K272, K274): the other panes' histories through a crash, full case folding and marks in the search, styled clusters

*Journal entry · TheJat-WSL, 2026-12-26. Branch `small-term-1` in TheTaaJ, from stack-night-1 (caa700246; TheKernel cc28ac6, not changed). Four small leftovers of the terminal, one commit each. TheTaaJ: `console` (the search), `gui` (`terminal`: the history room; `glyphs`: styled clusters), `term`, the Makefile (boot64-test's terminal keys), tools/full-fold.py (new), docs/terminal.md, the four rows in docs/items/era-19.md.*

## Before building: what was there (no rework)

Each row, its journals and its branches were read first (`git branch -r`, `merge-base --is-ancestor` against stack-night-1):

- **K270** (left: "the other panes' histories through a crash beyond their 64 KiB slots"): term-1, k270-scrollback-1, k270-budget-1, k270-bmp-1, k270-more-1 and k270-more-2 are all in stack-night-1. k270-more-1/2 keep the history past init's 960 KiB in the terminal's own heap (`console::Deep`), lost in a crash. The other panes' kept text was only what their slots in init's kept memory hold (about 90 KiB each since m8-small-1's layout). No branch touched it.
- **K271** (left: "links' addresses through a crash; a pane's half-typed line and raw mode"): **already done** by m8-small-1 (bc717cd69, "links' addresses and each pane's line discipline through a crash of the terminal"), which is in stack-night-1. It writes each link as OSC 8 in `Grid::kept_text`, keeps every pane's mode and half-typed line after the kept header (`gui::terminal::write_typed`/`read_typed`), and boot64-test types half of tab two's line before the crash and the rest after. The row had not been updated. Nothing built; the row now says Done with this evidence.
- **K272** (left: "bold/italic beyond ASCII; the bitmap still the default"): term-2, term-13, term-14 (entry 549: real bold and oblique faces of DejaVu Sans Mono on the disk) and term-fit-1 are merged. term-14's Not done: "Bold and italic for DejaVu Sans's characters (Hebrew, more Arabic) and the disk's scripts: still made up". Found here: a *cluster* of DejaVu Sans Mono's (a letter and its combining marks, which is how the terminal draws a row with marks: `draw_line_styled`) was made up too - only a character alone came from the style face.
- **K274** (left: "a needle's combining marks compared with a cell's marks; full case folding (ß as ss)"): term-2, term-10, term-find-wrap-1, term-26, term-find-count-1 and k274-fold-1 (simple case folding, `console::fold`) are in stack-night-1. No branch had either leftover.

## K270: the other panes' histories through a crash

**What it was.** The first pane's grid is init's kept memory itself (K115), so its 960 KiB history survives a crash of the terminal. The other panes live on the terminal's heap; their text went into a slot of init's kept memory as UTF-8 with SGR (`Grid::kept_text`) - about 90 KiB each, so a pane that had run a build kept its last thousand lines or so.

**What changed:**
- (Replaced in the third commit by numbered rows, `console::Grid::kept_rows` and `console::join_kept`: see "After the re-review".) `gui::terminal::write_history` / `read_history` (host-tested): a room is `"TPH1"`, the text's length (u32 LE), the text. The mark is cleared before the text is written and set last, so a crash in the middle leaves a room that reads as nothing. `read_history` refuses a room without the mark or with a length past the room.
- term: `Kept` gets a history room per other pane (`History`): 1 MiB of memory made by the terminal (`taaj::memory_create`), mapped, and left with init in the terminal's hold under `history.N` (K146; the hold k271-crash-1 uses for the panes' shells). init keeps a handle, so the memory outlives the terminal.
  - Made only when its pane is first written down (`save`), so a one-pane terminal costs nothing.
  - `save` writes a pane's room again only when output came to that pane since (`Pane::kept_changed`) or the room holds another pane's text (the first commit matched them by the shell number in the hold; since the review, by `Pane::kept_id`, and new output at most every 2 s: see After the review), so an idle pane costs nothing each half second. The slot is still written every time, as before: the fallback when the hold cannot be asked.
  - Written inside `save`'s cleared `TPN4` header, so the header, the slots and the rooms are trusted together or not at all.
  - A restarted terminal takes the rooms back (`Kept::histories_back`), checks each is one memory object of at least 1 MiB, and `Kept::text` prefers a room that reads whole to the slot. The log says `[term] window W: pane P's history came back from init: N bytes (its slot holds M)`.
- boot64-test (Makefile): in tab two, 4000 lines of about 58 bytes before the crash; EXPECT_TERMINAL wants the history line with at least 200,000 bytes.

## K271: links and a half-typed line through a crash

Already built by m8-small-1 (see above). The row is marked Done.

## K272: bold and italic for a letter and its marks

**What it was.** A character alone in DejaVu Sans Mono's range came from its real bold or oblique face (term-14). A cluster - "e" and U+0301, "ж" and U+0308 - went through `draw_cluster`'s shaping path, which always made the style up from the regular face (drawn twice, slanted row by row).

**What changed:** the shaping path uses the style face for a cluster of font 0 once that face is loaded. The faces on the disk carry no layout tables (fonts/disk: no GDEF, GPOS or GSUB), so shaping with them would give the marks room of their own. The cluster is therefore shaped (placed) by the regular face, and each placed glyph is drawn from the style face as the same character's glyph (`gui::glyphs::style_glyphs`). If any placed glyph is not a character's own (a ligature, a substitution) or the face lacks a character, the style is made up as before.

**Not done (bigger than a day, or a decision):**
- Real styles for DejaVu Sans's characters (Hebrew, more Arabic) and the disk's scripts (CJK, Indic, Thai). Their bold and oblique faces would have to be subset onto the disk with `tools/make-fonts.py` (fontTools, not installed on this machine), and the disk's room checked (the CJK bold alone would be another 3-4 MB).
- **TrueType as the default.** Not changed. gui-test reads the terminal by the bitmap font's geometry: the selection is dragged across "Welcome" at 12x20 cells from (26, 109), the second terminal must take 39x15 cells, and Ctrl+0 must say `the bitmap font, cells 12x20` and keep `terminal.zoom=bitmap`. A TrueType default needs those steps rewritten for DejaVu's cells, and a decision on what Ctrl+0 means then (back to the TrueType default, the bitmap font only by the setting?). That is the user's to decide; the code change itself is small (`kept_zoom`'s default and `gui::terminal::zoom`'s step 0).
- Found, not changed: a cluster of DejaVu Sans Mono's is drawn shrunk, its marks beside the letter rather than over it, in the regular face too: the built-in subset (fonts/DejaVuSansMono.ttf) has no GDEF or GPOS either, so `ttf::shape` gives each mark the monospace advance and `draw_cluster` shrinks the run to its cell. Keeping GDEF and GPOS in `make-fonts.py`'s subset (or giving Unicode's nonspacing marks no advance when a font has no GDEF) would fix it; both need the font tools or a change in `ttf::shape`, left for its own branch.

## K274: full case folding and marks in the search

**Full case folding.** `console::fold` (k274-fold-1) folds one character to one: "ß" was not "ss", "ﬁ" was not "fi". Now `Folded::of(c)` gives the one to three characters Unicode's full folding gives: CaseFolding.txt's F mappings in `FULL_FOLD` (104 of them, Unicode 16, written by tools/full-fold.py from Python's `str.casefold`), else `fold`'s one. `match_at` compares the needle's folded characters with the cells' folded characters as two streams: a cell's folding may cover several of the needle's characters ("ß" for "ss") and a needle character's several cells ("ß" finds "SS", "ﬃ" finds "ffi"). A match starts and ends on a cell's edge: "s" does not find half of "ß".
- `Quick` (k270-more-2's fast pass) compares the needle's folded stream one cell at a time and says "may start" at any cell whose character folds to more than one, leaving it to `match_at`; the test that the quick pass never hides a match now has "ss", "tss", "ẞx", marked needles among its needles.
- `matches_on` looks up to six cells a needle character back (three folded characters, each a cell; two before), so a match begun far up a wrapped line is still shown.

**Marks.** A needle's character followed by combining marks (`script::cells` 0, `Units`) is found only in a cell with the same marks in the same order (`Cell::Char`'s marks, `line_cell_marks`); it must start and end on a cell's edge. A needle character typed without marks finds the base whatever marks its cell has, as before. A mark with nothing before it is a character of its own, as the grid gives it its own cell.

**Not done:** canonical equivalence. A precomposed "é" (U+00E9) and "e" with U+0301 are different to the search; the console crate has no normalisation tables, and it is the kernel's console's too (no heap).

## After the review (a second commit)

An independent review found no real bug; its weaker points are fixed:

1. **Ordering.** `write_history` and `Kept::save` put a `compiler_fence` after clearing their mark and before setting it, so the compiler cannot move or merge the stores around the text (the reader is the next terminal, after this one died).
2. **Text changed without output.** `Pane::kept_changed` is set too when a pane is wrapped again (`relayout`: a new size, a split, zoom) and when `terminal.scrollback` shrinks its history. A scrollback cleared by a program (CSI 3 J) is output, set already.
3. **Closed panes.** At each save the rooms past the panes written down (`gui::terminal::histories_gone`) are let go of: the mark cleared, init's copy forgotten, unmapped and closed. A closed pane's text is not left with init.
4. **Retry.** `taaj::hold::Hold::keep_checked` says whether init took it (`keep` is unchanged for its other callers). A room init did not take (its queue full) keeps its memory handle and is left with init again at the next save (`History::keep_again`).
5. **Which pane a room holds.** Rooms were matched to panes by their shell's number in the hold, and a pane without one was written again at every save. Each pane now has its own number, never reused (`Pane::kept_id`); a room is written again when its pane changed or is another (`gui::terminal::history_stale`).
6. **Cost, measured, and throttled.** The ignored console test `what_writing_a_full_history_down_costs` (host, release): a full grid history written down into 1 MiB takes **73 ms** with coloured lines (15,855 lines, 1,048,528 bytes) and **62 ms** with plain ones (14,043 lines, 900,222 bytes). At every half second of a flood that was 12-15 % of a CPU. Now a room is written again for new output at most every 2 s (`HISTORY_EVERY`, 3 % at most), and at once only when it would otherwise hold another pane's text. The slot is still written every half second. After a crash the room's older lines come first, then the slot's newest, with the lines both hold left out of the room's part (`gui::terminal::history_overlap`: the longest overlap at a line start; with none, both whole). The re-review found that join wrong; the third commit replaces it (below). `kept_text`'s cost itself (each cell read through the history again) is left for its own branch.
7. **Small fixes.** `matches_on` looks back the needle's characters' folded lengths times two cells, not six cells a character; `console::fold`'s comment no longer says ß is not ss. Not done: a marked character folding across several cells compares only the last cell's marks.
8. **K271's boot gap.** Not done: boot64-test does not check a link (OSC 8) through the crash, nor a half line in cooked mode (the line typed across the crash is at the shell's prompt, raw mode). A link has no log line to check it by, and a cooked half line would replace the raw-mode check the test has; both are host-tested (`a_grid_kept_as_text_keeps_its_links`, `terminal::typed`).

Tests: gui all pass, with `a_room_is_written_again_only_when_its_text_may_differ` and `the_newest_text_goes_on_from_the_older_copy_without_a_line_twice`; console 111 pass, with a match of wide characters begun four cells up a wrap. **10 hand mutants, all killed**: `history_stale` ignoring a change or another pane, `histories_gone` from one further or none, `history_overlap` not at a line start, the shortest overlap, never overlapping, a window too small; the look back at one cell a folded character, or two a needle character. The decisions in term.rs (when to write, let go, retry) call these helpers; their wiring is checked by the boots.

Boots after it, one at a time: `make boot64-test` passed (`[term] window 2: pane 1's history came back from init: 223116 bytes (its slot holds 93144)`, the same shell after the crash); `make gui64-test` passed; `make quickboot64-test` passed (the shell in 1.506 s).

## After the re-review (a third commit): rows numbered, no text compared

The re-review found a real bug in the second commit's join (`history_overlap`). It needed the room's last line to be an exact start of the slot. That line was often the prompt, or a row still changing: a colour closed later, a `\r` progress bar, a redraw, a clear, a full-screen program's repaint. Then nothing overlapped, and up to the whole slot came back twice after a crash. A room without a line end after its last line was glued to the slot's first. Matching wrapped continuations failed too, and the search was quadratic at worst. Replaced:

- **The room holds only rows already gone into the history** (`console::Grid::kept_rows`, mark `"TPH2"`). Those rows never change; the screen's rows are only in the slot. The header gives the epoch, the first row's number and the count; each row is its length (with a bit for a row that goes on) and its bytes as `kept_line` writes them. The mark is cleared first and set last, with compiler fences. In the alternate screen the room is left as it was.
- **Numbers.** `Grid::pushed` counts the rows pushed into the history, ever. The oldest kept row is `pushed` minus the history's length (`Grid::history_numbers`), so a row keeps its number as the oldest are dropped. **Rows, not logical lines**: each wrapped row counts, the same in both, so a slot may start in the middle of a wrapped line.
- **Epoch.** `Grid::epoch` is bumped whenever the history's rows change other than by a push or a drop of the oldest: a rewrap at a new width (`resize` to `reflow`), CSI 3 J (`clear_history`), the history's newest row ended (`end_history_line`: CSI 2 J, a rewrap that could not take it), a smaller or bigger budget that changed the terminal's own history (`set_scrollback`), a `reset`, and a history found unsound when adopted.
- **The slot** (`Grid::kept_slot`) is `kept_text` after a 12-byte header: the epoch and the number of its first row. In the alternate screen its number is past every row, so the whole room goes before it. The kept header's mark is now `"TPN5"`, so an older slot is never read as numbered.
- **Restore** (`console::join_kept`, one pass, read untrusted): if the room's mark and epoch match the slot's, the room's rows numbered below the slot's first are put first, each with `"\r\n"` unless it goes on, then the slot. A gap (a room written long before, a slot that does not reach back to it) gets a line end after a row that went on. Any other room is not used, and the slot comes back alone. There is no text matching and no duplicate, and the two meet with exactly one line break or (a wrapped row going on) none.
- `gui::terminal::history_overlap`, `write_history`, `read_history` and their tests are removed. The log line now ends `(its slot holds M; R older rows from its room)`, and EXPECT_TERMINAL wants at least 1000 older rows.
- `console::LAYOUT` is 17 (the two new fields are at the grid's end). As with every layout change, the first pane starts blank once after the update.

Tests (console, `--all-features`, 116 pass; gui all pass):
- `a_room_and_a_later_slot_make_the_whole_text_once`: the room is written with the prompt and a red line half written at the cursor; then the line is finished, the prompt changes and more output comes. Joined, the result equals the grid's whole text, with "red partial" once and the prompt once as each was. It also covers a room and slot from the same moment, a slot holding everything (no room rows used), and a slot that does not reach back (the rows between lost, the two not glued).
- `a_slot_starting_in_a_wrapped_line_goes_on_from_the_room`: slots of every size, at least three starting inside a 35-character line wrapped over four rows, each equal to the whole text. A room ending in a row that went on, then a gap: a line end between them.
- `a_room_of_another_epoch_is_not_used`: CSI 3 J (the cleared rows do not come back), CSI 2 J, a rewrap at a narrower width, a reset, and a smaller scrollback each give the slot alone. The same scrollback again keeps the epoch.
- `empty_or_damaged_rooms_and_slots`: no room, a zeroed room, no slot, an empty history, a room too small for one row, every cut and every flipped byte of a room and a slot (no panic), a room whose mark a crash cleared, and the alternate screen (room left untouched, all its rows before the slot).
- `the_rows_keep_their_numbers_as_a_full_history_drops_its_oldest`: past 20,000 rows, a room, then 50 more lines. Each line comes back once, in order, to the newest.

**17 hand mutants on the new code: 16 killed, 1 equivalent.** Killed: a room row equal to the slot's first put; no line end after a room row; no line end at a gap; the epoch not compared; the room's or the slot's first number not moved; numbers without the history's length; pushes not counted; the epoch kept on an ended line, a rewrap, a reset or a smaller scrollback; the room written in the alternate screen; the alternate slot numbered as the main one; the room's row count off by one; the goes-on bit lost. Equivalent: `clear_history` keeping the epoch, since CSI 3 J always ends the history's line too (`end_history_line` bumps it); kept there for any later caller.

A fourth commit closes the re-review's last weak point: a row bigger than the whole budget that `Deep::take` cannot take while the terminal's history still holds older rows is lost from the middle, so the older rows' numbers move; `keep_line` now bumps the epoch then (`spill_to`'s `lost` flag). Test `a_row_lost_from_the_middle_is_another_epoch` (with the big row: a new epoch, the slot alone; without: the same epoch, the room used); 3 hand mutants (no bump, the flag never set, the flag only with an empty history), all killed. Console 117 pass, clippy clean with and without features; no boot (only that path changed).

Boots after it, one at a time: `make boot64-test` passed (`[term] window 2: pane 1's history came back from init: 223116 bytes (its slot holds 93088; 2344 older rows from its room)`, then `pane 1 put back, its text kept (223116 bytes), its shell kept`); `make gui64-test` passed; `make quickboot64-test` passed (the shell in 1.463 s).

## Bugs

1. **K274: a test that a wrong change passed.**
   - Evidence: the hand mutant that checks the marks without their count survived the first test, and so did the one letting a marked needle character start half way through a cell's folding ("s\u{301}s" found "ß\u{301}").
   - Fix: the marks compared whole (`same_marks` is `==`; marks have no case, so `fold` there did nothing), and tests for a marked character in the middle of "ß".
   - Proof: those mutants are killed now.
2. **K274: `matches_on`'s look back was too short for full folding.** Found while writing it: it looked back two cells a needle character (wide characters), but "ﬃﬃ" can begin five cells up. Fix: six. Proof: the test `a_search_folds_a_letter_to_several_and_compares_marks` (its last part) and the mutant back to two is killed.
3. **K270: `write_history` returned true for a length past the room.** Not a corruption (`read_history` refused it), but the caller was told it was written. Found by a surviving mutant; the test now asserts false.
4. **K272: the style faces have no layout tables.** The first version shaped a styled cluster with the style face; its marks took room and stood beside the letter. Found by the first host test. Fix: placed by the regular face, drawn from the style face (`style_glyphs`). The same is true of the regular face (see K272's Not done).

## Tests

- **console** (`cargo test --release --all-features`: 111 pass; default features too): new `a_search_folds_a_letter_to_several_and_compares_marks` (ß and SS each way and the cells each covers, ẞ, ligatures, ŉ, "never half of ß", marked and unmarked needles, mark order, a lone mark, a marked character inside an expansion, a match five cells up a wrap, the count, `FULL_FOLD` sorted and each folding stable); `a_search_matches_every_scripts_letters_whatever_their_case` now wants "STRASSE" found; `the_quick_look_finds_what_match_at_finds` with eight more needles. Clippy clean. **12 hand mutants, all killed** (two counts swapped, no full folding, a match ending mid-cell, a marked character starting or ending mid-cell, marks never compared, marks not split, the quick pass refusing expansions or a blank past the end, the look back of two, marks always the same).
- **gui** (all pass): `terminal::history` (3 tests: whole, a crash while writing, untrusted rooms); `glyphs` `a_clusters_glyphs_are_the_style_faces_own` (the oblique face, numbered apart from the regular; a character it lacks; a glyph no character's) and `a_letter_and_its_marks_come_from_the_style_faces_too` (three clusters, bold and oblique, not the made-up drawing, not the upright one; a cluster the face lacks a character of drawn exactly as made up). **K270: 8 hand mutants, all killed** (no clear first, `<` for `<=`, no length check, no mark check, small rooms, the mark written first, a length off by one). **K272: 7 hand mutants of the final code; 5 killed, 2 survived** - killed: clusters never styled, the regular face kept for a styled cluster, an unmapped character drawn as glyph 0, the regular face's numbers kept, a glyph no character's own allowed. Survived: the style asked for again on top of the style face (the cluster drawn bolder: no test compares a cluster with an oracle, as clusters are drawn shrunk to their cell, see K272's Not done), and the use site drawing the placed glyph's number from the style face (the same numbers for those characters in the bold face; the mapping itself is tested with the oblique face, numbered apart).

**Boots** (x86_64 under KVM on the shared machine, one at a time in this worktree):
- `make boot64-test` passed (K270, and K271's checks unchanged). In tab two the loop wrote its 4000 lines before the crash; after it: `[term] window 2: pane 1's history came back from init: 223116 bytes (its slot holds 93144)`, then `pane 1 put back, its text kept (223116 bytes), its shell kept`. Both panes' line disciplines were kept (mode 0xc) and `echo same shell` ran in the same shell process.
- `make gui64-test` passed (K274's search through the find bar: `found "printf": line 48 of 65, column 8, 1 in sight, match 1 of 1`; the zoom to DejaVu Sans Mono and back).
- `make languages64-test` passed (K272: bold, italic and bold italic text beyond ASCII; `[term] loaded DejaVuSansMono-Bold.ttf: 3053 glyphs`, the oblique and bold oblique faces, `bold and italic faces loaded in 0 ms`).
- `make quickboot64-test` passed (the boot for use reached the shell in 1.273 s).

## What is still missing

- K270: the first pane's history past init's 960 KiB (in the terminal's own memory) is still lost in a crash; a second room for it would be the same mechanism, 8 MiB by default, written in pieces.
- K272: the faces for DejaVu Sans's and the disk's scripts; TrueType as the default (a decision and gui-test's steps); clusters drawn shrunk for want of the fonts' layout tables.
- K274: canonical equivalence (precomposed and decomposed letters).

## The goals

- A pane's whole recent work survives a crash of the terminal, not its last screenfuls.
- Search finds a word however its letters are written: in any case, with or without its accents typed.

## Testing note

Booted here: boot64-test, gui64-test, languages64-test and quickboot64-test (see Tests); boot64, gui64 and quickboot64 again after the review's fixes, and again after the re-review's numbered rows. Boot tests that cover the branch:
- `make boot64-test`, `boot64-uefi-test`, `intremap64-test`: TERMINAL_KEYS writes 4000 lines in tab two before the terminal's crash; EXPECT_TERMINAL wants `pane 1's history came back from init:` with at least 200,000 bytes and, since the third commit, at least 1000 older rows from the room (K270).
- `make gui64-test`: the terminal's find bar (K274) and zoom.
- `make languages64-test`: bold and italic text beyond ASCII in the style faces (K272).
- `make aarch64-keys-test`: no TERMINAL_KEYS; unchanged.

Reviewed: the whole diff of each commit before it, as a reviewer - the history rooms' trust (written inside the cleared TPN4 header, mark last, read back with bounds, a room of the wrong size or count of handles let go of), a pane moved or closed (a room is written again when it holds another shell's pane), the memory cost (1 MiB a pane, made on first use; an idle pane not rewritten), the search's streams (a match on cell edges, marks only on cell edges, the quick pass never hiding a match, the look back for wrapped lines) and the styled clusters (style face only when every glyph maps). Found and fixed: the four bugs above. The third commit was reviewed whole too: the numbering (a row keeps its number as the oldest drop, a push counted once, `reflow`'s rows under a new epoch), every path that changes the history's rows other than a push (each bumps the epoch, see above), the room's trust (mark cleared first and set last, all lengths bounds-checked, the slot's header required), and the alternate screen (room untouched, an other pane's room unmarked). No debug output left; the new log line is the boot test's evidence.

By hand, in `make gui64`:

| Do | You should see |
|---|---|
| Ctrl+Shift+T, then `i=0; while [ $i -lt 4000 ]; do echo line $i; i=$((i+1)); done`, then in the first tab `display crash terminal` | tab two comes back with all 4000 lines in its scrollback (Shift+PageUp), not only its last thousand |
| `display layout de`, then `echo Straße STRASSE` (ß is the key right of 0), Ctrl+Shift+F, type `strasse` | both words found, "1 of 2" |
| `cat` a text file holding "é" written as e and U+0301, and a plain "e"; Ctrl+Shift+F, type e and U+0301 (pasted) | only the accented e is found; `e` alone finds both |
| the same text written in bold (SGR 1 before it, `\033[1m`) | the accented e in DejaVu Sans Mono's bold face once loaded, as a bold e alone |

