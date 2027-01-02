# The `window` protocol

*Version 1. Written by `tools/idl` from `idl/window.idl`.*

The window protocol (gui::protocol): how programs open and use windows. OPEN and NOTIFY go on the window server's channel ("windows"); after OPEN, a window's own channel carries the program's requests one way and the server's events the other. Numbers little-endian. The three sets reuse the same first bytes, and the IDL allows a byte once, so only the program's requests on a window's channel are requests here; OPEN, NOTIFY and the events are replies whose first field, `kind`, is their first byte.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Damage (request 1)

Program to server: this part of the window has new pixels. Each 0 to SIZE_MAX.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | x | u16 |
| 3 | y | u16 |
| 5 | width | u16 |
| 7 | height | u16 |

## Title (request 2)

Program to server: a new title, at most TITLE_MAX bytes.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | title | bytes |

## Wrote (request 3)

Program to server: the next damage shows this many new characters (K44, K114).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | count | u32 |

## Copied (request 4)

Program to server: the answer to Copy, `length` bytes of text in the memory object.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | length | u32 |

Handles, in order: memory.

## Resized (request 5)

Program to server: the answer to Resize, the window now this size (1 to SIZE_MAX each), its pixels in the memory object.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | width | u32 |
| 5 | height | u32 |

Handles, in order: memory.

## Attention (request 6)

Program to server: the window asks for the user's attention. Nothing follows.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |

## Setting (request 7)

Program to server: one of the user's settings; `kind` is the display's message for it (ACCEL, CONTRAST, ZOOM, LAYOUT, READER).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |
| 1 | kind | u8 |
| 2 | value | u8 |

## Say (request 8)

Program to server: text for the screen reader to say (K127), 1 to SAY_MAX bytes - said only while the reader is on and the window has the focus.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |
| 1 | text | bytes |

## InputMethod (request 9)

Program to server: this window is an input method's (K234) - never focused; while on, the keys meant for the focused window come to it.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |

## Commit (request 10)

Program to server, from the input method's window: text, 1 to TITLE_MAX bytes of UTF-8, typed into the window the keys were meant for (K234).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 10 |
| 1 | text | bytes |

## Caret (request 11)

Program to server: where the window's caret is, in its pixels - an input method's window goes under it (K234).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 11 |
| 1 | x | u16 |
| 3 | y | u16 |
| 5 | height | u16 |

## Motion (request 12)

Program to server: `on` 1 - send this window every move of the pointer over its content as a Pointer event (buttons 0 when none are held), at most one a frame; 0 - only the moves from a press to its release, as every window starts.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 12 |
| 1 | on | u8 |

## Wallpaper (request 13)

Program to server: the desktop's picture (K231), width x height pixels in the screen's pixel format in the memory object (at least width x height x 4 bytes, sealed: one that is not sealed and cannot be sealed by the server is refused), stretched to cover the desk below the panel's band; 0 x 0: none, the theme's own background again (the memory object then any). Each 0 to SIZE_MAX, both 0 or neither.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 13 |
| 1 | width | u32 |
| 5 | height | u32 |

Handles, in order: memory.

## Drag (request 14)

Program to server, while the user's press in its window is held: a drag (K233) of `length` bytes of text (1 to CLIPBOARD_MAX) in the memory object. Let go over another window's content, that window is sent the text as a Paste; let go elsewhere, or Escape, and nothing is dropped.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 14 |
| 1 | length | u32 |

Handles, in order: memory.

## Opacity (request 15)

Program to server: how opaque the window's content is (K231), 255 solid (as every window starts); less, what is behind shows through. The server takes the nearest step of 8 below 255, never below 135; the title bar and border stay solid.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 15 |
| 1 | opacity | u8 |

## Choose (request 16)

Program to server: a file asked of the file chooser (K279) - `save` 1 for a save, 0 an open; a title of at most 48 bytes (gui::chooser::TITLE_MAX) shown in the chooser's window; a suggested name, for a save, a plain name (no '/', not . or .., at most NAME_MAX 64 bytes, not ending .saving) - never a path: where the chooser starts is its own choice. One at a time per window: a second while one is open is answered Chosen (Refused). The answer is the event Chosen.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 16 |
| 1 | save | u8 |
| 2 | title | text8 |
| after | name | text |

## Done (request 17)

Program to server: the file a save was given is written (`kept` 1), and the chooser may put it in place of the old one in one step; 0, given up - the chooser removes it, and the old file stays as it was. A window that closes first has given up.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 17 |
| 1 | kept | u8 |

## Frame (request 18)

