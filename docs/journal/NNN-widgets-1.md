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

## Not done

- Sizes that do not come from `Metric`: the radio mark (16 px), the tabs' padding, `Tabs::height()` and `ComboBox::height()` take no theme - the same in every theme today; a theme with bigger text would want `height_for(&Theme)`s, added beside them.
- Writing `ComboBox.rect` directly (a `pub` field) does not move its list; `set_rect` does (the docs say so).
- A drop-down or a tooltip inside a `ScrollArea` is not shown (the outer form looks only at its own controls); scroll areas in scroll areas are not supported (`inside` numbers one level). An area cut by the window's left or top edge draws nothing inside.
- A menu bar inside a C scroll area draws its open menu unscrolled (put menu bars in the window's top box). A dialog's kept button labels outlive the app (`taaj_ui_app_destroy`) - at most 256 x 64 bytes per app made.
- C's menus and dialogs are drawn over the window, not in the display's popups, so a menu cannot pass the window's edge; a dialog asks no typed answer (Rust's `Dialog::asking`).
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

## Tests

(Written as the groups land; see the end.)

## Testing note

By hand, after `make run64`: type `widgets` in the terminal. The drop-down has the focus: Down and Up change the colour at once; Enter opens the list under it (the display's popup; it may flip above near the screen's bottom), where the arrows move, Enter chooses and Escape closes it as it was (the window stays). A click on the box opens it, on a row chooses it, outside closes it. Tab to the name field and wait: after about half a second its tooltip shows under it; typing, a click or Escape sends it away; resting the pointer on OK shows OK's. Type a name and Enter: the log says `[widgets] ok: COLOUR for NAME`. `display contrast on` draws it all in high contrast; `display accent blue` turns the rings blue. Escape with nothing open closes the window.
