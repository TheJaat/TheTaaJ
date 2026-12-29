# qt-popup-2 (K233, step 2): Qt's menus, combo box lists, tool tips and dialogs as the display's popups

*Journal entry · TheJat-WSL, 2026-12-26. On k233-popup-1 (ea0ebee14). TheTaaJ only (TheKernel unchanged): `ports/qt/qpa/` (`qtaaj.cpp`, `qtaaj.h`, `taajlogic.cpp`, `taajlogic.h`, `logic-test.cpp`), `ports/qt/demo/qtdemo.cpp`, `ports/qt/qt-test.sh`, `ports/qt/qt-check.py`; after the second review `user/src/bin/display.rs` (a dialog of a fullscreen window), `docs/design/k233-popups.md` and k233-popup-1's journal with it. K233's second step, after k233-popup-1 gave the window protocol popups and dialogs (docs/design/k233-popups.md, agreed with MaK-WSL in mails 543 and 623).*

## No rework

- Before this branch, qt-1's plugin opened every Qt window, popups included, as an ordinary window of the display's: a QMenu or a combo box's list appeared where the display put new windows, framed, in the task bar. qt-1's journal lists this under Not done.
- Nothing else was built for Qt popups, on either machine. libc's `taaj_window_popup`, PLACED and POPUP_DONE come from k233-popup-1, which this branch sits on.

## Why

Without popups, a Qt program's menus and lists are unusable: they open away from the window, take the focus and get a frame. K233's protocol places them against the window, routes the pointer and keys to them, and ends them. This branch makes Qt use it.

## What changed

- **Which Qt windows are popups** (`taajlogic::popupOf`, host-tested):
  - `Qt::Popup` (QMenu, QComboBox's list) becomes a MENU.
  - `Qt::ToolTip` (QToolTip) becomes a TOOLTIP. Its type's bits include Popup's, so the type is compared whole.
  - `Qt::Dialog` or `Qt::Sheet` with a transient parent becomes a DIALOG. Without a parent it stays an ordinary window, as before.
- **Opening one** (`QTaajWindow::openPopup`):
  - The parent is the popup's transient parent (Qt sets it for a QMenu, a combo box's list, a tool tip of a widget, a QDialog with a parent). Failing that, it is the window with the focus. It must be open.
  - **A menu or tool tip:** Qt has already placed it in its own idea of the screen. Its top-left, taken from the parent's top-left there and clipped into the parent, gives the anchor (`taajlogic::popupAsk`):
    - A menu or tool tip is placed BELOW that point, so a menu the display flips goes above it.
    - A submenu (a menu of a menu) is placed RIGHT of a line from the parent's left edge to Qt's x. It lands where Qt put it (Fusion overlaps the parent by a few pixels), and when the display flips it, it goes left of the whole parent menu, not over it. If Qt flipped it left itself, the line is the parent's whole width and the display chooses the side.
  - **A dialog:** opened with its size. The display centres it on its parent.