Program to server (window-frames-1): tell me when what this window has damaged so far is on the screen - answered by the event Shown with this `serial`, once: after the frame that composes it is drawn and flushed; with no damage waiting, at the display's next tick; a window minimised, or the screen off, at most one a second (throttled, never not at all). One waits a window: a second before the first is answered answers the first at once, discarded (its pixels were drawn over before they were shown). A display that does not know it ignores it - the program then paces itself.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 18 |
| 1 | serial | u32 |

## Scaled (request 19)

Program to server (desktop-k232-1): the window's pixels are drawn at this scale from the next Resized on, 1 to 3 of its pixels to each of the desktop's. The first says the program can draw at any scale it is told (the event Scale); until then the window is drawn at 1 and enlarged by the display, as every window was. Each Scale is answered with this, then the Resized that answers the Resize after it. Everything the program says stays in its own pixels.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 19 |
| 1 | scale | u8 |

## DragFile (request 20)

Program to server, while the user's press in its window is held (desktop-k232-1, K233): a file joins the drag under way from this window, or starts one - its plain name (no '/', not . or .., at most 64 bytes), `writable` 1 if the window it is dropped on may write it. The one handle is the file, opened by this program: read-only unless `writable`. Let go over a window that takes drops (Drops), that window is sent Dropped with the file; over one that does not, the drag's text, if any, is pasted as before and the file given to no one; Escape, nothing.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 20 |
| 1 | writable | u8 |
| 2 | name | text |

Handles, in order: file.

## Drops (request 21)

Program to server (desktop-k232-1): files may (1) or may not (0) be dropped on this window; every window starts not taking them.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 21 |
| 1 | on | u8 |

## Buffer (request 22)

Program to server (k229-compose-1, K229 step 3; request 22, after desktop-k232-1's 19-21): this window's pixels are a GPU resource the program draws into with virgl, shared by the GPU's driver (gpu3d.idl's Share) - its number and its proof. The display composes it on the GPU in place of the window's memory, until the window closes, it is resized, or Buffer comes with share 0 (no handle): the memory again. Answered by the event Buffered. Damage, Frame and the rest work as ever; Frame's Shown comes once the host's GPU has drawn the frame.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 22 |
| 1 | share | u32 |

Handles, in order: proof.

## Fullscreen (request 23)

