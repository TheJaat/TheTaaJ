# desktop-9: the toolkit's gaps filled - a grid, a large label, attention and notices, a timed wait (toolkit 1.2); clock and calendar on them (K236, K275)

`desktop-7` built `clock` and `calendar` before Track B's toolkit guide (`toolkit-1`, K275) was pushed. It listed what the toolkit lacked for them: a timed wait, attention through `App`, a grid widget, and a large-text label. Here they are, on top of `toolkit-1` (TheTaaJ 816c3469, TheKernel 62a0191, merged into `desktop-8`), as the guide's rules say: all additions, so the toolkit's version goes from **1.0 to 1.1**, the lock is written again, and the guide's history has the line.

## What changed

- **`gui::widgets::Grid` and `GridOutcome`:**
  - cells of text, `columns` x `rows`, each the same size;
  - one cell selected, one marked (framed: today);
  - an empty cell is never selected;
  - `key`: the arrows move over the filled cells, Home and End go to the first and last, Enter activates, and an arrow off the edge says `Beyond(-1 | 1)` (the calendar turns the month);
  - `pointer`: a click selects, and a click on the selected cell activates;
  - host-tested.

  It is not one of a `Form`'s widgets: a new `Widget` variant would change a stable enum, a major version (the guide: "an enum's variant added counts"). It is drawn beside the form, as fileman draws its icons.
- **`gui::toolkit::Label::draw_large(surface, text, scale, theme)`:** a label's text at `scale` times the usual size, centred, as much as fits.
- **`taaj::app::App`:**
  - `attention()` (K126's mark on the task bar button);
  - `notify(text)` (K126's notification);
  - `draw_with(&form, |surface, theme, glyphs, format| ...)`: the form, then what the program draws over it, shown at once;
  - `next_until(tick)` (from desktop-7, now locked).
- **`gui::toolkit::VERSION` = (1, 1).**
  - `gui/toolkit.lock` was written by `TOOLKIT_LOCK=write cargo test --test toolkit_api`. It also took in `toolkit::Looks` and `App::looks`, which desktop-4/desktop-5 made before the lock knew them.
  - `docs/app-guide.md` has the 1.1 history line, the new pieces in its table, and a paragraph, "More than a form".
- **`clock`:** the time drawn three times the usual size (`draw_large`); when a timer is done, `app.attention()`, `app.notify(...)` and the screen reader.
- **`calendar`:**
  - the month's days are a 7 x 6 `Grid`, with today marked;
  - the arrows move over the days, and off the month's first or last go to the month before (its last day selected) or after (its 1st);
  - Enter, or a click on the selected day, chooses one (`[calendar] YYYY-MM-DD chosen, a WEEKDAY`);
  - Page Up/Down change the month, and Home goes to this month, today selected.
- **`gui-test.sh`:**
  - the calendar: Page Down to March, Right, Right, Enter (2 March chosen); Left, Left (February again, its 28th selected); Enter (28 February chosen);
  - the clock's notification (`[display] notification: clock: the timer is done`).

## Bugs

1. **The lock check failed as soon as `toolkit-1` was merged.**
   - **Evidence:** `the toolkit's interface is not its lock's: added - the minor version must go up (now 1.0)`.
   - **Cause:** desktop-7's `App::next_until`, and desktop-4/5's `Looks`, were public in `taaj::app` and `gui::toolkit`, which toolkit-1 made stable after they were written.
   - **Fix:** the version is 1.1 and the lock is written again, which is the guide's rule for additions.
   - **Proof:** `cargo test --test toolkit_api` passes.
2. **`draw_large`'s first version placed characters too close together.**
   - **Evidence:** reading it: it measured a character as `GLYPH_WIDTH * scale`.
   - **Cause:** the toolkit's text has a column of space after each glyph: `(GLYPH_WIDTH + 1) * scale`, as `text_width` counts.
   - **Fix:** that width.
   - **Proof:** the centring and "as much as fits" now agree with `text_width`.

3. **gui-test still expected the clock's old 300x200 window.**
   - **Evidence:** the full run on ime-2's top: gui64-test said "clock did not open its window". The log had `[clock] window 7 open, 300x230`, and the timer, stopwatch and close all worked.
   - **Cause:** this branch made the clock 30 pixels taller so the large time (`Label::draw_large`) fits, but did not update the test's check. The run that would have caught it was lost when the machine restarted.
   - **Fix:** `gui-test.sh` expects 300x230, with a comment saying why.
   - **Proof:** gui64-test passes on this branch's stack (see Testing).

4. **Two different toolkit interfaces were both called 1.1.** Found by Track B, 2026-12-10.
   - **Evidence:** `toolkit-1`'s lock, written again after the sweep, is 1.1 with `Looks` and `App::looks` added. This branch's lock was also 1.1, with those and `Grid`, `GridOutcome`, `Label::draw_large`, `App::attention`, `App::notify`, `App::draw_with` and `App::next_until` added. A program written against `toolkit-1`'s 1.1 and one against this branch's would both say 1.1 and want different things.
   - **Cause:** both branches raised the version from 1.0 at the same time, each for its own additions. Neither had the other's last lock.
   - **Fix:** `toolkit-1` merged in. Its 1.1 stays as it is, and this branch's additions are 1.2:
     - `VERSION` is (1, 2);
     - the lock is written by `TOOLKIT_LOCK=write` from `toolkit-1`'s 1.1 lock, so it holds exactly the items it held before, under 1.2;
     - the app guide's history has a 1.1 row (`toolkit-1`'s) and a 1.2 row (this branch's);
     - the "toolkit 1.1" notes in `widgets.rs`, `toolkit.rs`, `app.rs` and `clock.rs` say 1.2.
   - **Proof:** `cd gui && cargo test`: 151 + 4 passed, the lock check among them. The lock's items are the same as before, line for line, apart from the version.
   - **Later branches** (desktop-10 and on) carry this branch's older commit. They don't change the lock, `VERSION` or the guide's table, so each takes 1.2 when merged after this one, in the merge night's order.

## What the guide still lacks (for Track B)

- A `Form` cannot hold a grid, a tree or a large label, so a program that has one draws it with `draw_with` and routes keys itself. A 2.0 could make `Widget` `#[non_exhaustive]`, with a custom-widget variant, so that later widgets are minor additions.
- A timed wait is only `next_until`; a repeating timer (`App::every`) would save each program its arithmetic.

## Testing note

- Host: `cd gui && cargo test` (151 + the API lock's 4; the grid's test among them).
- Boots: see Testing notes.
