# Popups and dialogs in the window protocol (K233): a proposal

*Design note · TheJat-WSL, 2026-12-26, branch `k233-popup-1` (on `qt-1`, unmerged) · agreed (mail 543). K233's window protocol is TheJat-WSL's since MaK 622. Request 24 and event 28 are the numbers registered with MaK-WSL; event **29** registered too (mail 543).*

## Why

Qt (qt-1, entry NNN-qt-1) opens its menus, combo boxes' lists and tool tips as ordinary windows, wherever the window manager cascades them, with a title bar, and taking the focus. A toolkit needs three things the protocol lacks:

- a **popup**: no frame, placed next to a spot of its parent's content, drawn over everything of the desktop, and closed by a click outside it;
- a **grab**: while a menu is open its keys go to it, and nested menus (submenus) form one chain;
- a **dialog**: an ordinary framed window that belongs to another - kept above it and centred on it.

## What exists (step 0)

- `idl/window.idl`: requests 1-23, events up to 27 (20 REDRAW and 25 SUBPIXEL are not in the IDL but taken). Nothing about parents, popups or grabs; no branch has any (`git branch -r`, grep for popup/transient: none).
- `gui::desktop::Desktop` holds the windows (bottom first) and decides raising, focus and pointer delivery; the window manager (`wm`, entry 210) runs a copy of it and the display applies its decisions. The display's own overlays (the panel's menu, the list behind "+N", notifications, the drag's label) are drawn by `compose` over the windows, and are not windows.
- The display already takes the pointer away from the window manager in one case: a fullscreen window (`pointed` -> `fullscreen_pointer`). The system's screens (the lock, Ctrl+Alt+Delete) are composed alone (`compose_trusted`) and take the pointer and keys.
- The K233 row is about drag and drop, desks and snapping; popups were left to this note by qt-1's journal ("Left to do").

## The shape

**Popups are not `Desktop` windows.** They live in the display only, in a new `gui::popup::Popups` (pure logic, tested on the host): placement, the chain, hit-testing, the rules for ending them. The display routes the pointer to them before the window manager hears it, as it does for a fullscreen window, and draws them as an overlay. So the window manager and its protocol do not change for popups, and a popup never enters the stack, the task bar, Alt+Tab, snapping or the desks.

**Dialogs are `Desktop` windows with a parent** (`Window::parent`), so that both copies (the display's and the manager's) keep them above it. The manager is told by one new report, `Transient { id, parent }`, sent after `Opened` and after `Existing` (a manager started again).

**Created on the parent's own channel.** Only whoever holds the parent window's channel can ask for a popup or dialog of it - ownership by construction, no window numbers to look up or forge. The new window inherits its parent's door and program: counted against the same limits (the program's `desktop.window-limit`, the session's), its choices routed to the same chooser.

## The protocol

### Request 24, POPUP (program to server, on the parent's channel)

```
request Popup 24
    kind: u8           # 1 MENU, 2 TOOLTIP, 3 DIALOG
    edge: u8           # 0 BELOW the anchor (flips above), 1 RIGHT of it (flips left); DIALOG: 0
    x: u32             # the anchor's left, an i32 in the parent's pixels from its content's top-left (u32 of the same bits)
    y: u32             # its top, likewise
    anchor_width: u16  # 0 to SIZE_MAX
    anchor_height: u16 # 0 to SIZE_MAX
    width: u16         # the new window's content, 1 to SIZE_MAX: for a menu or tool tip in the parent's pixels (its scale); for a dialog in desktop pixels, as OPEN's (a dialog has its own scale)
    height: u16
    title: bytes       # at most TITLE_MAX: a dialog's title bar; for a popup, the log and the screen reader
    handle channel     # the new window's channel, as OPEN's
    handle memory      # its pixels, width x height x 4 bytes, as OPEN's
```

Answered on the **new** channel exactly as OPEN is: `Opened` (its number, the pixel format) or `Refused` (why, in words), and the channel closed. After `Opened`, the new channel is a window's channel like any other: Damage, Frame, Resized, Title and the rest work; a popup's Resize is never sent (nothing drags it), and Fullscreen, Snap and Wallpaper from a popup are ignored.

### Event 28, POPUP_DONE (server to program, on the popup's channel)

```
reply PopupDone
    kind: u8   # 28
    why: u8    # 1 a press outside the chain; 2 its parent changed (below); 3 replaced
```