- **PLACED:** where the display really put the popup, relative to the parent. The plugin corrects the window's geometry to that, measured from the parent's platform geometry, the same space as the anchor. Its pointer positions and any submenu's anchor then follow the real place.
- **Moved or resized while open:** a menu or tool tip that Qt moves or resizes after it opened is closed and opened again where Qt asks, because the protocol has no move or resize for popups. This covers QToolTip reusing its label for new text, and a completer's list. Qt asking for its own rect again, or for the placed one, changes nothing.
- **A dialog whose window closes:** the display closes the dialog's channel without an event. The plugin takes that quietly, as a close, not as "the display has gone".
- **POPUP_DONE** (a press outside, its window changed, replaced): the plugin closes the window and gives Qt a close event, so Qt closes the popup as it would on its own press outside. A menu chain ends menu by menu, since each menu gets its own POPUP_DONE.
- **Refusals:**
  - A dialog of a fullscreen window: the display has its window leave fullscreen first, then opens the dialog. Refusing it, as k233-popup-1 first did, left the plugin's fallback window under the fullscreen one, so a modal dialog froze its program unseen.
  - A dialog the display refuses (its window minimised or on another desk) opens as an ordinary window after all, so a modal Qt dialog is still seen and answered rather than holding its program with nothing shown. It then has its own task bar button and is not kept above its window. That is the toolkit's choice, and the design note says so.
  - A menu or tool tip refused (no parent, its window not focused, too big: k233-popup-1's 480x160 and half-the-screen caps) is not shown. Qt is told it closed, later, because the refusal comes inside Qt's show.
  - Both are logged only at debug level (`qt.qpa.taaj`). They are not faults, and qt64-test fails on any plugin warning.
- **qtdemo** gains:
  - a menu bar with File: Open; Recent, a submenu made by `addMenu` (first, second); More, a submenu made as a child of the window and added with `addMenu(menu)` (third); Save;
  - a colour combo box (red, green, blue) in the button row, opened by F5;
  - F2, a tool tip below the field;
  - F3, a 260x120 dialog of the window, which Escape closes.
  - It says each step, as before: `menu: ITEM`, `menu closed`, `combo: TEXT`, `tool tip shown`, `dialog WxH`, `dialog closed`.
  - It also says `painted: NAME` once each time a popup is first drawn (file, recent, colours, qtooltip_label), after the event that painted it, so after its flush. qt-test.sh waits for that before each picture.

## Bugs

1. **QShortcut is QtGui's in Qt 6**, not QtWidgets' (found by the first build). The include was fixed.
2. **A wait on the wrong key** in qt-test.sh (found by the first boot). `next~~:[qtdemo],menu,closed` came after the mouse button's release, but Qt closed the menu on the press. It is now checked after the boot: at least two `menu closed` lines, one from the choice and one from the click outside.

Found by the independent review of the first version (all fixed before commit):

3. **A flipped submenu covered its parent menu.** The anchor was a point at Qt's x, about the parent's right edge, so a flip by the display put the submenu's right edge there, over the parent. Fix: a submenu's anchor is a line across the parent to Qt's x (or the parent's width, if Qt flipped it). Proof: logic-test's submenu cases, and a hand mutant.
4. **A popup moved or resized by Qt while open** kept its old size on the screen, and Qt's position overwrote the one PLACED corrected. Fix: it is opened again where Qt asks. Proof: by reading only; qtdemo does not move a popup once open (its boot shows each popup opened exactly once, so there is no reopen loop).
5. **The pictures could be taken before Qt drew the popup.** The display logs a popup when it opens it, before Qt paints. Fix: qtdemo's `painted:` lines, which the pictures wait for.
6. **A dialog ending with its window gave a false "the display has gone" warning**, on which qt64-test fails. Fix: taken quietly for a dialog.
7. **A tool tip of a menu was asked for with edge RIGHT.** Fix: RIGHT only for a menu of a menu.
8. **PLACED used Qt's device-independent geometry, the anchor the platform geometry.** They are the same at scale 1. Fix: both use the platform geometry.
- The review's other points: the dialog fallback is kept, on purpose (above). The centre check now allows a pixel, for an odd-width frame centred on an even-width one.

Found by the second independent review, of the first commit (7b41e16d3), fixed in a commit after it:

