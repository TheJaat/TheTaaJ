# The terminal follows the theme, keeps every pane through a crash, and splits again (term-4)

*Journal entry #NNN · term-4, written on MaK-WSL (Track B), 2026-12-09, in the night of heavy development the user asked for. Track F's requests for the light theme (K231), and the next step of K271. **Stacked on `term-3`, merged with `desktop-4`** (which has desktop-3 under it) for `Event::Light` and `abi::display::THEME` - a detached merge; TheKernel's term-3 likewise merged with desktop-4's. The merge night must take desktop-3, desktop-4 and term-3 before this branch.*

## Why

- desktop-4 gave the display a light theme and told every window (`Event::Light`). The terminal did not know the event, so a light desktop had a dark terminal in it. There was also no way to change the theme from the shell.
- term-3 kept only the first pane's grid through a terminal crash. The other panes, and the tabs, were lost.
- term-3's panes could only be side by side, one row of them per tab.

## What it is

- **The theme.**
  - `gui::terminal::palette(contrast, light)` gives `DARK` (as before), `LIGHT` (dark blue-grey on pale grey) or `HIGH_CONTRAST`; high contrast wins over the theme, as `Theme::chosen` does for the frames.
  - The terminal keeps `gui::toolkit::Looks` (contrast and light), so turning one off goes back to the other. On `Event::Light` every pane is drawn again in the new palette.
  - A program's own colours (SGR) are drawn as they are in either theme, as xterm's are.
  - The shell's `display theme light|dark` sends `abi::display::THEME` along the terminal's link, as `display contrast` does.
- **Every pane through a crash.**
  - The first pane's grid is init's kept memory itself (K115), as before.
  - The other panes' text is copied into the rest of that memory (`Kept`), with the tabs' shapes (`Node::encode`) and which tab was shown. Each pane's text is its screen and the newest of its history, as UTF-8 lines without colours: about 200 KiB a pane in the 600 KiB left after the grid.
  - It is copied at most every `KEPT_EVERY` (50 ticks), and only after something came. A magic word, cleared while writing, means a crash in the middle leaves nothing to trust rather than half.
  - A restarted terminal asks its first shell for a new shell for each kept pane (`abi::stream::PANE`, `Want::Restore`), writes the kept text into each pane's grid, adds a line saying the terminal was restarted, and puts the tabs back as they were.
  - Nothing is written to the kept memory until every kept pane is back, so the text being restored is never overwritten.
- **Splits again.**
  - A tab is a `gui::terminal::Node`: a pane, or a split with its two halves beside each other or one below the other, and each half may be split again.
  - Ctrl+Shift+D splits the pane with the keys, the new pane beside it; Ctrl+Shift+E splits it with the new pane below. Before, Ctrl+Shift+D added a pane beside all the others.
  - Closing a pane gives its place to the other half (`Node::without`).
  - `arrange` gives each pane its part of the window and the lines between halves, drawn down or across.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the other panes' text is kept | The 600 KiB of init's 2 MiB after the first grid, as text | Their whole grids: 1.4 MiB each, so init would keep 6 MiB more for every boot, for a rare crash. A second kept object: a change to init's keeper for the same result |
| What survives | The text and the tabs; new shells | The shells: their screens and keys were the terminal's channels and end with it. Keeping them means init holding every pane's channel pair, as it holds the first's. Written down as the next step, not done |
| How often | At most every 50 ticks, after output | After every piece of output: a `cat` of a long file would copy 3 x 200 KiB each time |
| Split keys | Ctrl+Shift+D beside, Ctrl+Shift+E below | Terminator's and Tilix's keys are similar; GNOME Terminal has no splits |
| SGR colours in the light theme | As they are | Remapping the 16 colours: xterm and most terminals do not; a program that uses colours chooses them |

## Bugs

### 1. No pane but the first was ever kept: `Option::and` took the memory away

- **Evidence.** The first boot64-test: the terminal crashed with a second tab open, and came back with `the text on the screen was kept: 28 lines` (the first pane's grid) but never said `1 more panes were kept through the crash`. The check `no output matching "\[term\] 1 more panes were kept through the crash"` failed.
- **Cause.** `run` wrote `let mut kept_panes = kept_panes.and(kept.take());` - meant as "hold the kept memory aside while restoring". But `Option::and` takes a value, not a closure, so `kept.take()` ran on every start, restart or not. A terminal that had never crashed had `kept == None` from its first moment, and `save` was never called. The host tests could not see it: they test `Node`, `arrange` and the header's bytes, not `run`'s variables.
- **Fix.** `if kept_panes.is_some() { kept.take() } else { None }`, with a comment saying why it is not `and`.
- **Proof.** The second boot64-test: `1 more panes were kept through the crash` and `pane 1 put back, its text kept (N bytes)` (see below).

### 2. A split, a close or a tab switch was not written down until some output came

- **Evidence.** Found while reading the code for bug 1: `kept_dirty` was set only when a pane's text arrived (`taken > 0`). The keys that split, close or switch tabs make no output, so a crash right after them would bring back the shape from before.
- **Fix.** Each time round its loop, the terminal compares `(panes, current tab, tabs)` with the shape it last saved, and saves when they differ (still at most once every `KEPT_EVERY` ticks).
- **Proof.** The boot64 keys switch tabs (Ctrl+PgUp) and crash the terminal at once; it came back with tab 1 shown, the tab it was on.

### Looked at: stale cells after the last line (TheJat-WSL's report)

TheJat-WSL once saw boot64's screen check find old cells below the last typed line; it passed when run again. Asked whether this work could cause it, I read the paint path. A full `paint` fills the whole window with the background before drawing anything. Between full paints, `sync_pane` draws only the cells that differ from the pane's `shown` copy. `arrange` changes the panes' rects, and every caller follows a new layout with `relayout` and a full `paint`, which calls `shown.forget()` on each pane shown. term-4 did not change scrolling, erasing or `sync_pane`. So I found nothing here that leaves stale cells, and none of this branch's boots showed any. If it comes back, the first suspect is a display restart (`the display was replaced`) racing a pane's incremental sync. It is not reproduced, so it is not filed as a bug.

## How I checked it

- **`cargo test` in `gui/`**, the new tests:
  - splits either way, closing up, renumbering, every pixel one pane's;
  - the tabs' shapes as bytes: torn, made-up and too-deep shapes come back as nothing;
  - high contrast wins over the theme, and each palette is readable;
  - a crashed terminal's tabs come back as their panes do.
- **boot64-test** (the terminal's crash, `TERMINAL_KEYS`, now with a tab open):
  - "echo kept in a tab" typed in the tab;
  - after the crash, `1 more panes were kept through the crash`, then `pane 1 put back, its text kept (N bytes)`;
  - Ctrl+Shift+W closes it, and the shell's `stty size` is the whole window's again.
- **gui64-test and aarch64-gui-test:**
  - Ctrl+Shift+E below pane 2, checked from the log to be as wide and about half as tall;
  - `exit` in each half;
  - `display theme light`: at least 100000 pixels of the light background in the picture, and fewer than 1000 in the dark one; then `display theme dark`.
- **aarch64-test.**

## Not done

- The other panes' shells through a crash (see above): needs init to keep their channels.
- Their colours through a crash (text only).
- Moving the keys between panes by the keyboard, and resizing a split's halves.

## For the coordinator

Item rows: K271 "Built on branch term-4 (step 3: nested splits, every pane's text through a crash)"; K231's terminal part on term-4. The merge night must take desktop-3, desktop-4 and term-3 first.