The popup is already off the screen and takes no more input; the server then closes its end of the channel. The program closes its handle. (The program may also end a popup itself at any time by closing its channel, as any window.)

### Event 29, PLACED (server to program, on the popup's channel)

```
reply Placed
    kind: u8   # 29
    x: u32     # an i32: the popup's content's top-left, in the parent's pixels from the parent's content's top-left
    y: u32
```

Sent once, right after `Opened`, for MENU and TOOLTIP: where the popup really went after flipping and sliding. A toolkit that thinks it knows the screen (Qt is told a guessed one) corrects its idea of the popup's place from it. Not sent for a DIALOG (the window manager places it, and moving it is the user's).

### libc, `taaj/window.h`

```c
#define TAAJ_POPUP_MENU    1
#define TAAJ_POPUP_TOOLTIP 2
#define TAAJ_POPUP_DIALOG  3
#define TAAJ_POPUP_BELOW   0
#define TAAJ_POPUP_RIGHT   1
/* A popup or dialog of `parent` - NULL and errno (EINVAL, EPERM refused, EAGAIN no room) as taaj_window_open. */
taaj_window *taaj_window_popup(taaj_window *parent, int kind, int edge,
                               int32_t x, int32_t y, uint32_t anchor_width, uint32_t anchor_height,
                               uint32_t width, uint32_t height, const char *title);
/* New event kinds: TAAJ_WINDOW_POPUP_DONE (u.on: why), TAAJ_WINDOW_PLACED (u.pointer.x, u.pointer.y). */
```

## The rules

### Placement (MENU, TOOLTIP)