Program to server: cover the whole screen, panel and all (`on` 1), or not any more (0) - K125, k125-lock-1. Allowed only to a program whose manifest says `fullscreen` (its door's permission, Program below), and only while its window has the focus; else answered Fullscreen with 2 (refused). The user's Super+F does it for any window. Leaving is always allowed; Super+F and Ctrl+Alt+Delete always leave.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 23 |
| 1 | on | u8 |

## ChooseKinds (request 30)

Program to server (K279's extension rules, small-power-1; 30, leaving 24-29 for K233's popups): Choose, taking only files of `kinds` - extensions without their dot, comma-separated, each 1 to 8 lower-case ASCII letters and digits, at most 8 (gui::chooser::kinds_valid), never empty (that is Choose). The chooser lists only files of those kinds, and a save's name gets the first kind's extension when it has none of them. As Choose otherwise; answered by Chosen.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 30 |
| 1 | save | u8 |
| 2 | title | text8 |
| after | name | text8 |
| after | kinds | text |

## OpenPath (request 31)

Program to server (files-launch-1; 31, after ChooseKinds's 30 - 25-29 still K233's): open this file or folder as the desk opens one, if the program's manifest says `opens` (Program's permits bit 2). The display asks the terminal's shell, which starts the program that opens its kind (gui::launcher::opener) with the path as its one argument and that program's own manifest's rights - never the asking program's. Only while the window has the focus. The path: absolute, not the root alone, at most LAUNCH_MAX (56) bytes, printable ASCII with no blank, quote or backslash (gui::protocol::open_path_valid, abi::stream::launched_path's rule); any other is dropped. Nothing answers it.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 31 |
| 1 | path | bytes |

## Popup (request 24)

Program to server (k233-popup-1, K233, mail 543): a popup or dialog of this window - asked on its own channel, so only its owner can. `kind` 1 MENU (takes the keys and the pointer while open; a press outside its chain ends it), 2 TOOLTIP (takes nothing; any press ends it and goes on where it was aimed - only a menu's ending press is swallowed), 3 DIALOG (a framed window kept above this one, centred on it); `edge` 0 below the anchor (flipped above if it fits only there), 1 right of it (flipped left), a DIALOG's 0; the anchor (x and y are i32, here u32 of the same bits) in this window's pixels from its content's top-left, its sides 0 to SIZE_MAX, cut to the content (wholly outside: refused); the new window's size in this window's pixels, 1 to SIZE_MAX each; a title of at most TITLE_MAX bytes. A MENU or TOOLTIP only while this window (or the window under its menus) has the focus, at most 8 menus deep, one tool tip. The handles, as OPEN's: the new window's channel and its memory of width x height x 4 bytes; the answer, Opened or Refused, comes on the new channel. Ended with its parent.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 24 |
| 1 | kind | u8 |
| 2 | edge | u8 |
| 3 | x | u32 |
| 7 | y | u32 |
| 11 | anchor_width | u16 |
| 13 | anchor_height | u16 |
| 15 | width | u16 |
| 17 | height | u16 |
| 19 | title | bytes |

Handles, in order: channel, memory.

## Open (a reply)

Program to server, on "windows": kind 1 (OPEN), a window of this size (1 to SIZE_MAX each) and title (at most TITLE_MAX bytes). The handles: the window's channel, and its memory of width x height x 4 bytes.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | width | u16 |
| 3 | height | u16 |
| 5 | title | bytes |

Handles, in order: channel, memory.

## Notify (a reply)

Program to server, on "windows": kind 2 (NOTIFY), a notification of 1 to NOTICE_MAX bytes of UTF-8.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | text | text |

## Session (a reply)

Log-in to server, on "windows.sessions" - the display's session door, which only the log-in is given (K279, chooser-session-2; its own door since k279-door-1): kind 3 (SESSION), nothing after it, and exactly three handles: the session's door (a channel's receiving end; its programs' "windows"), its own file chooser's requests (a channel's sending end), its hold (one end of a channel; the log-in keeps the other and closes it when the session ends). On the machine's "windows" (refused, 5), on a session's door (refused, 1), or with other handles, all three are closed and nothing is registered. Answered on the hold: SessionRegistered or SessionRefused. A window opened through a session's door has its choices passed to that session's chooser only.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

Handles, in order: channel, channel, channel.

## SessionChooser (a reply)

Log-in to server, on a session's hold (K279, k279-restart-1): kind 4 (SESSION_CHOOSER), nothing after it, and exactly one handle: the requests (a channel's sending end) of the session's file chooser, started again after the one before ended. Put in its place: a choice the old one had open is answered Cancelled, and the session's windows choose through the new one. Answered on the hold: SessionRegistered (the session's own number) or SessionRefused (3 the handle is the display's already, 4 the session is not live). Anything else on the hold is dropped, its handles closed.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

Handles, in order: channel.

## DeskPicture (a reply)

Program to server, on "windows" or any door a window may be opened through (desktop-basics-1): kind 7 (DESK_PICTURE), the desktop's picture without a window - `wallpaper`'s - of width x height pixels (both 1 to SIZE_MAX, or both 0 for none: the drawn wallpaper again), laid as `fit` says (0 fill, 1 fit, 2 centre), in XRGB8888. Exactly one handle: a sealed memory object of at least width x height x 4 bytes (one not sealed, or that cannot be sealed, is refused, as Wallpaper's is). Not answered; refused: the handle closed, and why logged.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | width | u32 |
| 5 | height | u32 |
| 9 | fit | u8 |

Handles, in order: memory.

## Program (a reply)

Init's shell to server, on "windows.sessions" (K125, k125-lock-1): kind 5 (PROGRAM), a program's own door - `permits` a bit each: 1 if its windows may cover the screen when it asks (its manifest's `fullscreen`), 2 if they may ask the desk to open a file or folder (OpenPath; its manifest's `opens`, files-launch-1), 4 if it is a publisher's app, a third party's, whose windows may not be the input method (InputMethod; publishers-1) - a display before that bit refuses the door; no other bit - and exactly one handle: the receiving end of a channel whose sending end the shell gives the program as its "windows". Windows opened through it count against one program's limit (the setting desktop.window-limit). Not answered: refused (other bytes, other handles, the display's table of doors full), the handle is closed.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | permits | u8 |

Handles, in order: channel.

## Checker (a reply)

Log-in to server, on "windows.sessions" (K125, k125-lock-1): kind 6 (CHECKER), nothing after it, and exactly one handle: one end of a channel the log-in keeps the other end of for its session's life. The screen lock then opens only with the session's user's password: the display sends CheckAsk on it, the log-in answers CheckRight or CheckWrong. Closed, the session ended.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

Handles, in order: channel.

## CheckAsk (a reply)

Server to log-in, on the checker: kind 1, is this (1 to 64 bytes) the session's user's password? Wiped by both sides once used.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | password | bytes |

