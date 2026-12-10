# desktop-12: the panel menu's search (K233's search launcher)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-10): K233's search launcher, its first part: the menu's programs. Stacked on `desktop-11`. Boot tests: for the night (the user's rule since 2026-12-04: develop in the day, test at night).*

## What was missing

The panel's menu (K119) started a program by its row: a click, or its digit after Ctrl+Escape. With five programs that is enough; with more, the user reads down a list. K233 asks for a search launcher: type a few letters and start what they find, as every desktop's launcher does (Windows' Start, GNOME's overview, macOS's Spotlight).

## What changed

- **`gui::launcher::Search`** (new, host-tested): what was typed (lowercase, at most 24 characters), the ranked results, the chosen row, and a row turned back into its program.
  - **Ranking:**
    1. a name that starts with what was typed;
    2. a name with a word that starts with it (after a `-` or other non-letter);
    3. a name that has it anywhere;
    4. a name that has its letters in order with others between ("fm" finds fileman).

    Ties keep the menu's own order, and case is ignored.
  - **Not taken:** a digit as the first character, since the digits choose rows as before, and a leading space.
- **The display** (`user/src/bin/display.rs`):
  - **Keys:** while the menu is open, with neither Ctrl nor Alt held:
    - letters (through the chosen keyboard layout) and Backspace search;
    - Up and Down move the chosen row, going round from the last to the first;
    - Enter starts the chosen row's program. It goes to the window manager as `Choose(row)`, as a digit does, so the manager closes the menu as it always has.
  - **A row to its program:** `Decision::Launch` gives a row, from a click, a digit or Enter. The display looks up the program the search shows in that row; a row that shows nothing starts nothing.
  - **Drawing:** the rows show what was found, the chosen row outlined in amber, empty rows blank. The menu's button becomes the search line: "Search: cal_", or "Type to search".
  - **Speech:** the screen reader (desktop-2's) says each change, "calc, 1 of 2" or "nothing found for zz". The log has a line for each: `[display] menu search "cal": calc - chosen calc`.
  - **When the search is cleared:** when the menu opens, not when it closes. The manager closes the menu (`Menu { open: false }`) before it says which row was chosen (`Launch`), and the row is looked up after that.
- **The window manager is unchanged.** Its rows, and its deciding of clicks and digits by row, stay as they were. So a stale manager, or one started again, can't make a click start a program other than the row shows.

## Bugs

1. **A test expected the wrong name.** `a_start_beats_a_word_beats_inside_beats_letters_in_order` first expected "te" to find settings after terminal.
   - **Cause:** the test. s-e-t-t-i-n-g-s has neither "te" nor t then e in order, and "counter" has "te" inside.
   - **Fix:** the test expects terminal, then counter.
   - **Proof:** the 7 launcher tests pass.

## Limits

- **Programs only, the menu's five.** K233 also names files and settings in the launcher. Files need the display to read the file service, which it does not do (it must never wait on the disk while it draws), so a search of files would be a program of its own. Settings' pages are `settings`' to list.
- **The menu shows at most its five rows.** With more programs than rows, Up and Down would also have to scroll the rows. The list has 5 entries today (`LAUNCHERS`).
- **ASCII names and letters.** Programs' names are ASCII, and a search in another script would need the input method (K234) to type into the menu.

## Testing note

- **Host:**
  - `cd gui && cargo test`: 160 + 4 passed, including 7 new launcher tests:
    - the whole list in order with nothing typed;
    - the four ranks in order, ties in the menu's order;
    - a word inside a name;
    - case;
    - what is typed and what is not (a first digit, a leading space, full at 24, Backspace);
    - Up and Down going round, typing choosing the first row again;
    - a row giving its program, and an empty row giving none.
  - `make user64` and `make unsafe-check` (AArch64 too, with clippy): passed.
- **For the night:** `gui64-test` and `aarch64-gui-test` gain a step after Ctrl+Escape: typing "fm", Backspace twice, "zz", Backspace twice, Down, Escape.
  - Three log lines are required: "fm" finds fileman alone; "zz" finds nothing; Down chooses counter in the full list.
  - Nothing is started there: one more window would change the numbers later checks rely on.
  - **Enter starting what was found** is the boot's last step, after every check that counts windows by number: Ctrl+Escape, "calc", Enter. It requires the search line (`"calc": calc - chosen calc`), `[display] menu: start calc, asked of the terminal's shell`, and `[calc] window N open`. calc is started nowhere earlier in that boot, so these lines are new when the step looks for them: a `see` takes any earlier line, and the drivers have no wait for the next line only.
  - **To change at the merge:** Track B's `focus-check-1` adds `next:` to every key sender (it matches only text after the last key sent) and switches the `see:` waits that could match a stale line. This branch doesn't contain it. Once it is merged, these last-step waits (`see:calc,-,chosen,calc`, `see:menu:,start,calc`, `see:[calc],window`) and the menu search step's become `next:`. Both branches change `gui-test.sh`, so the merge night will show the conflict there.
  - The click on the menu's second row (counter, nothing typed) goes through the same row-to-program lookup.