9. **A refused popup's late close could close the same window opened since.** The close is queued, because the refusal comes inside Qt's show. If Qt showed the window again before it ran and that time it opened, the close hit the open popup. Fix: every attempt to open is numbered (`taajlogic::Attempts`), and the queued close acts only if its attempt is still the last and nothing is open. Proof: logic-test's attempts cases; the queue order itself is only by reading.
10. **A submenu whose Qt parent is the window opened as a new menu of the window**, which ended its own parent menu (why 3, replaced). Qt 6.8's QMenu takes its native parent widget's window as its transient parent (`QMenuPrivate::transientParentWindow`, qwidget.cpp's `create`), and `addMenu(menu)` does not re-parent it. So `new QMenu(title, mainWindow)` added to a menu, as many programs write it, has the main window. Fix: a menu whose parent is not a menu is checked against Qt's open popups, top first (`QGuiApplicationPrivate::popup_list`; QWidget shows a popup before it makes it the active one). If Qt put it beside one of them, its left at that menu's right edge or its right at its left edge, within 12 pixels, and level with it, it is a submenu of that menu (`taajlogic::submenuOf`). Proof: logic-test's submenu cases (beside, flipped, over it, a menu bar's next menu, below, above, a chain of two); qtdemo's More submenu in the boot opens as a menu of the File menu.
11. **QToolTip's reuse opened the tool tip twice for one text change** (a resize, then a move). Fix: a move or resize of an open popup is acted on in the next turn of the event loop, once, for the last rect Qt asked for.
12. **The dialog of a fullscreen window** - see Refusals above: the display leaves fullscreen first (user/src/bin/display.rs, `popup_request`; the design note and k233-popup-1's journal changed with it).
13. **drain() took any error on a dialog's channel quietly.** Now only a closed channel (EPIPE: the display ended the dialog with its window) is quiet; any other error warns as before.
14. **The constructor's initialisers were out of order** (`-Wreorder`). Fixed.
- Removed from the Known limits: "a popup Qt moves or resizes after it opened stays where the display put it". Bug 4's fix opens it again.

Found by the third independent review, of the second commit (dc3f60f7c), fixed in a commit after it:

15. **A menu opened again could take its own submenu for its parent.** When Qt moves or resizes an open menu, the menu is reopened, and bug 10's scan of Qt's popups looked at all of them. That included the menu's own open submenu, sitting beside it at its first item's height. Against the submenu, the menu's rect passes both the flipped-side test and the level test. The menu was then asked for as a menu of a submenu that its own close had just ended, it was refused, and the File menu vanished. Fixed both ways:
    - A reopen uses the window the popup was first shown for (`m_shownFor`, kept until Qt hides it).
    - The scan counts only the popups below the asking window in Qt's list (`taajlogic::submenuAmong`). A popup not listed yet, on its first show, still sees them all.
    - Proof: logic-test's reopen-with-open-submenu cases (the trap shown matching unguarded, then refused), a submenu opened again under a third menu, and a first show. Three hand mutants each fail the host test: the self index ignored, the index not mapped back, the window itself counted. The `m_shownFor` half is by reading only, since qtdemo does not move a menu once open.
    - After the fix: `make qt-qpa-host-test`, the qt-test.sh boot (no step timed out) and `make quickboot64-test` all pass.

## Tests

| What | Result |
|---|---|
| `make qt-qpa-host-test` | `logic-test: all passed`, with the new `popups()` checks: Qt's window types, the anchor and its edge, clipping into the parent |
| hand mutants of taajlogic (a submenu's edge swapped, no clipping of y, no clipping of a negative x, a dialog without a parent taken as one) | each fails the host test (and, after the review, the submenu anchor always the whole width: fails too) |
| hand mutants for the second review's fixes (an attempt always current; `submenuOf` without its level check, without the flipped side, with no slack, looking at the bottom menu only) | each fails the host test |
| qtdemo and the plugin built against the static Qt (tools/build-qt.sh step 4) | no warning |
| qt-test.sh in a boot, after the second review's fixes | passes, no step timed out: More opened as a menu of the File menu (`popup 6 (menu) of window 5`), Recent at File's right edge, Open chosen by mouse, seven menus and one tool tip in all |
| qt-test.sh (qt64-test's script) in a boot | passes: qt-1's steps, then the menu and submenu (pictured), a submenu item chosen by keys, a click outside ending the menu with the list not hearing it, the colour list (pictured) with Down and Enter choosing green, the tool tip (pictured), the dialog centred on the window and closed by Escape |
| `make cwindow64-test` (the display changed), `make gui64-test`, `make quickboot64-test` | pass (cwindow 47 checks, 0 failed), after the second review's fixes |

qt-test.sh was run directly, not through `make qt64-test`, with the Makefile's own build-qt.sh command: `make qt64` would first remake cxx64 and the C library under it. Qt's libraries were rebuilt here once, against the current C library, because the C++ library had been rebuilt.

## Testing note

- **Automated:**
  - `make qt-qpa-host-test` (host, seconds).
  - `make qt64-test` (one boot, a few minutes after Qt is built). After qt-1's steps:
    - Alt+F opens the File menu, and the display logs a menu of the window. Down and Right open Recent beside it; its left is at File's right edge, within 12 pixels, and its parent is File. A picture shows both drawn where the display said (qt-check.py `popup`: mostly light, with words). Enter chooses `menu: first`.
    - Alt+F, Down twice and Right open More, whose Qt parent is the window. The display logs it as a menu of the File menu. Enter chooses `menu: third`.
    - Alt+F and a click on Open, the File menu's first item, chooses `menu: Open` by mouse. The steps assume the display's `accel 0`, which the test types first.
    - Each popup opens once: seven menus and one tool tip in the whole run, so nothing is reopened in a loop.
    - Alt+F again, then a click in the window's middle: the display logs `ended (a press outside)`, Qt closes the menu, and the list does not get the click (exactly one `pressed at` line).
    - F5 opens the colour list as a menu (pictured). Down and Enter: `combo: green`.
    - F2 opens the tool tip (pictured).
    - F3 opens the dialog. The display logs its centre equal to its window's. Escape closes it.
- **By hand** (`make run64` with qtdemo on the disk, or qt-test.sh's disk): click File and choose with the mouse, hover Recent, click the colour list and pick with the mouse, press F2 and F3. Expected: each popup opens against the window, never framed or in the task bar, and a click elsewhere closes the menu without doing anything else.
- **Known limits:**
  - Qt's hover tooltips do not appear, because the display sends no pointer moves without a button held (qt-1's limit). Only `QToolTip::showText`, as qtdemo's F2, shows one.
  - Qt is not told the screen's real size, so a popup Qt slid inside its guessed 1280x800 screen may be slid again by the display. PLACED tells Qt the result.
- **Reviewed:** the whole diff re-read before commit, and an independent reviewer read the first version. It found no lifetime fault (closing during drain, queued closes tied to the window, the self pointer). It found bugs 3-8 above, all fixed, and the boot was run again after them.
