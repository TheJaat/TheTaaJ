# k233-popup-1 (K233, step 1): menus, tool tips and dialogs in the window protocol

*Journal entry · TheJat-WSL, 2026-12-26. On qt-1 (114781f6f). TheTaaJ: docs/design/k233-popups.md (new), gui/src/popup.rs (new), gui/src/lib.rs, gui/src/protocol.rs, gui/src/desktop.rs, gui/src/wm.rs, idl/window.idl (and what `make idl` makes from it: protocols/src/window.rs, protocols/include/taaj/window.h, docs/protocols/window.md, idl/abi.lock), protocols/src/tests_display_window.rs, user/src/bin/display.rs, user/src/window.rs, user/src/app.rs, user/src/bin/{counter,edit,ime}.rs, libc/include/taaj/window.h, libc/src/window.rs, libc/programs/cwindow.c. TheKernel `k233-popup-1`: kernel64/scripts/cwindow-test.sh and cwindow-check.py. The design was agreed with MaK-WSL (mails 543, 623); the Qt plugin is step 2 (qt-popup-2).*

## No rework

Looked for before building (step 0):
- Nothing of popups, menus or dialogs was in the window protocol, the display, gui or libc. The K233 row on main is about drag and drop and desks, both done; popups were not built anywhere, by either machine.
- Window events 20 (REDRAW) and 25 (SUBPIXEL) were sent by the display and decoded by gui::protocol, but missing from idl/window.idl. They are added here (no layout changed: the generated code only gains them).
- Request 24 and events 28 and 29 were free; MaK registered them (mail 543).

## Why

A toolkit's menus, combo box lists, tool tips and dialogs need windows that are not ordinary windows: a menu has no frame, sits beside its parent and takes the keys while it is open; a dialog stays above its parent. Without them Qt draws its popups inside the main window (clipped) or as ordinary windows the manager places anywhere. This branch is the protocol and the display's half; qt-popup-2 makes Qt use it.

## What changed