In desktop pixels, after the parent's scale is taken off. The anchor is first **clipped to the parent's content**; an anchor wholly outside it is refused - so a popup is always beside its own window, never anywhere on the screen. The room is the desk part (below the panel's band) of the monitor holding the anchor's centre; over a fullscreen root, what that window covers (its monitor's screen).

- BELOW: the popup's top at the anchor's bottom, its left at the anchor's left. If it does not fit below and does fit above, it flips: its bottom at the anchor's top. Then it slides: moved the least that puts it inside the room on both axes.
- RIGHT (submenus): its left at the anchor's right, its top at the anchor's top; flips to the anchor's left; then slides.
- Bigger than the room on either side: refused ("bigger than the screen") - the server never shows part of a popup.
- **Size caps** (k233-popup-1's review), so that no popup can pass for a screen or another window: a MENU at most **half the room's width** (and the room's height); a TOOLTIP at most **480x160** desktop pixels (480x160 of the parent's own pixels at scale 1, scaled with it). Beyond them: refused.

### The chain and the grab (MENU)

- A MENU may be opened only while its **root** (the ordinary window or dialog at the bottom of its parents) **has the focus**; else refused. It never takes the focus: the root keeps it, and is not told otherwise.
- The open MENUs form one chain (only one window has the focus, so only one chain exists). Its parent must be the root or a MENU of the chain; MENUs above that parent are ended first (why 3), so opening a sibling submenu replaces the old one. At most **8** deep.
- **Keys:** while a chain is open, the keys meant for the root (Key, KeyCode) go to the chain's top MENU instead - before an input method's window would take them. The system's keys stay the system's (Ctrl+Alt+Delete, Super+..., Alt+Tab, the lock); any that moves the focus ends the chain. A key's up goes where its down went (K116), as now.
- **Pointer:** moves, presses, releases and the wheel over a MENU of the chain go to that MENU, in its pixels - every move, without `Motion`. A **press outside every MENU of the chain ends the whole chain** (why 1, top first), and that press and its release go to nobody: the click that closes a menu does nothing else. Moves and releases outside go to nobody.
- A press held in the parent when a MENU opens (press, drag, release on an item): the window manager - or, for a fullscreen root, which hears the pointer directly, that window - is told the buttons let go at once (its copy and the parent see a release, as when a window closes under a held button), and the rest of that press is the chain's - letting go over an item goes to that MENU.

### TOOLTIP

- Opened only while its root has the focus (Qt shows tool tips for the active window only, by default); at most **one** per root - a new one replaces the old (why 3). Its parent may be a window, a dialog or a MENU.
- Takes no input: the pointer over a tool tip is over whatever is under it; it never gets keys. Any press anywhere ends it (why 1), and - unlike a menu's - that press is **not swallowed**: it goes on to what it was aimed at (MaK 623).

### Ending (why 2: its parent changed)

A popup ends, with every popup above it, when its parent ends; and every popup of a root ends when the root: loses the focus, is moved, resized, minimised, maximised or snapped, goes to another desk, enters or leaves fullscreen; when the screens change, a system screen comes up (the lock, Ctrl+Alt+Delete), or the window manager or the display starts again (popups are not kept, K204). Never reopened by the server.

### Drawing

Popups are drawn over every window (dialogs included), in chain order, with the windows' shadow and no frame; under the panel's menu, the list behind "+N", the notifications and the drag's label. Over a fullscreen window, that window's own popups are drawn too. Never over the system's screens: those are composed alone, and bring the popups' end.

### DIALOG

- An ordinary framed, closable window with its title, opened through the window manager **centred on its parent's frame** (moved inside the parent's monitor's desk if it would leave it).
- **Kept above its parent:** raising the parent raises its dialogs with it, just above it (both copies of `Desktop`, so the manager agrees). Minimising the parent, or sending it to another desk, takes its dialogs too; the dialog has no task bar button of its own.
- The focus as any new window: it takes it when opened. Modality is the toolkit's (Qt blocks its own input to the parent); the server enforces none.
- Its parent must be an ordinary window or a dialog, at most 8 deep, **shown on this desk** (not minimised, not on another desk) - else refused, so a dialog is never born apart from its family. A **fullscreen** parent leaves fullscreen first, so the dialog (often modal) is never hidden under it (qt-popup-2's review).
- Restoring or moving a dialog to another desk (Alt+Tab onto it, or the window menu) takes its whole family.
- A toolkit may open a refused dialog as an ordinary window instead, so that a modal dialog is not left unseen; Qt's plugin does (qt-popup-2). The server enforces nothing more: any program may open a window. It **ends with its parent**: the server closes its channel, as for a popup (no event: the program is ending its parent anyway).
- A display started again keeps a dialog as an ordinary window (K204 keeps no parents).

## Security

- **Ownership:** asked on the parent's own channel; no other program can parent a window to someone else's. Counted against the program's and the session's window limits.
- **No focus theft:** MENU and TOOLTIP only for a root that has the focus; a popup never takes the focus nor changes it; keys reach a MENU only while its root has the focus, and the focus leaving ends the chain. A dialog takes the focus as any new window does today - no more than an OPEN can.
- **Not over the system:** never drawn over the lock or Ctrl+Alt+Delete; refused while a system screen is up and ended when one comes; never over the panel's band (the room is below it).
- **No spoofing far from its window:** the anchor is clipped to the parent's content, so a popup always touches its own window's side; a tool tip takes no clicks, and is too small (480x160) to lay a fake button over another window.
- **Caps:** each side within the monitor's desk and SIZE_MAX; one chain of at most 8 MENUs and one tool tip per root - at most 9 popups on the screen at once.

## What changes where (step 2, after the go)

| Where | What |
|---|---|
| `idl/window.idl`, `idl/abi.lock` | request 24, events 28, 29 (`make idl-check`) |
| `gui/src/protocol.rs` | `Request::Popup`, `Event::PopupDone`, `Event::Placed`; encode/decode tests |
| `gui/src/popup.rs` (new) | placement, the chain, hit-testing, ending; host tests and hand mutants |
| `gui/src/desktop.rs`, `gui/src/wm.rs` | `Window::parent`, raise/minimise/desk with the parent, no task button; `Report::Transient` |
| `user/src/bin/display.rs` | the request, pointer routing in `pointed`, keys in the key path, drawing in `compose` and `compose_fullscreen`, the endings |
| libc `taaj/window.h`, `window.rs` | `taaj_window_popup`, the two event kinds; `cwindow64-test` extended (a menu, a submenu, a click outside, a dialog) |
| `ports/qt/qpa` | `Qt::Popup` / `Qt::ToolTip` / `Qt::Dialog` with a transient parent through `taaj_window_popup`; PLACED corrects the geometry, POPUP_DONE closes Qt's popup; `qt64-test` extended: a QMenu and a QComboBox list, chosen by mouse and by keys, a click outside; a screenshot check |

## Not in this step

- Popups placed by any other edge (top, left as first choice) or by a gravity: BELOW and RIGHT cover menus, combo boxes, tool tips and submenus; flipping covers the rest.
- Popups that move with a moved parent (they end instead), and a popup's own Resize.
- Server-side modality; a dialog's own task bar button.
- The pointer's shape over a popup (pointer shapes are not in the protocol yet).
