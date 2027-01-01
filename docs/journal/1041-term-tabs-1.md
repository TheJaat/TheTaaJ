# A tab with output not yet seen is marked in the bar (term-tabs-1)

*Journal entry #1041 · MaK-WSL/desktop, 2026-12-18. On `term-26` (fcedd9430), the latest terminal code. K271 (tabs and split panes), picked as the night's next item, 2026-12-18.*

## Why

K271 was picked tonight as if it were open: its item row (`docs/items/era-19.md`) and its lane line (`docs/lanes.md`) still read "for later". A search of the history before starting (as the rule says: `git log --all --grep=K271`) showed it was built and merged ten days ago:
- term-3 (entry 524): tabs and split panes, Ctrl+Shift+T, D, W, Ctrl+Page Up and Down, a click on the bar;
- term-4 (525): panes split again, beside or below; every pane's text kept through a crash;
- term-5 (526): a pane's `exit` closes it, whichever shell opened the others;
- term-9 (534): moving between panes by the keyboard;
- term-11 (540): resizing a split's halves, "K271 is now built in full";
- term-15 (550): the tabs and panes kept in the settings and opened again;
- term-17 (557): OSC 0 and 2 titles name the tabs.

So nothing of the item was missing; only its rows are stale, which rows-true-mak-2 missed. One thing the night's list asked for was not built: **a tab not shown gives no sign that its shell wrote**. A long build in tab 2 ends, and nothing in tab 1 says so; the user has to look in each tab. Most terminals mark such a tab. This entry adds that mark. The rows are left as they are: row edits need the user's say, and TheJat-WSL is putting K271's row in the morning report for the user (their mail 296).

## What changed

- **`gui::terminal::tab_label`** takes `unseen`: a tab not shown whose shells wrote since it was last shown is drawn `+3:make ` instead of ` 3:make `. The `+` takes the space before the number, so a label is as wide marked as not and the number stays where it was: the bar never shifts under the pointer when output comes (a click on the bar picks a tab by its column).
- **`term`**: each pane has `unseen`. A TEXT message for a pane whose tab is not shown sets it.
  - It's set once: the first message asks for one repaint of the bar; the rest of a flood (a build's thousands of lines) ask for none, so an inactive tab costs no more drawing than before.
  - The tab's label is marked if any of its panes is unseen.
  - `paint` clears the flag for every pane of the tab shown, before drawing the bar. Every way to another tab (Ctrl+Page Up and Down, a click on the bar, a new tab, a tab closed, the layout opened again at a start) ends in `paint`, so no way of reaching a tab can leave its mark on.
- **With one tab nothing changes**: there is no bar (term-3's choice, kept), and a pane in the tab shown is never marked.
- **K271's rows are not touched** (era-19.md line 51, lanes.md line 249): stale - they say open while every part is built - and waiting for the user's decision.

## Bugs

- **K271's rows said open while it was done** (found by the search before starting). Evidence: era-19.md line 51 and lanes.md line 249 said "for later"; entries 524-557 built every part, and term-11 says "K271 is now built in full". Cause: those entries' item rows were written on branches merged in the 2026-12-10 batches, and the rows were later rewritten from the lane list, not the journals; rows-true-mak-2 checked the rows marked done, not those marked open. Fix: not here - the correction waits for the user (row edits are the user's say; in TheJat-WSL's morning report, mail 296). When agreed: K271's Notes read **Done (entries 524, 525, 526, 534, 540; 550, 557; term-tabs-1)** and its line leaves `desktop`'s lane.
- One of my own while writing the test: I asserted a 9-cell cut of `中文中文` padded to 8 characters; it fills the 9 cells exactly in 6. The test was wrong, not the code; it now compares the marked and unmarked labels directly.

## Tests

- gui: 251 host tests pass. The tab label test gains the mark: `+2:make `, cut the same as unmarked (`+3:make `), a two-digit number in 4 cells (`+12:`), and a wide character cut whole the same way marked or not (` 7:中文 ` / `+7:中文 `).
- `term` builds (clippy, release): 0 errors, the same 35 warnings before and after (none in the new lines).

## What is still missing

- A bell (BEL) in a tab not shown could be marked differently (`!`); TheTaaJ's grid takes BEL today without telling term. Not asked for.
- Tabs restored at a start (term-15) are marked once their shells print a prompt, before the user has seen them. That is true - they wrote - and a click clears it; left as is.
- K271's rows, stale, wait for the user (see Bugs). The terminal's tabs and panes otherwise need no new code for K271.

## The goals

Easy to operate: the user sees which tab has news without visiting each. Fast: one repaint per tab per visit, however much the hidden tab writes.

## Testing note

Not booted yet. The boots: gui64-test and aarch64-gui-test (they open tabs and panes and check their texts; the bar is drawn only with two tabs or more, and a label one cell different does not change their checks, which read the panes' text). By hand in `make run64`, in the terminal:
- Ctrl+Shift+T opens tab 2; in it, `sleep 3; echo done`, then Ctrl+Page Up to tab 1 at once: after about 3 s tab 2's label reads `+2:shell`;
- Ctrl+Page Down to tab 2: the `+` is gone, `done` is on the screen;
- in tab 2, `cat /bin/term` (a flood), Ctrl+Page Up at once: tab 2 is marked, and typing in tab 1 stays as quick as before;
- with one tab, no bar, as before.