- **The design** is docs/design/k233-popups.md, agreed with MaK-WSL (mail 543). Two changes since: a tool tip never swallows the press that ends it (MaK 623), and a dialog's size is in desktop pixels, as OPEN's, not the parent's (a dialog has its own scale).
- **Request 24, POPUP** (idl/window.idl; gui::protocol `Request::Popup(PopupAsk)`): kind (1 menu, 2 tool tip, 3 dialog), edge (0 below, 1 right; a dialog only 0), the anchor's x and y (i32) and its width and height, the new window's width and height, a title, and OPEN's two handles (channel and memory). It is asked on the **parent's own channel**, so only the window's owner can open its popups, and it counts against the parent's door and program limits as OPEN does.
- **Events 28, POPUP_DONE** (why: 1 a press outside, 2 the parent changed or ended, 3 replaced) and **29, PLACED** (x, y: where the popup's content went, in the parent's pixels from the parent's content). PLACED is a popup's first event after OPENED, before anything is drawn.
- **gui::popup** (new, host-tested): the placement and the chain, with no display in it.
  - `anchor_in` clips the anchor to the parent's content (an anchor wholly outside is refused); `place` puts the popup below (or right of) it, flips to above (or left) if it does not fit, then slides it into the room - the desk area of the monitor below the panel, or the whole screen for a fullscreen parent. A popup bigger than the room is refused.
  - `Popups` keeps one root window, a chain of menus (at most 8 deep: a submenu's parent is the menu below it) and at most one tool tip. A new menu on the root replaces the chain (why 3); a new tool tip replaces the old.
  - The pointer: over a menu of the chain, everything goes to that menu in its pixels. A press outside every menu ends the chain, and **that press and its release go to nobody**. A tool tip takes nothing: any press ends it, and **the press goes on** to what it was aimed at (MaK 623), unless a menu's chain swallows it.
  - Keys go to the chain's top menu while it is open.
  - A menu or tool tip may open only while its root has the focus. Popups end when the root loses the focus, moves or resizes, is hidden or goes fullscreen, or a system screen comes up; the display checks this once per batch.
- **Dialogs** are Desktop windows with a `parent` (gui::desktop): centred on the parent's frame (slid into the room), raised as a family (the top window of the family, its other dialogs, then the window raised and its own dialogs), minimised, restored and moved to another desk with their parent, and left out of the task list. `set_parent` refuses itself, a cycle and a family deeper than 8. The window manager learns of a dialog by a new report, **`Transient { id, parent }`** (gui::wm, 12), sent after `Opened` and again for every dialog after a new manager's Hello. Both copies of the Desktop raise the same family, so they agree on the stack.
- **The display** (user/src/bin/display.rs):
  - A popup is a client with `placed: Some(rect)`, not in the Desktop: drawn over every window (its shadow unless high contrast, no frame), in the composed, fullscreen, sharp and GPU paths; its own requests are only Damage and Frame (Wallpaper, Drag, Buffer and DragFile are refused for a popup).
  - The pointer reaches the popups before the window manager hears of it. A menu opened while a press is held makes the display tell the manager a release, so it does not drag on.
  - The display's window menu (`Decision::Menu`) ends all popups.
  - A window that closes ends its popups (why 2) and closes its dialogs, recursively.
  - It logs each popup opened (kind, size, place), refused (why), ended (why), and each dialog's centre against its parent's.
- **user::window** `Window::popup(&PopupAsk)`: a menu or tool tip takes its parent's scale.
- **libc** `taaj_window_popup(parent, kind, edge, x, y, anchor_width, anchor_height, width, height, title)`, with `TAAJ_POPUP_*` and the events `TAAJ_WINDOW_POPUP_DONE` (17, `u.on` is the why) and `TAAJ_WINDOW_PLACED` (18, `u.pointer.x/y`). Bad arguments are EINVAL before anything is sent; the display's refusal is EACCES, with its words in `taaj_window_refused`.

## Bugs

1. **A tool tip ending made the next press disappear** (found writing the host tests). `after_change` swallowed the press whenever popups ended under it, even when only a tool tip ended. Fix: it swallows only if a menu chain existed and ended with the buttons held (`had`). Proof: `a_tool_tip_never_swallows_the_press_that_ends_it`, and mutant 20 below.
2. **A menu that replaced the chain under a held press lost that press** (found writing the host tests). A menu bar's next menu, opened while the press is still down, would have inherited the old chain's swallow and heard nothing until the release. Fix: opening a menu clears the swallow. Proof: `a_menu_opened_under_the_press_that_replaced_its_chain_takes_the_press`, mutant 12.
3. **The manager and the display disagreed on the stack after a dialog** (found by the wm test). The display raised only the dialog; the manager sends Raise for what ends on top, so the parent was raised on one copy and not the other. Fix: `raise` raises the whole family on both copies; `set_parent` itself raises nothing, and the manager raises on `Transient` only if the dialog was already on top (a new manager's replay moves nothing). Proof: `a_dialog_told_the_manager_comes_forward_with_its_parent` compares both copies, mutants 14 and 19.
4. **cwindow's Enter was a newline** (found by the first boot). The terminal-style key bytes for Enter are `\n` in this window protocol; cwindow waited for `\r`. A test fix only.

Found by the independent review of the first commit (each fixed in a commit after it):

5. **Tool-tip clickjacking.** A tool tip never swallows a press (MaK 623), so a focused program could open a desk-sized tool tip drawing a fake button, and the click went through to the window under it. Fix: a tool tip is at most 480x160 desktop pixels (`popup::TIP_MAX`, its parent's 480x160 at scale 1), and a menu at most half the room's width, so neither can pass for a screen (`popup::size_allowed`, "a tool tip bigger than 480x160", "a menu wider than half the screen"). Proof: `a_tool_tip_or_menu_cannot_pass_for_a_screen`.
6. **A fullscreen root's button stuck down.** A menu opened under a held press told the window manager the release, but a fullscreen window hears the pointer directly. Fix: `Popups::open` says who is told (`Release::Manager` or `Release::Fullscreen(root)`), and the display sends a fullscreen root its release through `fullscreen_pointer`; `last_buttons` stays the press's, the rest of which is the chain's. Proof: the fullscreen case of `a_press_held_into_a_menu_is_the_chains_and_its_release_picks`.
7. **Restoring or moving a dialog split its family.** `restore` and `send_to_desk` asked of a dialog (Alt+Tab onto a minimised one) acted on the dialog alone. Fix: both map to `top_of(id)` as `minimise` does; restore raises the family with the dialog on top and gives it the focus. Proof: `a_dialog_restored_or_sent_away_takes_its_family`.
8. **A dialog could be born orphaned** to a minimised window or one on another desk. Fix: refused (`Desktop::may_take_dialog`, "its window is put away or on another desk"). Proof: `only_a_shown_window_takes_a_new_dialog`.
9. **Weaker points of the same review:**
   - Popups now end on `Decision::Hello` (a new window manager, and every screens change, which says Hello), as the design said.
   - The room over a fullscreen root is what that window covers (its monitor), not the whole desktop.
   - With an input method on, the keys' chain is found from the desktop's focus, so a menu takes the keys before the input method's window.
   - A dialog of a fullscreen window: its window leaves fullscreen first (changed in qt-popup-2 after its review: refusing it left a modal dialog unseen, its program frozen).
   - A dialog's parent link is not kept across a display restart (K204's `Window::kept` has no field for it, and windows come back under the same numbers only by the hold): after a restart a dialog is an ordinary window. A known gap, as the design note says.

## Tests

On the host and in boots, 2026-12-26:

| What | Result |
|---|---|
| `cargo test --release` in gui/ | 407 lib tests and the integration tests pass; 20 in gui::popup (new), 4 new in desktop, 2 in wm, 1 in protocol |
| `cargo test --release` in protocols/ | pass (Popup's three cases, PopupDone, Placed, Redraw and Subpixel against the IDL's) |
| `make idl-check` | pass |
| `cd servicefile && cargo test --release` | pass (56, 6, 0, 54) |
| 21 hand mutants, each alone (gui::popup placement, flip, clamp, chain depth, swallow, focus, check; desktop family raise, task list, minimise, depth; wm Transient) | all killed, after tests were added for the three that first survived (a flip that exactly fits above, a lower dialog brought forward over its sister, the manager told Transient again) |
| 6 more hand mutants after the review's fixes (the tool tip's height cap, the menu's width cap, the fullscreen release, restore's and send_to_desk's `top_of`, `may_take_dialog` ignoring another desk) | all killed |
| `make cwindow64-test` | pass, `47 checks, 0 failed` (with the review's two size refusals); the popups' screen checked |
| `make gui64-test`, `make quickboot64-test` | see the Testing note |

## Testing note

- **Automated:**
  - `make cwindow64-test` (one boot, about a minute): after its window and resize steps, p opens a tool tip, a menu and a submenu. It checks: the display placed them at (501, 203), (221, 203) and (341, 223) and told cwindow 300,30, 20,30 and 120,20; the screen shows cyan 120x80, orange 100x60 and yellow 80x24 blocks there, whole (cwindow-check.py `popups`); k reaches the submenu; a click on the menu's item reaches the menu, which closes - the submenu ends with why 2 and the tool tip with why 1; m, Down, Enter chooses item 1 by keys; m and a click outside end the menu (why 1) and the window keeps the focus (d reaches it); d opens a dialog, whose centre the display logs equal to its parent's, and a menu of the dialog; q closes the window, and the dialog and its menu end with it. Bad arguments are EINVAL and an anchor outside the window is refused with its words.
  - `make gui64-test` and `make quickboot64-test` must still pass (no popup is used there).
  - gui, protocols and servicefile host tests, `make idl-check`.
- **By hand:** nothing uses popups yet but cwindow (`cwindow` in a terminal, then g, Alt+F8 and the keys above). qt-popup-2 brings QMenu and QComboBox.
- **Known limits:** a dialog's parent is not kept across a display restart (bug 9); no screen reader announcement of a menu yet; a popup is not animated; touch does not open or end popups beyond its pointer emulation.
- **Reviewed:** the whole diff re-read before commit - the display's popup paths (request, pointer, keys, close, draw in all four composition paths, frames) and the Desktop family operations against the manager's copy. Found: bugs 1-3 above, and that a popup's hold names (`kept`, `door`, `scale`) were forgotten on close although a popup never had them - now skipped. Then an independent reviewer read the first commit: bugs 5-9, fixed after it.
