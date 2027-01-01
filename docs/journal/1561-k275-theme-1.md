# k275-theme-1 (K275): the theme stable - named roles under the toolkit's lock, and the theme for C programs in libtaajui 1.3

*Journal entry · TheJat-WSL, 2026-12-26. On `stack-night-2` (9171fd579; TheKernel 08de3a2d). K275's "Theme stable". TheTaaJ: `gui::toolkit` (`Role`, `Metric`, `Theme::role`, `Theme::metric`; version 2.3 and its lock), `gui/tests/toolkit_api.rs` (the lock's check), `gui::ui` (`mod.rs`, `c.rs`, `tests.rs`), `libc/include/taaj/ui.h` (libtaajui 1.3; no libc code), `taajui/c/notes.c`, `docs/app-guide.md`, K275's row.*

## Before building: what there was

- **K275's row** (docs/items/era-19.md): done - the toolkit's version and lock (toolkit-1, 414; desktop-9, 415), the guide, the menu's entries (k275-menu-1), the C interface (k275-capi-1, -capi-2, k275-chooser-1), Qt (qt-1, unmerged). Left: **Theme stable**, GTK.
- **Journals read**: 414 (toolkit-1: the lock; "`Theme` stable: when the themes are done" in its Not done; `Theme`'s fields and constructors left out of the lock on purpose because desktop-4/5 were changing them), 415 (desktop-9), 607 (theme-1: the settings window's Theme row), 1013 (theme-2: the theme kept in settingsd, `desktop.theme`, `gui::theme` outside the toolkit on purpose), NNN-k275-capi-1/-capi-2/-chooser-1 (libtaajui's rules).
- **Branches**: `origin/theme-1`, `theme-2`, `k275-capi-1`, `-capi-2`, `k275-chooser-1`, `k275-menu-1` are all in `stack-night-2`. No branch on origin carries a stable theme (searched `theme`, `k275`). `small-power-1` (unmerged) raised the toolkit to **3.0** for its own additions; nothing of it touches `Theme`.
- **What the theme is today** (`gui::toolkit::Theme`): twelve raw `u32` pixels named after the window server's parts (`border`, `title_focused`, `title_unfocused`, `title_text`, `close`, `close_mark`, `panel`, `text`, `button`, `button_pressed`, `button_edge`, `button_text`), made by `new` (dark), `light`, `high_contrast`, `chosen` and `of(format, looks)`. The widgets borrow the window server's names for their own needs: a focus ring is `title_focused`, a selected row `title_focused` or `title_unfocused` with `title_text` on it, a text selection `button`. Sizes are constants outside it (`GLYPH_WIDTH`, `TEXT_SCALE`, `text_height`, `widgets::CELL_WIDTH`, `widgets::SCROLL_BAR`, the text view's `ROW_HEIGHT`). There is one font.
- **Runtime changes**: yes. The display sends `Event::Contrast` and `Event::Light` to every window when the user switches (settings' Theme and High contrast rows, `setting set desktop.theme`, K231, K127); a Rust program gets `AppEvent::Theme`; libtaajui recomputes the window's theme and redraws, and asks its drawing areas to draw again - but a C program is not told, and can read only three colours, from inside a DRAW handler (`taaj_ui_canvas_set_theme_color`: PANEL 0, TEXT 1, ACCENT 2).

## The design (written before the code)

### What is stable: roles, not fields

An application should ask "what colour is a focus ring", not "what is `title_focused`". So the stable interface is **named roles**, and the raw fields stay what they were: the window server's, free to change.

- **`gui::toolkit::Role`**, `#[non_exhaustive]`, each variant with its number written out (the numbers are libtaajui's `TAAJ_UI_COLOR_*` too):

  | # | Role | What it is for | Today (dark / light / high contrast all derive from it) |
  |---|---|---|---|
  | 0 | `Window` | a window's background, behind what a program draws | `panel` |
  | 1 | `Text` | text on `Window` | `text` |
  | 2 | `Accent` | the system's colour: a cursor, a mark, a highlight | `title_focused` |
  | 3 | `Button` | a button's face | `button` |
  | 4 | `ButtonPressed` | a button's face while pressed | `button_pressed` |
  | 5 | `ButtonText` | text on `Button` and `ButtonPressed` | `button_text` |
  | 6 | `Edge` | the edge of a field, a button, a check box without the focus | `button_edge` |
  | 7 | `Focus` | the edge of what has the keyboard's focus | `title_focused` |
  | 8 | `Selection` | a selected row in a list with the focus | `title_focused` |
  | 9 | `SelectionText` | text on `Selection` and `SelectionUnfocused` | `title_text` |
  | 10 | `SelectionUnfocused` | a selected row in a list without the focus | `title_unfocused` |
  | 11 | `TextSelection` | behind selected text in a field or editor (text on it stays `Text`) | `button` |
  | 12 | `Border` | a line between parts; a scroll bar's track | `border` |
  | 13 | `Alert` | something wrong or dangerous: a close box, an attention mark | `close` |

  0, 1, 2 keep the numbers `TAAJ_UI_COLOR_PANEL`, `_TEXT`, `_ACCENT` already have (`PANEL` stays as a second name for 0).
- **`Theme::role(&self, role) -> u32`**: the role's pixel, in the theme's format - what `Surface::fill` takes. **`Role::from_code(u32) -> Option<Role>`** and **`Role::code(self) -> u32`**: the numbers, for libtaajui and for a program that keeps a role in a file.
- **`gui::toolkit::Metric`**, `#[non_exhaustive]` the same way: `TextHeight` 0 (a line of text, 16), `CellWidth` 1 (one character's advance, 12), `LineHeight` 2 (a text view's line, 18), `ListRow` 3 (a list's row, 24), `ScrollBar` 4 (a scroll bar's width, 12). (First written as one `RowHeight` for "a row of a list or editor"; reading the widgets showed a list's row is 24 and an editor's line 18, so two.) **`Theme::metric(&self, metric) -> u32`**: the same for every theme today, but asked of the theme so that a large-text theme later changes them without changing the interface.
- **`Theme::of(format, looks)`** becomes stable too: how a program that draws outside `App` (a second surface, a picture) makes the theme the user chose.
- **Not stable, as before**: `Theme`'s fields, `new`, `light`, `high_contrast`, `chosen`, and the window server's drawing. The guide says to use `role` instead of a field; the programs that read fields (edit, fileman, browse, ...) are TheTaaJ's own and change with them.
- What a role's colour *is* is not stable - only that it exists and what it is for. The palettes' readability (WCAG AA, toolkit's test) is the promise there.
- **Contrast pairs** an application may rely on, held by a host test in every theme: `Text` on `Window`, `ButtonText` on `Button` and `ButtonPressed`, `SelectionText` on `Selection` and `SelectionUnfocused`, `Text` on `TextSelection`, at least 4.5:1.

### How new roles come without breaking anything

- **Rust**: the enums are `#[non_exhaustive]`, so a program's `match` on a `Role` must have a `_` arm already, and a new variant is an addition (minor version). The toolkit is linked into every program statically, so a program always has the roles it was built with.
- **C** (libtaajui, possibly the shared `libtaajui.so.1` of an older minor): `taaj_ui_theme_color` answers `TAAJ_UI_ERANGE` for a role the library does not know. `TAAJ_UI_COLOR_COUNT` is how many this header knows, `taaj_ui_theme_colors()` how many the library linked knows - the negotiation is "use roles below the smaller". The header names, for each role added after 1.3, the older role to ask instead (its *fallback*); the 1.3 roles have none. A number is never reused or renumbered.
- **The check**: the lock reads each variant with its number (`toolkit: Role.Focus = 7`), so renumbering or removing a role is a change (major). Two holes in the lock's check close with it:
  1. **`#[non_exhaustive]` is part of an enum's line in the lock** (`toolkit: #[non_exhaustive] pub enum Role`): taking it away is a change (major), as it breaks no build today but every program that `match`es without `_` tomorrow.
  2. **A variant added to an enum without `#[non_exhaustive]` needs the major version.** The guide's table always said so (2.0 and small-power-1's 3.0 were raised by hand for it), but `bump_allowed` took any addition as minor. Now it refuses: "a variant added to an exhaustive enum - the major version must go up".
- libtaajui's numbers are held to the toolkit's: a host test reads every `#define TAAJ_UI_COLOR_*` and `TAAJ_UI_METRIC_*` of `taaj/ui.h` and checks each against `Role::from_code`/`Metric::from_code` by name, both ways (every role has its define, every define its role), and `TAAJ_UI_COLOR_COUNT`/`TAAJ_UI_METRIC_COUNT` against the libraries' counts. So a role renumbered in Rust fails the toolkit's lock, and one renumbered in the header fails this test.

### libtaajui 1.3: the theme for C

All additions (minor 1.2 → 1.3; `struct taaj_ui_event` unchanged):

- `#define TAAJ_UI_COLOR_*` 0-13 as the table above (`TAAJ_UI_COLOR_WINDOW` and `TAAJ_UI_COLOR_PANEL` both 0), `TAAJ_UI_COLOR_COUNT 14`.
- `int taaj_ui_theme_color(taaj_ui_widget *widget, int role, uint32_t *rgb)`: the role's colour in the theme of `widget`'s window (a window, or any widget inside one) as 0xRRGGBB, written to `*rgb` (nothing written on an error); 0, or `EINVAL` (a NULL; a widget in no window yet - as `taaj_ui_widget_grab_focus` already answers it; first planned as `ENOWINDOW`, which means "the display did not open the window"), `ESTALE`, `EKIND` (a canvas handle: not a widget), `ERANGE` (a role this library does not know). The colour is the theme made in XRGB8888, so it is exact whatever the screen's format (a 16-bit screen's pixel would lose bits).
- `int taaj_ui_theme_colors(void)`: how many roles the library knows (14 in 1.3).
- `#define TAAJ_UI_METRIC_TEXT_HEIGHT 0`, `_CELL_WIDTH 1`, `_LINE_HEIGHT 2`, `_LIST_ROW 3`, `_SCROLL_BAR 4`, `TAAJ_UI_METRIC_COUNT 5`; `int taaj_ui_theme_metric(taaj_ui_widget *widget, int metric)`: the size in pixels (positive), or an error as above.
- `#define TAAJ_UI_THEME_LIGHT 1`, `TAAJ_UI_THEME_CONTRAST 2`; `int taaj_ui_theme_flags(taaj_ui_widget *widget)`: which the window's theme is (0: dark), or an error.
- `TAAJ_UI_SIGNAL_THEME` (14), a window's: the theme changed (the user switched light, dark or high contrast). Sent once per real change - the display's repeats (a restart's "told the state again") send nothing. When it runs, the window's own widgets are already redrawn and its drawing areas asked to draw again; a handler is for what the program keeps itself (a colour it read, a picture it made).
- `taaj_ui_canvas_set_theme_color` takes every role (an unknown one stays `EINVAL`, as in 1.2).
- The rules stay: handles checked, every argument checked, no panic across the ABI; the theme is read under the state's flag like every other call (`EBUSY` from another thread).

### What the toolkit's version becomes

Only additions: `Role`, `Metric`, `Theme::role`, `Theme::metric`, `Theme::of` (now in the lock) - **2.3** here. **At merge**: small-power-1 is 3.0 on its own branch; whichever reaches `main` second takes the next minor, so if small-power-1 is first this branch's additions are **3.1** (its `VERSION`, the lock written again with `TOOLKIT_LOCK=write`, and the guide's row renumbered). The two locks' contents do not overlap (small-power-1 adds `App` methods and `AppEvent::Dropped`; this adds `toolkit` items), so the merged lock is the union.

### notes

notes draws its sketch's frame in `TAAJ_UI_COLOR_EDGE` (was `ACCENT`), logs the theme it starts in (`[notes] theme: dark, 14 colour roles; text F0D8A0 on 283044`), and connects `TAAJ_UI_SIGNAL_THEME` to log each change (the sketch is asked to draw again by libtaajui itself). gui-test.sh (both machines) checks the line, `libtaajui 1.3`, and the frame's pixel (the dark theme's `EDGE`, 90A8C8); chooser-test.sh's `libtaajui 1.2` becomes 1.3.

## What was built

As designed above, with the changes the design section notes (two row metrics, `EINVAL` for a widget in no window). In short:

- **`gui::toolkit`**: `Role` (14), `Metric` (5), `Theme::role`, `Theme::metric`; `Role::ALL`/`Metric::ALL` are `pub(crate)` (an array's length would change with every role added, so it is not offered). `VERSION` 2.3. The dark theme's `button_pressed` 0x5878A8 -> 0x4C6C9C (bug 1).
- **`gui/tests/toolkit_api.rs`**: `Part::Except` takes `"Theme.fields"` and `"Theme::new"`-style names (an owner's fields, or one method of one type - a bare `"new"` would have left out every type's `new`); `#[non_exhaustive]` read into an enum's line; `exhaustive_variants` and the new refusal in `bump_allowed`. `gui/toolkit.lock` written by `TOOLKIT_LOCK=write` (29 lines added, none taken away).
- **`gui::ui`**: `Signal::Theme` (14, a window's), sent from the `Contrast`/`Light` handling only when the looks changed; `State::looks_of`; `theme_rgb`, `theme_metric`, `theme_flags`; `theme_colour` (the canvas's) now by `Role`. **`c.rs`**: `taaj_ui_theme_color`, `_colors`, `_metric`, `_flags`. `VERSION` 1.3.
- **`taaj/ui.h`**: 1.3, "The theme" section, the defines, the four calls, `TAAJ_UI_SIGNAL_THEME`.
- **notes**, **docs/app-guide.md** ("The theme: colours by role" for Rust with an example, "The theme (1.3)" for C with an example, "What is stable", the table, history 2.3), K275's row.
- **TheKernel** (`kernel64/scripts`): gui-test.sh - `libtaajui 1.3`, notes' theme line, the sketch's edge pixel; chooser-test.sh - `libtaajui 1.3`.

## Bugs

1. **The dark theme's pressed button failed its own readability promise.** Evidence: the new `every_theme_keeps_the_roles_contrast_promises` failed: "dark: ButtonText on ButtonPressed is 3.93:1, under 4.5:1". Cause: the existing readability test (desktop-4) checked a button's text only on the unpressed face; `button_pressed` 0x5878A8 under 0xF4F0E0 was never measured. Fix: `button_pressed` 0x4C6C9C (4.68:1, still lighter than the button, 1.34:1 between them so a press shows). No boot test or script matched the old colour (searched the tree and TheKernel's scripts). Proof: the test passes; mutant 6 (the old colour back) fails it.
2. **One "row height" did not exist.** Evidence: while writing `Metric`, the widgets' code: `List`'s `row_height` is `text_height() + 8` (24), the text view's `ROW_HEIGHT` 18. Cause: the design guessed one. Fix: `LineHeight` and `ListRow`, each held by a host test to the widget's own value (`the_theme_is_read_by_role_from_any_widget_in_the_window`, `the_widgets_draw_in_the_roles_colours`). Proof: mutant 5 (LineHeight + 2) fails.
3. **A canvas test pinned role 9 as unknown.** Evidence: `drawing_areas_draw`'s `taaj_ui_canvas_set_theme_color(canvas, 9)` expected `EINVAL` (k275-capi-1: only 0-2 existed). Cause: 9 is now `SELECTION_TEXT`, on purpose. Fix: 14 and -1 are the unknown ones; 13 is accepted. Likewise `kinds_are_checked` and `the_clipboard_signals_and_version` used signal 14 as "no such signal": now 15, and 14 is `THEME` (a button's connect `EKIND`).
4. **My own ABI demonstration wiped the new lock** (the work's, not the code's). Evidence: after a demonstration run, `git checkout gui/toolkit.lock` put back the committed 2.2 lock. Cause: a restore by `git checkout` instead of the saved copy. Fix: the lock written again with `TOOLKIT_LOCK=write` (an addition from 2.2: allowed), then the check run plain: 5 of 5. The demonstration script restores from its saved copy since.

5. **The lock checker's `#[non_exhaustive]` mark was fragile** (found by the independent review). Evidence: the mark was dropped by any top-level line that did not start with `#[` - so a `#[derive(` written over several lines (its `Clone,` lines) or a block comment's lines after `#[non_exhaustive]` lost it - and `contains("non_exhaustive")` also matched `#[cfg_attr(..., non_exhaustive)]`, so an enum non-exhaustive only under a cfg would have been allowed a variant under a minor version. Fix: an attribute is gathered until its brackets close (over several lines) and the mark is set only by an exact `#[non_exhaustive]` (whitespace ignored); `cfg_attr` and any other attribute mentioning the word leave the enum exhaustive (the safe side); the mark ends only at the next non-comment, non-attribute line - the item. Proof: `non_exhaustive_is_read_with_its_enum` now covers doc comments, a block comment, a multi-line derive before and after the mark, `#[ non_exhaustive ]`, and three cfg_attr/doc forms (each refused a variant under a minor); three mutants (the old `contains`, no multi-line gathering, no comment skip) each fail it. Also from the review, a header sentence: an unknown role is `ERANGE` from `taaj_ui_theme_color` but `EINVAL` from `taaj_ui_canvas_set_theme_color`, kept as 1.0 answered it (changing it would change the ABI). Test-only and a comment: no boot rerun; `cargo test --features c` as below.

## Tests

- **`cd gui && cargo test --features c`** (MemoryMax=3G): 440 in the library (45 `ui::`), `toolkit_api` 5 of 5, the rest as before. `cargo test` (no `c`): 395. `cargo clippy --features c --all-targets`: nothing in the changed files. New tests:
  - toolkit: `every_theme_keeps_the_roles_contrast_promises` (the six pairs, three themes), `roles_and_metrics_keep_their_numbers`, `the_widgets_draw_in_the_roles_colours` (a field's focused and unfocused edge and inside, a text selection's band, a list's selected row with and without focus, the list's row height - pixels drawn by the real widgets compared with `Theme::role`).
  - ui: `the_theme_is_read_by_role_from_any_widget_in_the_window` (every role from the window and from a label in it, in dark, light, high contrast and back; ERANGE for -1, 14, 99, MIN, MAX with nothing written; NULL out pointer, a widget in no window, a destroyed one, a pointer never made; every metric against the widgets' constants), `the_theme_signal_comes_once_per_real_change` (no signal at start or for the display's repeats; one per change in order; read from inside the handler; each window its own), `the_header_s_theme_numbers_are_the_toolkit_s` (every `TAAJ_UI_COLOR_*`/`TAAJ_UI_METRIC_*` define against `Role`/`Metric` by name both ways, the counts, the flags, the signal's number). Extended: `nulls_are_refused_everywhere`, `kinds_are_checked`, `drawing_areas_draw`'s canvas.
  - toolkit_api: `a_change_needs_its_version` (exhaustive vs `#[non_exhaustive]` variants, a new enum, a struct's field, renumbering, `#[non_exhaustive]` taken away), `non_exhaustive_is_read_with_its_enum`, `the_interface_is_read_whole` (the new lines; `Theme::new` left out but `List::new` kept).
- **Mutants** (`k275-mutants.py` in the lane's scratch: each applied alone, the whole `cargo test --features c` run, restored): 21 run: **20 killed** (two of them only after a test was added for a first-round survivor), and one (21) showed a dead clause, which was taken out:
  1. `Role::Focus` -> `button_edge`; 2. `TextSelection` -> `panel` (**survived** the first round: no test drew a selection - `the_widgets_draw_in_the_roles_colours` now does); 3. `SelectionUnfocused` -> `title_focused`; 4. `Role::ALL` out of order; 5. `LineHeight` + 2; 6. the old pressed colour; 7. a canvas taken as a widget; 8. a widget in no window answered by its own kind; 9. THEME on every repeat; 10. THEME never; 11. an unknown role read as `Window`; 12. the flags swapped; 13. THEME connectable on any widget; 14. `*rgb` written before the error check; 15. `#[non_exhaustive]` kept until a blank line (**survived** the first round: the test's source had a blank line after the enum - a second source with none kills it); 16. a new enum's variants taken as breaking; 17. exhaustive additions allowed under the same major; 18. `Theme::role` locked away again (`Theme.*`); 19. the header's FOCUS renumbered; 20. the header's ALERT misspelt (missing); 21. a struct's field taken for a variant - first round **survived**, because the clause was dead: a field's owner never has a `pub enum` line, so the check could not matter. The clause was taken out (the comment says why) rather than tested.
- **The lock refusing breaking changes** (`k275-abi.py`: each change made to the real `toolkit.rs`, the real `the_toolkit_is_as_its_lock_says` run, the sources and the lock restored):

  | Change | Result |
  |---|---|
  | `Role::Alert` renumbered 13 -> 14, version kept | refused: "taken away or changed - the major version must go up (now 2.3)" |
  | the same with the minor raised, `TOOLKIT_LOCK=write` | refused: "the lock is not written: ... major ... (now 2.4)" |
  | `#[non_exhaustive]` taken from `Role`, minor raised, write | refused: major |
  | `Role::Alert` removed, write | refused: major |
  | `Theme::role` returning `Option<u32>`, minor raised, write | refused: major |
  | a variant `AppEvent::Bogus` added (exhaustive), minor raised, write | refused: "a variant added to an enum without #[non_exhaustive] - ... the major version must go up (now 2.4): app: AppEvent.Bogus" (before this branch: accepted as a minor) |
  | `Role::Link = 14` added, minor raised, write | accepted |
  | `Role::Link = 14` added, version kept, write | refused: "added - the minor version must go up (now 2.3)" |

  (A variant added to `Press` was tried first: `gui` itself stops building - its own `match` - which is the same protection from the compiler.)
- **Boots** (this branch's tree, TheKernel at 08de3a2d plus the two script changes):
  - `make gui64-test`: passed - `[notes] libtaajui 1.3`, `[notes] theme: dark, 14 colour roles; text F0D8A0 on 283044`, the sketch's four pixels (its edge now the dark theme's `EDGE`, 90A8C8), every notes step as before.
  - `make aarch64-gui-test`: passed - the same lines; `notes: 27 lines, its sketch on the screen as drawn`.
  - `make chooser64-test`: passed (its `libtaajui 1.3` line; notes and cchoose through the chooser as before).
  - `make quickboot64-test`: passed (the shell in 1.243 s).
- **Not booted**: a theme switched while notes runs (THEME's path on the machine). The display's `Contrast`/`Light` events reach libtaajui as before (gui64-test's high contrast and light steps, on the terminal and counter); the signal on top of them is host-tested only. A step would need the shell to switch the theme while notes has the focus - left for a later gui-test change.

## Not done

- **GTK** (K275's last part).
- **Themes beyond dark, light and high contrast** (accent colours, larger text; K231): the roles and metrics are what they would change, without changing the interface.
- **The fallback names**: none is needed yet (every role is 1.3's). The rule is written in the header and the guide; the first role added after 1.3 writes its fallback beside its define.
- **The shared `libtaajui.so.1`** was not rebuilt (`make taajui-shared64`): the four new names are `taaj_ui_*`, which its export filter keeps, and its SONAME stays `.so.1` (a minor change).
- The window server's own programs (edit, fileman, browse, chooser, display) still read `Theme`'s fields; they are TheTaaJ's and change with it. Moving them to roles is a cleanup for later, not needed for the promise.

## For the coordinator

- **Toolkit version at merge**: this branch is **2.3**. small-power-1 is **3.0** (unmerged). If small-power-1 merges first, this branch becomes **3.1**: `gui::toolkit::VERSION` (3, 1), `TOOLKIT_LOCK=write cargo test --test toolkit_api` in `gui/` on the merge (the union of both locks: no item overlaps), and the guide's history row "2.3" renamed "3.1" after small-power-1's 3.0 row. If this merges first, small-power-1 stays 3.0 (its `AppEvent::Dropped` is a major change by the new check too).
- **libtaajui 1.3**: any other branch raising `TAAJ_UI_VERSION_MINOR` (none on origin today) takes 1.4. The boot scripts' `libtaajui 1\.3` lines (gui-test.sh, chooser-test.sh) move with it.
- **TheKernel**: branch `k275-theme-1` (scripts only), on 08de3a2d.

## Testing note

```
cd gui && cargo test --features c && cargo test --test toolkit_api
make gui64-test
make aarch64-gui-test
make chooser64-test
```

| Look for | You should see |
|---|---|
| the host tests | 440 passed in the library (`ui::` 45, among them `the_theme_is_read_by_role_from_any_widget_in_the_window`, `the_theme_signal_comes_once_per_real_change`, `the_header_s_theme_numbers_are_the_toolkit_s`), `toolkit_api` 5 passed |
| a breaking change: in `gui/src/toolkit.rs` change `Alert = 13` to `Alert = 14`, run `cargo test --test toolkit_api` | it fails: "taken away or changed - the major version must go up"; put it back |
| `build/gui64.log`, `build/aarch64/gui.log` | `[notes] libtaajui 1.3`, `[notes] theme: dark, 14 colour roles; text F0D8A0 on 283044` |

By hand, in `make run64`: open Notes from the panel menu; in Settings press "light" in the Theme row: notes' widgets turn pale and the log says `[notes] theme changed: light, 14 colour roles; text 202430 on F2F0EA`; High contrast "on": `[notes] theme changed: high contrast, ...; text FFFFFF on 000000`; off again: `theme changed: light`. The sketch's frame follows (the theme's edge colour); its paper and bars are notes' own colours and do not.

Reviewed (the whole diff, `git diff --cached`, before committing): correctness of each role against the field the widgets draw with (held by pixel tests); error paths - every C call checks NULL first, then the handle (stale, canvas = kind), then the number, and writes `*rgb` only on success; no panic path (no indexing: `ALL.get`, `u32::try_from`); bounds - roles and metrics as `c_int` from negative to `MAX`; races - the theme read under `with`'s flag as every call, and the THEME handler runs with nothing held (a test reads the theme inside it); capability rules - nothing new is reachable (the theme is the window's own state, no new channel or name); the lock checker's attribute state reset on every non-attribute top-level line (mutant 15); no debug output left (notes' two lines are its log, read by the boots). Found by the review: the dead clause of `exhaustive_variants` (mutant 21: taken out), the header not saying that the first THEME may come right after the window opens (a window starts dark; a light session's display says so at once - added to "The theme").
