# widgets-1: the missing UI elements - drop-down, radio buttons, tabs, progress bar, slider, spin box, tooltips, toolbar and status bar, in Rust and C

*Journal entry · MaK-WSL, 2027-01-01 (the user: "add the missing UI elements next", so app developers have the usual set). On `look-1` (6b6d3d908). TheTaaJ: `gui/src/widgets.rs` and `gui/src/widgets/` (new), `gui/src/ui/` (libtaajui), `libc/include/taaj/ui.h`, `user/src/app.rs`, `gui/tests/toolkit_api.rs`, `gui/toolkit.lock`, `docs/app-guide.md`; the rest as each group below says.*

## Why

An app developer on TheTaaJ had a label, a button, a one-line field, a list, a tree, a grid, menus and dialogs - but none of the everyday elements every other toolkit has: a drop-down, radio buttons, tabs, a progress bar, a slider, a spin box, tooltips, a toolbar, a status bar. Each program made its own (the settings window's pages are buttons; the clock draws its own bar). This branch adds them to the toolkit, in Rust and in C, each looking and behaving the same in both, themed, keyboard-complete and spoken - so that apps need not.

## Design (written first, reviewed before any code)

### What exists, and what is stable

- **Rust** (`gui::toolkit::VERSION` 3.2): `gui::widgets` - `Form` (a `Vec<Widget>`, a focus, Tab), `Widget` (`Label`, `Button`, `Field`, `List`), `TextField`, `List`, `Tree`, `Grid`, `Menu`, `MenuBar`, `Dialog`; `gui::toolkit` - `Button`, `Label`, `Theme::role`, `Role`, `Metric`; `taaj::app::App`. Every public item of `widgets.rs` and `app.rs` is in `gui/toolkit.lock`.
- **C** (libtaajui 1.3, `taaj/ui.h`): boxes, a scroll area, label, button, entry, check box, list, text view, drawing area; one loop, signals, timers. Each C widget wraps the Rust one (`Kind::Entry(TextField)`, `Kind::List(List)`), so both look and behave the same.
- **Popups** (K233, k233-popup-1, qt-popup-2): a program asks a MENU or TOOLTIP popup of its window on the window's own channel (`taaj::window::Window::popup`, libc's `taaj_window_popup`). The display places it beside an anchor in the window, flips and slides it onto the screen, sends PLACED, routes a MENU's keys and pointer to it while open, ends it (POPUP_DONE) on a press outside, its window losing the focus, moving or closing. A TOOLTIP takes no input; any press ends it and goes on to what it hit. Qt's combo lists and tool tips already use this; this branch is the toolkit's own first user.

### Rules kept

- **Additive only.** `Widget`, `FormEvent`, `AppEvent` are exhaustive enums: a variant added to any would be a major version (a program's `match` stops compiling). So nothing is added to them. The new elements are new types, a new `#[non_exhaustive]` enum `Control` that holds them, and new methods - toolkit **3.3** (the app guide's "minor + 1"; greet, settings, edit and the rest build unchanged). libtaajui goes to **1.4**: new functions and constants only - `struct taaj_ui_event` keeps its 56 bytes (`notes.c` and `tests.rs` check its size); a slider's or spin box's new value comes in `event->index`, the field a list's SELECTED already uses.
- **Looks:** every colour by the theme's fields behind `Role` (the window, text, button, edge, border); the **accent's `focus` shade** for focus rings, a slider's and progress bar's fill, the chosen radio's dot and the current tab's mark; the **selection** colours (`Role::Selection`, `SelectionText`, `SelectionUnfocused`) for the lit row of a drop-down's list, as `List` does. High contrast needs nothing of its own: its theme's fields are yellow on black, and each element is checked in it. Sizes from `Theme::metric` (the text's height, a list's row, the scroll bar), so a theme with larger text moves them.
- **Keyboard-complete**, each with a visible focus ring in `focus`; **spoken** as `Form::spoken` says the old ones: "NAME, ROLE, STATE" - e.g. "Colour, red, combo box, 1 of 3", "Size, large, radio button, 3 of 3", "Volume, 40, slider, 0 to 100".
- **Fast:** no allocation in any `draw` (text is drawn from the `String`s kept; the spoken text is made only when the screen reader asks, once per event); the indeterminate bar's animation draws and damages only its own rectangle (C) or asks the program to draw (Rust, the program's own loop); a popup's pixels are only the list's.

### The shape in Rust (toolkit 3.3)

Each element is a plain struct in a file of its own under `gui/src/widgets/` (re-exported as `gui::widgets::*`; `toolkit_api.rs` reads the new files as part of `widgets`), usable alone like `Grid` - `new(rect, ...)`, `key`, `pointer`, `draw(surface, theme, focused, glyphs, format)`, `spoken()` - or put in a `Form` as a `Control`:

| Element | Rust | What it answers (`ControlOutcome`) |
|---|---|---|
| Drop-down | `ComboBox::new(rect, &[&str])`; `items`, `set_items`, `selected`, `select`, `is_open`, `open`, `close`, `list_rect`, `draw_list` | `Selected(i)`: the choice changed (arrows closed, or Enter/click in the open list); `Redraw`: opened, closed, the lit row moved |
| Radio buttons | `RadioGroup::new(rect, &[&str], vertical)`; `selected`, `select`, `option_rect` | `Selected(i)` |
| Tabs | `Tabs::new(rect, &[&str])`; `selected`, `select`, `tab_rect`, `page_rect` | `Selected(i)` |
| Progress bar | `ProgressBar::new(rect)`; `set(done, total)`, `set_busy(bool)`, `fraction`, `frame(now_ms, still)` | never focused |
| Slider | `Slider::new(rect, min, max, step, vertical)`; `value`, `set_value` | `Changed` |
| Spin box | `SpinBox::new(rect, min, max, step)`; `value`, `set_value`, `field_text` | `Changed` |
| Toolbar | `Toolbar::new(rect, &[&str])`; `count`, `button_rect` | `Activated(i)`: a button pressed |
| Status bar | `StatusBar::new(rect)`; `set_text`, `text` | never focused |

`ControlOutcome` is `#[non_exhaustive]`: `Nothing`, `Redraw`, `Selected(usize)`, `Activated(usize)`, `Changed`.

**In a form.** `Form` gets a private list of controls and these methods (its fields stay as they are, `Form::new` unchanged):