## CheckLocked (a reply)

Server to log-in, on the checker (keyd-lock-1): kind 2, the screen is locked - nothing after it, not answered. The log-in locks the session's user's key ring (keyd's Lock on its copy of the session's ring channel) and opens it again (keyd's Session) with the password that next opens the lock, once it found it right. Sent at each lock, and again by a display started again locked; one for a ring locked already changes nothing.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

## CheckRight (a reply)

Log-in to server, on the checker: kind 1, it is.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

## CheckWrong (a reply)

Log-in to server, on the checker: kind 2, it is not - and the log-in checks again for that name only after `wait_ms`.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | wait_ms | u32 |

## SessionRegistered (a reply)

Server to log-in, on a session's hold: kind 1, registered as this session.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | id | u32 |

## SessionRefused (a reply)

Server to log-in, on a session's hold: kind 2, refused - 1 it came through a session's door, 2 SESSIONS_MAX are registered, 3 a handle of it is another session's already, 4 (to SessionChooser) its session is not live, 5 it came on the machine's "windows", not the session door.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | why | u8 |

## Opened (a reply)

Server to program: kind 1 (OPENED), the window's number and the screen's pixel format.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | id | u32 |
| 5 | red_size | u8 |
| 6 | red_shift | u8 |
| 7 | green_size | u8 |
| 8 | green_shift | u8 |
| 9 | blue_size | u8 |
| 10 | blue_shift | u8 |

## Refused (a reply)

Server to program: kind 2 (REFUSED), why, in words for a person.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | why | bytes |

## Key (a reply)

Server to program: kind 3 (KEY), the bytes a terminal sends for the keys typed; at least one.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | bytes | bytes |

## Pointer (a reply)

Server to program: kind 4 (POINTER), where (x and y are i32, here u32 of the same bits) and the buttons held.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | x | u32 |
| 5 | y | u32 |
| 9 | buttons | u8 |

## Focus (a reply)

Server to program: kind 5 (FOCUS), 1 got the focus, 0 lost it.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | focused | u8 |

## Close (a reply)

Server to program: kind 6 (CLOSE), its close box was clicked.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

## KeyCode (a reply)

Server to program: kind 7 (KEY_CODE), a key code (Linux's), 1 down or 0 up, and the modifiers held (1 SHIFT, 2 CONTROL, 4 ALT, 8 SUPER).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | code | u16 |
| 3 | down | u8 |
| 4 | modifiers | u8 |

## Wheel (a reply)

Server to program: kind 8 (WHEEL), where (i32s, here u32 of the same bits) and the clicks (an i8, here u8 of the same bits).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | x | u32 |
| 5 | y | u32 |
| 9 | clicks | u8 |

## Copy (a reply)

Server to program: kind 9 (COPY), the user asked to copy.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

## Paste (a reply)

Server to program: kind 10 (PASTE), `length` bytes of text in the read-only memory object.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | length | u32 |

Handles, in order: memory.

## Resize (a reply)

Server to program: kind 11 (RESIZE), draw at this size and answer Resized.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | width | u32 |
| 5 | height | u32 |

## Cut (a reply)

Server to program: kind 12 (CUT), as Copy, and the program takes the selection out.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

## Launch (a reply)

Server to program, to the terminal only: kind 13 (LAUNCH), the name of a program to start, or (desktop-basics-1) a path to open or a desktop command, 1 to LAUNCH_MAX (56) bytes - what fits a 64-byte stream message after abi::stream::LAUNCH's 8 bytes.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | name | bytes |

## Contrast (a reply)

Server to program: kind 14 (CONTRAST), high contrast 1 on, 0 off.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | on | u8 |

## Reader (a reply)

Server to program: kind 15 (READER), the screen reader 1 on, 0 off (K127).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | on | u8 |

## Speak (a reply)

Server to program, to the terminal only: kind 16 (SPEAK), what the screen reader's voice says, 0 to SAY_MAX bytes - none to stop (K127).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | text | bytes |

## Light (a reply)

Server to program: kind 17 (LIGHT), the light theme 1 on, 0 off (K231) - high contrast, when on, still wins.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | on | u8 |

## InputMethodOn (a reply)

Server to program, to the input method's window only: kind 18, the input method 1 on, 0 off (K234).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | on | u8 |

## SpeakAfter (a reply)

Server to program, to the terminal only: kind 19 (SPEAK_AFTER), the focused window's own text for the screen reader's voice, 1 to SAY_MAX bytes - said once the display's words (Speak) are said, never cutting them off (K127).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | text | bytes |

## Redraw (a reply)

Server to program: kind 20 (REDRAW, K204's rest, desktop-19), draw the whole window again and send its damage - a display started again showed it from what it kept. Nothing follows.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |

## Subpixel (a reply)

Server to program: kind 25 (SUBPIXEL, m8-small-1, K231), draw text 0 in grey, 1 for an LCD's RGB stripes, 2 for BGR (gui::subpixel).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | way | u8 |

## Accent (a reply)

Server to program: kind 30 (ACCENT, look-1), the accent colour - red, green, blue: the colour of a focus ring, a selection, anything the program marks as the system's (toolkit::Role::Accent, Focus, Selection; Theme::accented). Sent to every window when it changes, and to a new one after Opened while it is not the default amber (E8A838); to every kept window, amber too, after the display restarts. High contrast, when on, still wins. A program that does not know it stays amber. (29 is PLACED; provisional.)

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | red | u8 |
| 2 | green | u8 |
| 3 | blue | u8 |

## ReduceMotion (a reply)

Server to program: kind 31 (REDUCE_MOTION, widgets-1, K231), reduce motion 1 on, 0 off: while on, the program moves nothing by itself (a busy progress bar stands still, striped). Sent as Accent is: to every window when it changes, and to a new one after Opened while it is on; to every kept window after the display restarts. A program that does not know it moves as before. (30 is ACCENT; provisional.)

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | on | u8 |

## PopupDone (a reply)

Server to program, on a popup's channel: kind 28 (POPUP_DONE, k233-popup-1) - the popup ended: `why` 1 a press outside its chain, 2 its parent changed (closed, moved, resized, put away, lost the focus; the screens changed, a system screen came up), 3 another took its place. It is off the screen already; the server closes its end of the channel next.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | why | u8 |

## Placed (a reply)

Server to program, on a menu's or tool tip's channel: kind 29 (PLACED, k233-popup-1), once after Opened - where it went after flipping and sliding to stay on the screen: its content's top-left (i32s, here u32 of the same bits) in its parent's pixels from the parent's content's top-left.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | x | u32 |
| 5 | y | u32 |

## FullscreenState (a reply)

Server to program: kind 27 (FULLSCREEN_STATE), K125, k125-lock-1 - `state` 1 the window covers the screen now (a Resize to the screen's size comes too), 0 it no longer does (and a Resize back), 2 its Fullscreen was refused.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | state | u8 |

## Chosen (a reply)

Server to program: kind 21 (CHOSEN), the file chooser's answer to Choose (K279) - `status` 0 picked, 1 cancelled, 2 failed, 3 refused - and, when picked, the plain name the user chose and the one file: open only to read for an open, only to write for a save (an empty file beside the one chosen, put in place on Done). No handle when not picked.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | status | u8 |
| 2 | name | text |

Handles, in order: file.

## Shown (a reply)

Server to program: kind 22 (SHOWN), the answer to Frame (window-frames-1) - its `serial`; `shown` 1 drawn on the screen; 0 not drawn - the window minimised or the screen off, answered throttled; 2 discarded - drawn over by the window's next frame before it was shown; `time` the monotonic clock's nanoseconds (CLOCK_MONOTONIC) when the frame was flushed, or when it was answered if not shown; `refresh` nanoseconds from one of the display's frames to the next (its tick, 10,000,000).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | serial | u32 |
| 5 | shown | u8 |
| 6 | time | u64 |
| 14 | refresh | u32 |

## Scale (a reply)

Server to program, to a window that sent Scaled (desktop-k232-1): kind 23 (SCALE), draw at this scale, 1 to 3 - that of the monitor holding most of the window; sent when it first says Scaled and whenever the scale changes, then a Resize to its size at that scale.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | scale | u8 |

## Dropped (a reply)

Server to program, to a window that takes drops (desktop-k232-1, K233): kind 24 (DROPPED), a file the user dragged from another window and let go over this one's content - its plain name, never a path, and `writable` 1 if the source let it be written. The one handle is that file only, read-only unless `writable`.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | writable | u8 |
| 2 | name | text |

Handles, in order: file.

## Buffered (a reply)

Server to program: kind 26 (BUFFERED; after 22-24 and TheJat-WSL's 25), the answer to Buffer (k229-compose-1) - and said again when the GPU's pixels stop being shown - `status` 0 the window is composed from the GPU resource; 1 the window's memory is shown: the display composes no GPU resources (no 3D device, or another screen), or Buffer came with share 0; 2 refused - not a share, not its proof, or bound to another window; 3 gone - the resource destroyed, or the GPU's driver started again: the window's memory is shown again.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | status | u8 |

