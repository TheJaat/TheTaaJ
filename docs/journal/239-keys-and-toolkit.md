# Windows moved by keys, a menu bar and a tree, dialogs that ask, icons

*Journal entry #239 · a step, MaK-WSL/desktop's leftovers of 2026-11-29: K127 (moving and resizing a window by keys), K118 (a menu bar and a tree in the toolkit), K121 (`edit`'s find and go-to as dialogs with a field), K122 (icons drawn from PNGs), written on MaK-WSL.*

## Why

Groups C and D (entries 229, 231) left four things undone:
- **No keys to move or resize a window.** A window could be moved and resized only with the pointer.
- **No menu bar or tree view in the toolkit.**
- **`edit` asked its questions in its status line**, not in the dialogs other programs use.
- **No icons anywhere**, though the `image` crate could already decode PNGs.

## How it works

**Moving and resizing by keys** (`gui::wm`, the window manager's):
- **Alt+F7** starts moving the window that has the keys; **Alt+F8** starts resizing it.
- The window manager keeps that mode: which window, whether it is resizing, and where the window was and how big it was.
- It says `KeyMode { on: true }`. While the mode is on, the display gives the manager the arrows (held ones too), Enter, keypad Enter and Escape, and no other key reaches a window.
- **Moving:** each arrow moves the window 16 pixels, at once (`Place`). Enter ends the move and says `Moved`. Escape puts the window back where it began.
- **Resizing:** the size is collected 16 pixels a press, kept between the least size a grip allows and the screen. Enter asks the program for the new size (`Resize`), as a grip does. Escape asks for nothing.
- A window that closes in the middle ends the mode at the next key.
- The new shortcuts travel as kinds 8 to 11. A step's two directions take two bits each, so a step of 2 is refused.

**A menu bar** (`gui::widgets::MenuBar`):
- The menus' titles sit in a row, each a cell wider than its word on either side.
- A press on a title, or the program's key (`open`; F10 in `edit`), opens that title's menu under it.
- Left and Right move to the next menu, round the end. Up, Down and Enter choose in the menu. Escape, or a press anywhere else, closes it.
- It says `Chosen { menu, entry }`, or `Redraw` when the program should draw the bar and what was under the menu again.

**A tree** (`gui::widgets::Tree`):
- It is a `List` whose rows are the shown nodes, indented by their depth (`List::set_indents`), each parent marked `+` (closed) or `-` (open).
- Right opens the selected node, or goes to its first child if it is already open. Left closes it, or goes to its parent. A press on the marker opens or closes. The rest is the list's.
- A node's children may come late: opening one whose children are not yet known says `Wanted(node)`, and the program gives them with `set_children` (a directory listed when it is opened).
- Nodes are counted in the tree's order whether or not they show. `path` gives a node's labels from the top.

**A dialog that asks** (`Dialog::asking`):
- It is the dialog with a text field between the message and the buttons; the field has the keys.
- Enter in the field chooses the first button, Escape the last. `answer()` gives the field's text.
- The buttons are counted from the first button, whatever comes before them.

**`edit`**:
- **A menu bar along the top:** File (Save, Quit), Edit (Undo, Redo, Cut, Copy, Select all, Wrap lines) and Search (Find, Find next, Go to line).
  - Each entry shows its key, and choosing it does what that key does: its byte is fed to the editor (Cut and Copy go to the window server, as Ctrl+Shift+X and C do).
  - To keep the window at 924x512, the text has 23 rows, not 24.
- **Questions in a dialog:** Ctrl+F and Ctrl+L still put the editor into its question (`gui::text::Editor::asking`). The program now asks it in a dialog with a field, and gives the editor the whole answer (`Editor::answer`, which Enter in the status line also uses now).
- **Keys while the bar or the dialog is open** go to them, as keys parsed from the bytes. F10 opens the bar or closes it; Escape closes whichever is open.

**Icons** (K122):
- `user/icons/` holds three 16x16 RGBA PNGs: a folder, a file, a picture. `tools/make-icons.py` draws them pixel by pixel, so they are the project's own and can be made again exactly.
- `taaj::app::icon` decodes one once, within a 64x64 limit. `draw_picture` draws a picture mixed by its alpha over the colour beneath it; `fileman`'s preview uses it too now.
- `fileman` builds the icons in (`include_bytes!`). It gives its list `icon_room` and draws each row's icon where `List::icon_place` says: a folder for a directory and `..`, a picture for a `.png`, `.jpg` or `.jpeg` (by name, not read for it), a file otherwise. The selected row's icon is mixed over the selection's colour.

## Bugs

**1. An old test's "no such shortcut" became a real one.**
- **Evidence:** `broken_shortcuts_and_menus_are_refused` failed: `Report::decode(&[SHORTCUT, 9, 0])` gave `Some(Shortcut(KeyResize))`, not `None`.
- **Cause:** the test had used kind 9 as an unused number, and K127's new kinds 8 to 11 took it.
- **Fix:** the test uses 12. The new kinds have their own refusals: a step of 2, an end that is not 0 or 1.
- **Proof:** `gui`'s 110 host tests passed.

**2. A `see:` that could never match.**
- **Evidence:** the first `gui64-test` run said `qemu-boot: never saw "moved to (551  330)"`, waited its 10 seconds, and passed.
- **Cause:** in `see:`, every comma stands for a space, so `(551,,330)` became two spaces.
- **Fix:** the step waits for `moved,to,(551`.
- **Proof:** the runs after it had no "never saw".

**3. Enter would have thrown the test's count of shell lines.**
- **Cause:** `qmp-type.py` takes each `ret` as a line for the shell, and waits for the next expected line on `~`. An Enter that ends a move, which no shell sees, would have put every later wait one line out.
- **Fix:** the display ends the key mode on keypad Enter as well as Enter, and gui-test uses `kp_enter`. Each move is followed by an `echo k` for the shell, so the next step waits until the display has handled the keys before it. This was found before the step was first run.

**4. The tree's scroll would have jumped.**
- **Cause:** after a node opened or closed, the first way to put the list back where it was called `List::wheel(-1)` once per row of the old top, and the wheel moves 3 rows a click.
- **Fix:** the top is set directly, kept to the most it can be.
- **Proof:** found in reading before the tests ran; `a_tree_opens_and_closes_its_nodes` covers opening and closing with the selection kept.

**5. The bar moved `edit`'s text, and the test's click with it.**
- **Evidence:** the first `edit64-test` run failed with "the click in the text was not at (183, 253)" (`build/edit64.log`). The steps' click had already been moved to y 273, 20 pixels down for the bar's row; the check had not.
- **Fix:** the check says 273. The page-down steps now expect lines 23 and 45, not 24 and 47: a page is the view less one row, and the view is 23 rows. The pixel check of the cursor moved 20 down; the status line is where it was.
- **Proof:** `edit64-test` and `aarch64-edit-test` passed.

**6. An older step that always waited 10 seconds** (before this branch, found here).
- **Evidence:** the same run said `qemu-boot: never saw "[view] pic.jpg"`.
- **Cause:** `view` logs the path as typed, `[view] pics/pic.jpg: 37x29, ...`, so the wait never matched, and every `edit-test` run spent 10 seconds on it.
- **Fix:** the step waits for `[view] pics/pic.jpg:`.
- **Proof:** the runs after it had no "never saw".

**7. Escape's byte could leave the key parser in the middle of a sequence.**
- **Cause:** `Keys` takes a lone ESC byte as the start of an arrow's sequence. Escape closes the bar or the dialog through its key code, but its byte may come first, while the bar is still open. The parser then waits in the middle of a sequence, and the next time the bar opened it would have eaten the first key.
- **Fix:** the parser is started afresh whenever a byte goes to the editor, that is, whenever neither the bar nor a dialog is open. This was found before the test ran.

## How I checked it

- **Host tests:**
  - `gui`: 116 tests. New ones cover:
    - moving by keys, there and back with Escape;
    - resizing by keys: asked for at the end, kept to the least size, nothing asked on Escape;
    - a window that closes in the middle of a move;
    - the new shortcuts and the key-mode decision as bytes, and broken ones refused;
    - the menu bar: titles side by side, keys round the end, choosing, the pointer, drawing;
    - the tree: children asked for and given, Right and Left, parent and first child, a marker's click, the path, indented drawing;
    - the asking dialog: the field's text, Enter, Escape, Tab to the buttons, the pointer; a plain dialog unchanged;
    - the editor's question answered from outside.
  - `image`: the three icons decode as 16x16 PNGs with clear corners.
- **`gui64-test`, `aarch64-gui-test`:** the terminal, by keys:
  - moved two steps right with keypad Enter (to (551, 330)), then back (to (519, 330));
  - moved down and put back by Escape;
  - resized one step bigger, then one smaller. The terminal takes whole cells, so the check is on the sizes asked for: 1000x648, then 980x616.
- **`edit64-test`, `aarch64-edit-test`:**
  - Ctrl+F and Ctrl+L asked in dialogs, and the dialog's answers were logged (`third`, `1`, `3`).
  - F10, Right twice and Down twice chose Search's Go to line. Its dialog took `2` and went to line 2.
  - Screen pictures were checked:
    - the menu bar beside the title;
    - the Search menu, with Go to line amber and Find next not;
    - the dialog's edge and inside;
    - `fileman`'s three icons (the folder of `..`, the file of `note.txt`, the picture of the selected `pic.jpg`). Their place is worked out from where the display says the window is.

- **`make test64`**: all passed. It took 3069 s, about three times the usual ~1000 s. The longest parts were `boot64-test` 359 s, `virtio-modern64-test` 352 s and `fsbench64-test` 311 s, so every part was slow, not one; most likely the machine was busy with other work. Not looked into further here.

## What is still missing

- **Resizing by keys and the terminal:** the terminal keeps whole cells, so a step bigger and a step smaller do not always bring it back to its size exactly. It comes back to the nearest whole cells below what was asked for.
- **The tree in a program:** it is in the toolkit and tested on the host; `fileman` still shows one directory at a time.
- **More icons:** programs in the panel's menu, kinds of file beyond pictures. Icons bigger on a doubled screen (K39's scale).
- **The menu bar's keys:** F10 is `edit`'s choice; there are no Alt+letter accelerators.
- From K127: the screen reader, and programs' own content in high contrast.

## Testing note

```
make gui64-test edit64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] key for the window manager: KeyMove`, `[display] moving or resizing by keys: arrows, Enter, Escape`, `[display] window 1 moved to (551, 330)`, `[display] window 1: its program is asked to draw at 1000x648` |
| `build/edit64.log` | `[edit] asked in a dialog: find`, `[edit] the dialog answered: third`, `[edit] the menu bar opened`, `[edit] menu: Search Go to line`, `[fileman] icons from PNGs: 3 decoded (16x16, 16x16, 16x16)` |
| `build/edit64.log.menu.ppm`, `.dialog.ppm`, `.fileman.ppm` | The Search menu open, the go-to dialog, `fileman` with its icons |

By hand: in a window, Alt+F7, then the arrows, then Enter. `edit note`, then F10. `fileman /`.

Automated: `make gui64-test`, `make edit64-test`, `make test64`.