- `Form::add(control) -> usize` and `Form::add_before(control, widget) -> usize`: the control's index, `CONTROL_BASE + n` (`pub const CONTROL_BASE: usize = 1 << 16`, far above any form's widget count; not `CONTROL`, which `gui::protocol` already names), so an index never moves when widgets are pushed later. Tab visits it at the end, or just before `widget`.
- `control(i)`, `control_mut(i)` -> `Option<&Control>`; the app matches `Control::Combo(c)` and the rest.
- Its events are the form's existing ones: `Selected(i, n)`, `Activated(i, n)`, `Changed(i)`, `Redraw` - no new `FormEvent`. `focus()` and `set_focus` take a control's index as a widget's.
- `Form::key_with(key, shift, control)`: as `key`, with Ctrl known - Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+PageUp and Ctrl+PageDown switch the page of the form's first `Tabs` wherever the focus is (`key` is `key_with(.., false)`).
- `Form::set_page(index, tabs, page)`: the widget or control `index` is on page `page` of the `Tabs` control `tabs` - drawn, focused and pointed at only while that page is shown. A page switched away from takes the focus with it to the tab bar.
- `Form::escape() -> FormEvent`: an open drop-down list closes (`Redraw`); else `Nothing`, and the program does what Escape did before. `Form::end_list(&self)` closes it through a shared borrow (the App, at a draw, when the display ended the popup).
- An open list is **modal**, as a menu is: while it is open the pointer is the drop-down's (a press outside only closes it, and reaches nothing under it), and Tab closes it and moves on.
- `Form::set_tooltip(index, text)`: a tooltip for any widget or control ("" removes it); `Form::tooltips()` lists each shown one's index, place and text. The timing - 600 ms after the pointer rests on one or the keys focus one; gone with a press, a key, Escape, the pointer moving off - is `gui::tooltip::Tooltips`, kept by whoever owns the loop (the App, libtaajui).
- `Form::spoken()` says controls too.

**Popups from `taaj::app`.** `App` already owns the window and its events; it gains private state and does the popups itself, so a program's loop stays `app.next()` -> `form.key/pointer` -> `app.draw(&form)`:

- `App::draw(&form)` (and `draw_with`): after the form, if `form.popup()` says a drop-down is open, the App asks a MENU popup of its window (`Window::popup`, edge BELOW, anchored on the combo's rectangle, as big as the list) and draws the list in it with `form.draw_popup`. A popup already open for the same list is only drawn again. If the display refuses it (the window not focused, no room), the list is drawn over the window where `ComboBox::list_rect` says - Menu's way, the way the host tests see.
- Its events come through `next`: the popup's channel is waited on with the window's. Keys to the popup (the display sends the keys of a window with an open menu to its menu) are the window's keys. A pointer over the popup becomes `AppEvent::Pointer` at the same place of the list's inline rectangle (`list_rect`), so the form hit-tests one list wherever the display put it. POPUP_DONE (a press outside, the window moved or unfocused) becomes `AppEvent::Theme` - "draw again", which every program following the guide does - and the App closes the list at that draw (`form.end_list`). (Turning it into Escape, the first design, was found by its review to close programs whose Escape quits.) Escape while the list is open is taken by the App and becomes `Theme` too; Escape that sends a shown tooltip away is taken and becomes nothing (the tooltip's popup just closes).
- Tooltips: at each draw the App gives `form.tooltips()` and the focus to its `Tooltips`, asks the display for every pointer move (`Window::motion`) while there are any, and `next` waits at most until the next one is due; then it opens a TOOLTIP popup below the widget, in the theme's border, button and button-text colours. The display caps a tooltip at 480 x 160 and has no fallback: refused, it is not shown.
- New, additive, in the lock: `App::control` (pub field: Ctrl held, as `shift`, from the key-code's CONTROL bit - Ctrl+Tab's bytes are a plain Tab), `App::reduce_motion`, and `App::handle(&mut self, form: &mut Form, event: &AppEvent) -> FormEvent` - a key, pointer, wheel or Escape given to the form as the guide's loop does (with `shift` and `control`), for programs that want one line.
- With the input method on, Ctrl+Tab may be the input method's before the window's; then only Ctrl+Page Up and Down switch tabs.

### The shape in C (libtaajui 1.4)

New widget kinds, each wrapping the Rust struct (so looks, keys and limits are one code), made and set GTK's way:

```c
taaj_ui_widget *taaj_ui_combo_new(taaj_ui_app *app);
int taaj_ui_combo_append(taaj_ui_widget *combo, const char *text);  /* its index */
int taaj_ui_combo_selected(taaj_ui_widget *combo);                  /* -1: none */
int taaj_ui_combo_select(taaj_ui_widget *combo, int index);
int taaj_ui_combo_get(taaj_ui_widget *combo, int index, char *buffer, size_t size);
/* SELECTED (event->index) when the user changes it. */

taaj_ui_widget *taaj_ui_radio_new(taaj_ui_app *app, int vertical);  /* one group */
int taaj_ui_radio_append(taaj_ui_widget *radio, const char *label);
int taaj_ui_radio_selected(taaj_ui_widget *radio);
int taaj_ui_radio_select(taaj_ui_widget *radio, int index);          /* SELECTED */

taaj_ui_widget *taaj_ui_tabs_new(taaj_ui_app *app);
int taaj_ui_tabs_append(taaj_ui_widget *tabs, const char *title, taaj_ui_widget *page); /* owns page */
int taaj_ui_tabs_selected(taaj_ui_widget *tabs);
int taaj_ui_tabs_select(taaj_ui_widget *tabs, int index);            /* SELECTED */

taaj_ui_widget *taaj_ui_progress_new(taaj_ui_app *app);
int taaj_ui_progress_set(taaj_ui_widget *progress, uint32_t done, uint32_t total);
int taaj_ui_progress_set_busy(taaj_ui_widget *progress, int busy);  /* indeterminate */

taaj_ui_widget *taaj_ui_slider_new(taaj_ui_app *app, int32_t min, int32_t max, int32_t step, int vertical);
taaj_ui_widget *taaj_ui_spin_new(taaj_ui_app *app, int32_t min, int32_t max, int32_t step);
int taaj_ui_value_get(taaj_ui_widget *widget);        /* a slider's or spin box's value */
int taaj_ui_value_set(taaj_ui_widget *widget, int32_t value);  /* clamped, stepped */
/* CHANGED with event->value. */

taaj_ui_widget *taaj_ui_toolbar_new(taaj_ui_app *app);
int taaj_ui_toolbar_append(taaj_ui_widget *toolbar, const char *label); /* CLICKED, event->index */
taaj_ui_widget *taaj_ui_statusbar_new(taaj_ui_app *app);
int taaj_ui_statusbar_set_text(taaj_ui_widget *statusbar, const char *text);

int taaj_ui_widget_set_tooltip(taaj_ui_widget *widget, const char *text); /* NULL or "": none */
/* The screen reader's words for a widget ("Volume, 40, slider, 0 to 100"), snprintf's way. */
int taaj_ui_widget_get_spoken(taaj_ui_widget *widget, char *buffer, size_t size);
```

A slider's or spin box's CHANGED carries the value in `event->index`. `Kind::sends` says which signals each sends (CONNECT of another stays `TAAJ_UI_EKIND`). Inside the library: a tab bar's pages are its children - all are laid out under the bar (switching shows one already placed), only the shown one is drawn, hit and in the Tab order; Ctrl+Tab and Ctrl+PageUp/Down go to the tabs the focus is inside (else to the window's first tabs). The window's open drop-down or tooltip is a popup of libc's (`taaj_window_popup`), waited on in the loop with the windows by `poll` on their descriptors (`taaj_window_fd`) - not in 20 ms slices; hover reports come by a new libc call, `taaj_window_motion`; its keys and pointer are routed as in Rust, POPUP_DONE closes the list. The tooltip's 600 ms is a deadline the loop's wait takes as it takes a timer's. The busy bar's animation is a library timer, at most 20 frames a second, drawing and damaging only the bar; it stops under high contrast and reduce motion.

**Reduce motion.** Windows are not told it today (the display keeps it for its own animations). This branch adds window event 31 `ReduceMotion(on)` (not `Motion`: `Request::Motion` is the hover request), sent as `Contrast` is (at opening, at a popup's opening, on a real change, on the restart re-send), read by `taaj::app` (`App::reduce_motion`) and libtaajui (the indeterminate bar then shows a still pattern), and to libc as `TAAJ_WINDOW_REDUCE_MOTION` (21).

**Not in this branch, said so:** the Rust toolkit has no check box widget of its own (the C one is libtaajui's), and no element has a disabled state. Numbers a slider or spin box shows are written into a fixed buffer, never with `format!`, in `draw`. The toolbar is one stop of the Tab order, its buttons moved between with the arrows; in an open drop-down list, Tab closes the list and moves on.

### Tests planned

Host, in gui, per element: its pixels (dark, light, high contrast, an accent: the focus ring and the fill in `focus`, the selected row in the selection colours), keys, the pointer, values and limits (min/max/step, a typed spin value refused, clamping, an empty drop-down, one with more rows than fit), the spoken text, the `Form` integration (Tab order, pages, Ctrl+Tab, `escape`, tooltips' serials) and no change for a form with no controls. libtaajui's the same through the C names in `gui/src/ui/tests.rs`, with the memory backend grown popups (a list's events routed, POPUP_DONE, a refused popup drawn inline). `toolkit_api.rs` holds the lock; coverage: gfx 100, gui at its floor. In a boot: a small `widgets` demo in `user/src/bin/` with every element, started from the terminal in `gui64-test` and `aarch64-gui-test`, driven by keys (each step logged) and pictured; `monitors64-test`; the C programs' boot (`notes`) as libtaajui changes.

## What changed

### Group 1: the drop-down and tooltips (commit 1)

- `gui/src/widgets/combo.rs` (new): `ComboBox` - the box, and its list (the toolkit's `List`, so its keys, rows, scrolling and selection colours are the list's) opening under it, at most `COMBO_ROWS` (8) rows. `List::draw` became `draw_at(.., dx, dy)` so the same list draws at a popup's (0, 0).
- `gui/src/widgets.rs`: `Form` holds controls (`Control`, `#[non_exhaustive]`), indices `CONTROL_BASE + n`, in the Tab order where added; `key_with` (Ctrl), `wheel`, `escape`, `end_list`, `popup`, `draw_popup`, `set_tooltip`, `tooltips`, `set_page` (used by tabs, group 2). An open list is modal; Tab or the program moving the focus closes it.
- `gui/src/tooltip.rs` (new, not stable): when a tooltip shows, the same for both toolkits.
- `user/src/app.rs`: `App` shows the list and the tooltip in popups (K233), waits on their channels with the window's, turns their events into the window's; `App::control`, `App::handle`.
- libtaajui 1.4 (`gui/src/ui/`, `taaj/ui.h`): `taaj_ui_combo_*`, `taaj_ui_widget_set_tooltip`, `taaj_ui_widget_get_spoken`; the loop polls windows and popups together (`wait_any`); libc gained `taaj_window_motion` (`taaj/window.h`) for hover reports.
- `user/src/bin/widgets.rs` (new) and `user/manifests/widgets.manifest`: the demo; on gui64-test's and aarch64-gui-test's disks, and booted by `gui-test.sh` (kernel), which now also expects libtaajui 1.4 (and `chooser-test.sh`).
- Versions: toolkit 3.3 (`gui/toolkit.lock`, app guide history), libtaajui 1.4.

### Group 2: radio buttons and tabs (commit 2)

- `gui/src/widgets/radio.rs` (new): `RadioGroup` - options one under another or side by side, one chosen, one stop of the Tab order, the arrows choosing (round at the ends); the ring and dot drawn by `disc`, a circle by whole pixels, symmetric at every size.
- `gui/src/widgets/tabs.rs` (new): `Tabs` - the bar; `turn` (the next or last page, round), `remove`.
- `Form`: `Control::Radio`, `Control::Tabs`; `set_page` now works - a widget or control on a page shows (is drawn, pressed, in the Tab order, given a tooltip) only while its page is shown; Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+Page Down/Up turn the tabs the focus is on a page of, or the form's first; the focus on a hidden page goes to the tabs.
- libtaajui: `Kind::Radio`, `Kind::Tabs` (the bar and a page widget per title, owned as a container's children; every page laid out under the bar, only the shown one hit, drawn and in the Tab order; a destroyed page takes its title); `taaj_ui_radio_*`, `taaj_ui_tabs_*`; Ctrl+Tab and Ctrl+Page Up/Down.
- The demo has two pages: "Choose" (the drop-down, the name, OK) and "Adjust" (radio buttons, Small, Medium, Large); gui-test turns the pages with Ctrl+Tab and Ctrl+Page Up and chooses a size with Down.

### Group 3: the two toolkits level (commit 3)

The coordinator's check of the code (app-template-1) found the toolkits unequal: Rust had no stable check box, multi-line text or scroll area, which C has; C had no menu bar, menu or dialog, which Rust has. This group makes each have the other's.

- Rust: `gui/src/widgets/check.rs` (`CheckBox`), `textarea.rs` (`TextArea`: libtaajui's text view, whose module is now built without the `c` feature too - `gui::textview` - so both toolkits edit text the same way), `scroll.rs` (`ScrollArea`: a form of its own, laid out from the area's corner and moved as it scrolls, drawn through a region of the surface cut at the area's edge; Tab walks through it and out; the focus kept in view; `inside(area, widget)` names its widgets in the outer form's events - `ControlOutcome::Inner` carries them out). `MenuBar::add_menu`, `add_entry`, `set_area`, `titles` and `spoken`, `Menu::spoken`, `Dialog::spoken`, for libtaajui to build on and the screen reader.
- libtaajui: `Kind::MenuBar` (in the tree; F10 opens the window's first), `Kind::Menu` and `Kind::Dialog` (in no tree; opened over a window). While one is open it is the window's **overlay**: it has the keys and the pointer, and is drawn last. ACTIVATE says what was chosen; a bar's `index` is `TAAJ_UI_MENU_ITEM(menu, item)`. A dialog's button labels are kept for the program's life (the toolkit's buttons hold `&'static` labels), each text once, at most 256.
- The demo: pages "Notes" (a text area) and "List" (twelve buttons in a scroll area), and a "Bold" check box; gui-test checks each by the keys.

### Group 4: a password field and a split pane (commit 4)

- Password: no new element - a field made one, `TextField::set_password(true)` (in C `taaj_ui_entry_set_password(entry, on)`). As first built it drew `*` and said "password, 6 characters"; the hardening below (the same commit) replaced both - dots, "password field, 6 characters" - and `text()` of a password is now empty, read by `secret()`. It gives no `selected_text`, so neither a copy nor a cut takes it, in Rust or C. The form and libtaajui both speak a field through `spoken` now.
- Split pane: `gui/src/widgets/split.rs`, `SplitPane` (`Control::Split`): two sides either side of a 6-pixel divider (`DIVIDER`), side by side or one over the other. The divider is the control - a Tab stop, lit in the accent's focus shade with the focus or while dragged; the arrows along the split move it 8 pixels (Shift 64), Home and End to its ends; dragged by the pointer from where it was taken. Each side keeps `least`. In Rust the sides are the program's (`first()`, `second()`, laid out again at `Changed`); `Control::rect` is the divider, so a press on a side's widget is that widget's. In libtaajui `Kind::Split` owns two children and lays them out: the divider starts in the middle, `taaj_ui_split_set_position` is kept to the next layout (which has the room to keep it in), a side destroyed leaves its place to the next added, CHANGED when the user moved it; a press on a side's empty room does not take the focus to the divider.
- The password field hardened to installer-gui-1's security review (its blocker B2, passed on by the coordinator), as the installer builds on it: never spoken ("password field, N characters"); drawn as dots - squares drawn, not a glyph, so every font shows the same - with a "show" toggle off by default (`set_shown`, `taaj_ui_entry_show_password`); copy and cut refused; its characters zeroed (volatile writes) when cleared, replaced or dropped, and the room after them zeroed after every removal (a removal shifts the tail and leaves the old last character behind); its room grown by the field itself (`make_room`: the characters moved, the old room zeroed before it is let go - a Vec's own growth frees the old room as it is), and a fresh room taken when it becomes a password (the old, which may hold what was deleted while plain, wiped whole); a clone gets a room of the same size (Clone written by hand); a paste's split-off tail zeroed; libtaajui's own copies - a C string given to `taaj_ui_entry_set_text`, a paste - held as `Secret`s; `text()` empty for a password, read by `secret()` - a `Secret`, zeroed when dropped, whose `Debug` shows only the length; in C `taaj_ui_entry_get_text` copies through a `Secret` into the caller's buffer, which ui.h says the caller wipes. There is no undo in a field to keep copies. A test for each, in Rust and C.
- The demo: a fifth page, "Panes": a split with a password field on its left; gui-test types a password (the log says only its length, and the test fails if the text reaches the log) and moves the divider with Right.

### Group 5: a progress bar, a slider and a spin box (committed with group 4)

- Rust: `gui/src/widgets/progress.rs` (`ProgressBar`, `Control::Progress`: done of total in the accent's shade with the per cent over it when a line of text high; busy, a third-wide band moved by `frame` every `FRAME_MS`; `set_still` stripes it and stops it; never focused), `slider.rs` (`Slider`, `Control::Slider`: across or up and down, up more; steps from `min`, `max` always reachable; dragged from a press anywhere on it), `spin.rs` (`SpinBox`, `Control::Spin`: a field of digits and two buttons; what is typed is taken at Enter, an arrow, a button, or the focus leaving - by Tab the form says `Changed(index)`; outside the range at the nearer end, not a number the value again). The wheel steps a slider or spin box under the pointer. `number_text` writes the per cent without allocating, as the bar is drawn each frame.
- Reduce motion reaches programs: the display told no window of it (only its own animations stopped). Window event 31, `Event::ReduceMotion(bool)` (after look-1's ACCENT, 30; provisional, checked at merge as that was), sent when it changes, to a new window while it is on, and to every kept window after a restart; `idl/window.idl`'s `ReduceMotion`; libc's `TAAJ_WINDOW_REDUCE_MOTION` (21); `App::still()` (reduce motion or high contrast); the exhaustive matches in `counter`, `edit` and `ime` list it.
- libtaajui: `Kind::Progress`, `Kind::Slider`, `Kind::Spin`; `taaj_ui_progress_*` (the program pulses a busy bar, as GTK's does; a still bar's pulse says 0), `taaj_ui_slider_*`, `taaj_ui_spin_*` (`_get` into an `int *`: a value may be negative, and the answer is 0 or an error); busy bars set still at each draw from the window's reduce motion and contrast; a spin box commits when the focus leaves it by Tab or a press (CHANGED).
- The demo: a sixth page, "Values": a slider (the volume, which the work bar follows), a spin box, a busy bar that moves unless `App::still`.
- Groups 4 and 5 are one commit: group 5's edits went into the same files before group 4's boots ended, and splitting them after would have committed a tree never built.

### Group 6: a toolbar and a status bar

- Rust: `gui/src/widgets/toolbar.rs`, `Toolbar` (`Control::Toolbar`): a row of flat buttons, one Tab stop - Left and Right (round), Home, End move the lit button, ringed in the accent's focus shade with the focus; Enter or space presses it, `FormEvent::Activated(index, button)`; a press is a click where it is let go, as a `toolkit::Button`'s. Buttons past the bar's right end are neither drawn nor reached (`shown`), so a narrow window never hides a lit button; `natural_width` holds them all. `StatusBar` (`Control::Status`): a line of text under a line in the border colour, set by the program (its room reused), never focused, said "status: TEXT".
- libtaajui: `Kind::Toolbar` (focusable when it has a button; CLICKED with `event->index`, as a menu's ACTIVATE carries its item), `Kind::Status`; `taaj_ui_toolbar_new`, `taaj_ui_toolbar_append` (at most 32 buttons, labels at most 64 bytes, the index back), `taaj_ui_statusbar_new`, `taaj_ui_statusbar_set_text`.
- The demo: a toolbar on the Values page (Mute, Half, Full set the volume) and a status bar along the window's foot on every page, saying the volume; gui-test presses Full by the keys.

## Not done

- The date picker and the colour picker (the brief's "only if time allows"): not built.
- The demo's toolbar is said as "Work, Mute, toolbar button, 1 of 3": a Rust form names a control after the label before it, and the toolbar's nearest is the work bar's. A label of its own (or a form with no label for it) is for the demo's next change.
- libtaajui has no way to tell the screen reader a status bar's new text (it is never focused, and the library has no "say"); the Rust demo says it with `App::say`. A polite announcement on `taaj_ui_statusbar_set_text` is for the reader's own work.
- A press on a toolbar's button, a slider or a split's divider whose release comes while a Rust form shows another page (the form sends no reports to a hidden page's controls) leaves it held: the next move over it with no button may count as the release. libtaajui's grab does not have this.

- A password shown by its "show" toggle, in a script past U+0300, is laid out by `text_line` in scratch it does not zero (found by the group 4-5 review; only while shown, which the user chose). Dots, the default, use none.
- A progress bar is never focused, so a screen reader hears it only through the program (`App::say`) - as GTK's is not a Tab stop either; a polite "progress, N %" on change is for the reader's own work.
- A spin box's typed or set value is kept in the range but not put on a step (as GTK's spin button by default): the steps are what the keys, buttons and wheel move by.
- A split's place asked for wider than the room stays asked (`wanted`) until a layout holds it - documented in ui.h; a later resize may move the divider there.

- Sizes that do not come from `Metric`: the radio mark (16 px), the tabs' padding, `Tabs::height()` and `ComboBox::height()` take no theme - the same in every theme today; a theme with bigger text would want `height_for(&Theme)`s, added beside them.
- Writing `ComboBox.rect` directly (a `pub` field) does not move its list; `set_rect` does (the docs say so).
- A drop-down or a tooltip inside a `ScrollArea` is not shown (the outer form looks only at its own controls); scroll areas in scroll areas are not supported (`inside` numbers one level). An area cut by the window's left or top edge draws nothing inside.
- A menu bar inside a C scroll area draws its open menu unscrolled (put menu bars in the window's top box). A dialog's kept button labels outlive the app (`taaj_ui_app_destroy`) - at most 256 x 64 bytes per app made.
- C's menus and dialogs are drawn over the window, not in the display's popups, so a menu cannot pass the window's edge; a dialog asks no typed answer (Rust's `Dialog::asking`).
- A split pane's drag whose release goes elsewhere (the page turned, a C menu opened mid-drag) keeps the divider lit until the pointer next moves over it with no button held.
- libtaajui has no `taaj_ui_radio_count`/`_get` nor `taaj_ui_tabs_count` to match the drop-down's: additive, later.

## Bugs

1. **look-1 left a libtaajui host test failing** (found at this branch's base, 6b6d3d908, before any change). Evidence: `cargo test --features c` in `gui/`: 557 passed, 1 failed - `ui::tests::the_theme_signal_comes_once_per_real_change` at `tests.rs:1793`, "left: 4, right: 3". Cause: look-1 added a step that changes the accent (one more THEME signal, a real change) but left the test's final count at 3. Fix: 4, with a message saying why. Proof: the test passes, and the count is the number of real changes the test makes.
2. **The manifests list out of order** (mine, group 1): `widgets` was put after `wifi`; `make user-files-check` (before every user build) refused it - "not in byte order of the names". Fixed: before `wifi`.
3. **The C drop-down took no clicks** (mine): libtaajui's pointer dispatch had no arm for the new kind, so a click on a drop-down did nothing; found by the host test `a_drop_down_s_list_is_a_popup_driven_by_keys_and_the_pointer` ("the list opened as a popup", 0 popups). Fixed: `Kind::Combo` in `pointer`.
4. **Found by the code review of group 1** (an independent reviewer, reading the diff), each fixed and tested:
   - The open list's 1-pixel edge was drawn in the accent's `focus` shade - the same colour as the lit row (`Role::Selection`) in the dark, light and high-contrast themes, so the lit row ran into the edge, and the boot test's picture check (edge colour not inside) could never pass. Now the edge is the theme's border colour (the ring in the accent stays the box's); `combo.rs`'s test asserts border and selection differ.
   - A shown tooltip outlived its widget: `Tooltips::set` dropped a target gone, moved or retitled but left the tooltip shown (only a press or a key ended it). Now `set` ends it; tested for each of the three.
   - Tooltips showed after a click, at a window's opening and on a program's `set_focus`: any change of focus counted as "the keys moved it". Now `focus(.., keyed, ..)` is told: App and libtaajui pass whether Tab came since the last draw. A C test clicks a widget with a tooltip and sees none.
   - A container's tooltip hid its children's in C (the first target holding the pointer won; libtaajui lists containers first): now the last, the innermost.
   - The boot test's Escape check passed even if Escape failed (Enter's "list closed" line matched). App now logs why a list ended ("closed by Escape", "ended by the display"); the script waits for the Escape line and checks the name typed came after it.
   - libtaajui's loop could deliver a new window's event to a handle a handler had just destroyed (a backend slot reused in the same turn); each event now checks the window or popup is still the handle's (`still_waited`).
   - libtaajui's draw allocated per frame with tooltips (the tree and every tooltip's text copied): the tree walk now reuses a kept list and the texts are borrowed.
   - A drop-down's list stayed open when the program moved the focus (Rust: modal, keys elsewhere; C: popup gone, list open). Both close it now.
   - `Form::set_page` with no tabs hid a widget for good: now it does nothing unless `tabs` is a Tabs control. `OpenList` and `Tip` are `#[non_exhaustive]`, so a field can be added in a minor version.
   - Docs said Escape on a tooltip gives `AppEvent::Theme`; it gives nothing (the right behaviour) - the docs were fixed. A test that claimed a redraw does not ask a refused popup again did no redraw; it does now. A wheel test claimed a list scrolls and never saw it; it does now (20 items).
   - The demo's "Colour" label named the name field too: the field has its own "Name" label.

5. **The disc had no pixels 2 wide** (mine, group 2): `disc` measured the next pixel out from the middle as an odd circle's (at 2 * half + 2 in twice the coordinates) for every width, so an even circle's first pixel each side was tested one pixel too far out: a 2-pixel disc was empty and even ones a pixel thin each side. Found by `a_disc_is_round_and_symmetric` ("2: the middle", 0 not 1). Fixed: the next pixel's centre is at 2 * half + 1 for an even width. Proof: the test at widths 1, 2, 5, 8 and 16.
6. **Found by the code review of group 2** (an independent reviewer, reading the diff), each fixed:
   - libtaajui let the program give the focus to a widget on a hidden page (`taaj_ui_widget_grab_focus` checked only the kind): the keys went to a widget not drawn. Now `TAAJ_UI_EINVAL`; tested.
   - A side-by-side radio group's asked size took the height a layout had stretched it to, so the size a window asked only grew. Now its own row's.
   - ui.h and the app guide said only the shown page is laid out; all are (so that turning shows one already placed). The docs say so now, and a drawing area on a hidden page is no longer asked to draw until its page shows (it stays wanted).
   - A test said a click where a hidden entry would be does not reach it, and clicked nowhere. It clicks now, and a click on a page's empty room no longer gives the focus to the tab bar (the hit under the bar is the page's widget or none).
   - The shown tab's face was filled one or two rows below the bar, over a widget placed flush under it: now inside the bar.
   - Rust: tabs on a hidden page of other tabs gave the focus to the form's first widget, not the outer tabs: the walk goes up now; tested (`tabs_in_tabs_give_the_focus_to_the_outer_ones`).
   - Ctrl+Tab with no tabs did nothing in Rust but moved the focus in C: both move it now (Ctrl+Page Up/Down go to the focus as without Ctrl).
   - Titles and options past their bar's or group's end were drawn and pressed outside it: cut at its edge.
   - The screen reader named a control by a label on a hidden page: skipped now. Radio buttons and tabs now say their state ("checked", "selected"), not only imply it.
   - A radio group with none chosen showed no focus: the ring goes round the first.
   - The boot test pictured the second page and never looked at it: the picture is gone (the log lines check it); its comment describes the new steps.
7. **Found in group 3's own tests** (mine): the dialog test asked for its edge at x 40, reckoning a cell 8 pixels wide; the message made it wider (the dialog's width follows the message), and the pixel was the panel. The test now reckons the width as `Dialog` does. The scroll area kept the focused button flush with its edge: a 4-pixel margin now, the tests held to it.
8. **Found by the code review of group 3** (an independent reviewer), each fixed unless said:
   - The reviewer read `gui/toolkit.lock` while it was being written again and saw entries gone; the lock as committed only grows (checked: `git diff` has no `-` lines).
   - A drop-down inside a scroll area opened a list nobody drew, which then took the pointer and let Escape through to the program. Its list no longer stays open there (it is chosen by its keys); the docs say so.
   - `ScrollArea::form_mut().set_focus(..)` while the outer focus was elsewhere drew a second ring: the inner form is drawn without its focus unless the area has the outer one.
   - Tab stuck in a form whose only stop is a scroll area (round to the same index did nothing): it goes in again at the first.
   - libtaajui's overlay: destroying a box that held the open menu bar left the window busy; one menu could be opened over two windows; a window destroyed left its menu "open". Now the destroyed subtree is checked, a menu or dialog open elsewhere is `TAAJ_UI_EBUSY`, and a destroyed window closes what was open over it; tested.
   - The wheel reached a list under an open menu or dialog: not now; tested.
   - Menus and dialogs could be added to a box (laid out at 0 x 0): `TAAJ_UI_EKIND`; tested.
   - A refused fifth dialog button still kept its label, and a label could be 64 KiB: the count is checked first and labels are at most 64 bytes; tested. The kept labels outlive an app destroyed and made again (at most 256 x 64 bytes each time) - left, said in Not done.
   - Every pointer move over an open dialog redrew the window: only a change of the buttons does. Tooltips stayed over a menu opened by F10 or a click on a title: closed now, as for menus and dialogs.
   - `inside` could overflow a 32-bit `usize` past 127 controls: a debug assertion and the docs' limit.
   - Tests: the open menu's edge and lit entry are checked exactly, and in high contrast.
   - Not fixed, said in Not done: a menu bar inside a scroll area draws its menu at the wrong place.
9. **The demo's boot never reached its first key** (mine, group 1; found by the first gui64-test run of groups 1-3). Evidence: `gui-test.sh: 1309: 4: parameter not set`, the test failing before `widgets` booted. Cause: the new block named its log `"$4.widgets"`, but the script's `set -- $ASKS` (the ask checks, further up) had replaced the positional parameters, and `set -u` stops at an unset `$4`; a later `LOG=$4`, put back after the block, had the same fault. Fix: `MAIN_LOG`, kept from `$4` at the top, used by both. Proof: `sh -n`, and the boots below.
10. **Found by the aarch64-gui boot of groups 1-3**: the widgets boot's waits for the check box, the notes and the scroll area ran out ("never saw '[widgets] says: Size  Bold  check box  not checked'"), though the log had each line. Cause: a `see:` word's commas stand for spaces, so "Size,,Bold" waited for two spaces where the log has ", ". Fix: the waits use words with no comma of their own ("not,checked", "line,1,of,1", "Item,12"); the `said` checks after the boot still read the whole lines. A note in the script says so.
11. **Found by the code review of group 4** (an independent reviewer), each fixed unless said:
   - In C the divider came before both sides in the Tab order, and took a window's first focus (libtaajui's order is the tree's, a container before its children): a form in a split started on the divider, not its field. Now the divider comes between its sides' widgets; tested (first side, divider, second side).
   - `taaj_ui_split_get_position` said 0 before the first layout: now the place asked, or -1 while the middle is not known; ui.h says so.
   - A place asked before there was room for it was lost at the first small layout: it is kept for a larger one until the room holds it; tested.
   - The spoken share counted the divider as room ("49 percent" for a centred divider): now the first side's share of the two sides' room, rounded.
   - An empty side asked no room in the split's size: it keeps its least.
   - `TextField` printed a password's text in `{:?}`: its `Debug` is written by hand and shows only the length.
   - The copy test did not show a selection existed: it copies the same text with the password off first, and sees it offered.
   - The boot's leak check looked only at `[widgets]` lines for a common string: the password is "q7zx" now, looked for in the whole log.
   - `SplitPane.rect` is public (the lock only grows): the docs say to move it by `set_rect`. `draw`'s parameters are named as every element's.
   - Not fixed, said in Not done: a drag whose release never reaches the pane (a page turned, or a C menu opened, mid-drag) keeps the divider lit until the pointer next moves over it with no button.
12. **gui fell under its coverage floor** (mine, group 3; found by `tools/coverage.py gfx gui` before group 4's commit). Evidence: gui 94.7% against its floor of 95. Cause: group 3 built libtaajui's text view without the `c` feature (for `TextArea`), so its 293 lines were counted in gui's number, while its tests - libtaajui's, in `ui/tests.rs` - build only with `c`: 79 of its lines counted as never run. Fix: the text view has host tests of its own (keys, joins, selections, pastes, the limit, the wheel, clicks, drawing in both themes), and the password field has a Rust test. Proof: gui 95.3%, the text view 288 of 293 lines; gfx 100%.

13. **The password field did not meet installer-gui-1's security review** (its blocker B2; the requirements came by the coordinator after group 4 was built). Evidence: the field drew `*`, was said as "password, N characters", handed the text out as a plain `String` (`text()`, and in C through one), and zeroed nothing - its characters stayed in freed memory after a clear, a set_text, a removal or the field's end. Cause: group 4 built a field that hides the text from the eye, the clipboard and the reader, not from memory. Fix: the hardening in Group 4 above - dots, a "show" toggle off by default, `Secret`, zeroing at every clear, replace, removal and drop. Proof: `a_password_field_is_drawn_as_dots_never_told_and_wiped` reads the room after the characters after each removal, replace, paste and clear, and finds only zeros; `a_password_entry_shows_dots_and_tells_no_one` for C (dots' pixels, shown, spoken, copy and cut).
14. **Found by the code review of groups 4 and 5** (an independent reviewer; 17 findings), each fixed unless said:
   - High: "the lock is main's 3.2" - not so: the reviewer read it while `TOOLKIT_LOCK=write` was rewriting it from the base; after the run it is 3.3, +70 lines, none removed, and `toolkit_api` passes.
   - A password field's clone got a Vec sized to its text, and its first keys grew it - the old room, with the password, freed unzeroed: Clone is written by hand, the same room.
   - The room reserved for a password (`max`, up front) was outgrown if the program raised `max`, and cost 256 KiB for libtaajui's entries (`TEXT_MAX`): the field now grows its own room (`make_room`: moved, the old zeroed), from 64 characters; tested past 200.
   - libtaajui's own copies of a password - the C string given to `taaj_ui_entry_set_text`, a paste - were dropped unzeroed: both held as `Secret`s.
   - `set_password(true)` after a plain spell let the old room go with what had been deleted in it: the old room wiped whole; tested.
   - A busy bar's frame drew the whole window 20 times a second in the demo, and in C each pulse laid out and drew the window even when the bar was still: `Form::draw_control` and `App::draw_control` draw and show the bar alone; `taaj_ui_progress_pulse` marks the window only when the band moved.
   - libtaajui laid out a spin box at every draw by making its field again, so the cursor went back to the end after every key (a digit typed after Home landed last): `set_rect` moves the field only; tested.
   - A spin box's value taken as a press moved the focus was hidden by the pressed widget's redraw (no `Changed`): a redraw no longer hides it. It was not taken at all when the focus left by the program's `set_focus`/`grab_focus`, a page turn or its page put away: taken on each (Rust silently; C with CHANGED); tested for `grab_focus`.
   - A dead branch in the spin box's commit (a run of digits too long for an i64 cannot be typed in 11 characters): gone.
   - The journal's first password bullet, ui.h's spin box and password text, the guide's password row and `progress.rs`'s "libtaajui's timer": made true.
   - Not fixed, said in Not done: a shown password in a script past U+0300 leaves `text_line`'s scratch unzeroed; a progress bar is never focused, so the reader hears it only through the program; a spin box's value is not put on a step; a split's place asked wider than the room stays asked.

15. **The Values page's first wait ran out** (mine, group 5; found by gui64-test). Evidence: "qemu-boot: never saw "slider 0 to 100"", while the log had `[widgets] says: Volume, 0, slider, 0 to 100` and every later step ran. Cause: bug 10 again - a see-word's commas are spaces, and the spoken text has a comma after "slider". Fix: `see:0,to,100`. Proof: the next gui64-test and aarch64-gui-test.

16. **Four programs that draw no form grew by about 420 KB each, and chooser64-test's disk filled** (mine, group 1's tooltips; found by chooser64-test of groups 4-5). Evidence: `[paint] not saved picture.png: the file system is full`, `[notes] could not save note 1 as Welcome.txt: 0 of 36 bytes`, then "the display did not know the chooser's window each time"; `tfstool fsck`: 8156 of 8192 blocks in use. Against a tree without widgets-1, `choosecheck` went from 88 672 bytes to 519 448, and `paint`, `video` and `chooser` by the same ~425 KB; the programs that draw forms grew by ~38 KB (the new elements). Cause: `App::next` called `show_tip`, which draws the tooltip's text through `text_line`, so every program using `taaj::app` linked the text layout and glyphs, even programs that never set a tooltip or draw text. Fix: `next` reaches `show_tip` only through a function pointer that `before_form` sets (the first form drawn), so the linker leaves it out of programs that draw no form. Proof: `choosecheck` 92 816 bytes, `paint` 148 096, `chooser` 138 504, `video` 135 672; the x86 programs together 51.9 MB against 53.8; chooser64-test passed after it (below). The chooser64 failure of the group 4 build ("keyring ... not in its namespace", in its second boot) was probably the same full disk (its disk held the same grown programs); it was not looked into further once the disk had room again.

17. **The demo's busy bar showed no band in the Values page's picture, and its last tab was cut off** (mine, group 5; found by looking at gui64-test's `values.ppm`). Evidence: the picture showed the busy bar's trough empty, the sixth tab cut at the window's edge ("V"), and the "Work" label under the bar it names. Cause: the loop waited `next_until(taaj::ticks() + FRAME_MS)` - `FRAME_MS` is 50 milliseconds, but the deadline is in the clock's ticks (100 a second), so a frame came every half second, and none before the picture; six tabs need more than 480 pixels; the label was placed 40 pixels down. Fix: `FRAME_TICKS` (`FRAME_MS` in ticks, 5); the window 560 wide; the label above its bars. The demo logs `[widgets] busy bar: a frame drawn` at its first frame, and gui-test checks for it. Proof: the next gui64-test and aarch64-gui-test, and their `values.ppm`.

18. **Found by the code review of group 6** (an independent reviewer; 2 medium, 6 low), fixed unless said: libtaajui let a toolbar too narrow for any button take the focus (no ring, "toolbar, empty"): a stop only with a button drawn, as in Rust - before its first layout (no width yet) one with a button counts, since the first focus is chosen as widgets are added, and `prepare` now moves a focus the layout left on no stop to the first stop (tested with a 30-pixel window); the status bar's text reached no screen reader - the demo now says it (C: Not done); `lit()` could name a button not shown after a resize; a held button's label was in the text colour, not the one the theme pairs with a pressed face; `taaj_ui_toolbar_add` is `taaj_ui_toolbar_append`, as every call that answers an item's index is named; ui.h now gives its errors; the draw no longer works out the buttons shown for each button. Not fixed, said in Not done: a release lost while a Rust form shows another page.

19. **user64 warned that `Secret::wrap` is never used** (mine, groups 4-5; found at the installer's merge of them, passed on by the coordinator). Cause: only libtaajui (the `c` feature) calls it, and user/ builds the toolkit without that feature. Fix: `#[cfg(feature = "c")]` on it. Proof: `cargo check` in gui/ with and without `--features c`: no warning.

## Tests

Host (`cd gui && cargo test --features c`, under the build lock): the library's 622 tests pass, and every test file - `toolkit_api` (6) with `gui/toolkit.lock` rewritten by `TOOLKIT_LOCK=write`: 72 lines added since group 3, none removed, still 3.3. Each element has tests of its pixels (theme and high contrast), keys, pointer, values and limits, and spoken text; libtaajui's C API is tested in `gui/src/ui/tests.rs` (the password entry, the split, the progress bar, the slider and spin box, besides groups 1-3's). `python3 tools/coverage.py gfx gui`: gfx 100.0%, gui 95.4% (floor 95). `make idl` regenerated `protocols/` and `idl/abi.lock` (one line added: `window 1 ReduceMotion`).

Boots (QEMU; KVM on this machine):
- Groups 1-3: gui64-test and monitors64-test passed; aarch64-gui-test failed at the widgets' waits (bug 10), then passed with the fix.
- Groups 4-5: gui64-test and aarch64-gui-test passed on the group 4 build (Panes); on the group 5 build, monitors64-test passed; gui64-test ran the whole demo but one wait's word was wrong (bug 15); chooser64-test failed on a full disk (bug 16).
- After bugs 15 and 16: gui64-test passed (the Values page's steps; `[widgets] password: 4 characters`, never "q7zx"); chooser64-test passed; aarch64-gui-test passed.
- After bug 17 (the demo only; both boots' builds made again): aarch64-gui-test passed, with `[widgets] busy bar: a frame drawn` and a `values.ppm` showing six tabs and the band. gui64-test, run through the two-slot `boot2.sh` the coordinator started that afternoon, failed in the notes program's steps, before the widgets - "[notes] kept 4 notes" was in the log before the key its wait comes after (a typing race; notes and libtaajui's entry were unchanged since the run before, which passed); run again once under the single lock, as the coordinator asked for such failures, it passed, the busy bar's frame seen.
- monitors64-test passed on the group 5 build, before bugs 16 and 17 (which change no display code).
- Group 6 (after its review and bug 19): host tests 628 pass with the lock rewritten (24 lines added, none removed, 3.3); coverage gfx 100.0%, gui 95.4%; gui64-test passed (the toolbar's Full pressed by the keys, `[widgets] volume: 100`; `values.ppm` shows the toolbar and "Volume 100" in the status bar), chooser64-test passed (libtaajui changed); aarch64-gui-test passed (`[widgets] toolbar: Full`). These boots waited about an hour for a slot held by two stray `dbus-daemon`s of another lane's mdns64 test (they had inherited the slots' lock; the coordinator stopped them and made boot2.sh use `flock -o`).

## Testing note

By hand, after `make run64`: type `widgets` in the terminal. The drop-down has the focus: Down and Up change the colour at once; Enter opens the list under it (the display's popup; it may flip above near the screen's bottom), where the arrows move, Enter chooses and Escape closes it as it was (the window stays). A click on the box opens it, on a row chooses it, outside closes it. Tab to the name field and wait: after about half a second its tooltip shows under it; typing, a click or Escape sends it away; resting the pointer on OK shows OK's. Type a name and Enter: the log says `[widgets] ok: COLOUR for NAME`. `display contrast on` draws it all in high contrast; `display accent blue` turns the rings blue. Ctrl+Tab (or Ctrl+Page Down) turns the tabs' pages: Adjust (radio buttons by the arrows, a check box by Space), Notes (multi-line text: Enter a new line), List (a scroll area of twelve buttons: Tab walks them, the wheel scrolls), Panes (a password field: dots, never in the log - it says only `[widgets] password: N characters`; Tab to the divider, Left and Right move it, or drag it), Values (a slider: arrows, Page Up/Down, Home/End, the wheel, a drag; a spin box: type a number and Tab, or Up/Down; the work bar follows the volume; the busy bar moves, and stands still and striped after the desk search's "reduce motion on" or in high contrast - the log says `[widgets] busy bar: still`; a toolbar - Tab to it, Left/Right, Enter: Mute, Half, Full set the volume; the status bar along the foot says it, on every page). Escape with nothing open closes the window.
