/* The `window` protocol, version 1. The window protocol (gui::protocol): how programs open and use windows. OPEN and NOTIFY go on the window server's channel ("windows"); after OPEN, a window's own channel carries the program's requests one way and the server's events the other. Numbers little-endian. The three sets reuse the same first bytes, and the IDL allows a byte once, so only the program's requests on a window's channel are requests here; OPEN, NOTIFY and the events are replies whose first field, `kind`, is their first byte.
 * Written by tools/idl from idl/window.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_WINDOW_H
#define TAAJ_PROTOCOL_WINDOW_H

#include <taaj/wire.h>

#define WINDOW_VERSION 1
#define WINDOW_OP_VERSION 0
#define WINDOW_OP_DAMAGE 1
#define WINDOW_OP_TITLE 2
#define WINDOW_OP_WROTE 3
#define WINDOW_OP_COPIED 4
#define WINDOW_OP_RESIZED 5
#define WINDOW_OP_ATTENTION 6
#define WINDOW_OP_SETTING 7
#define WINDOW_OP_SAY 8
#define WINDOW_OP_INPUT_METHOD 9
#define WINDOW_OP_COMMIT 10
#define WINDOW_OP_CARET 11
#define WINDOW_OP_MOTION 12
#define WINDOW_OP_WALLPAPER 13
#define WINDOW_OP_DRAG 14
#define WINDOW_OP_OPACITY 15
#define WINDOW_OP_CHOOSE 16
#define WINDOW_OP_DONE 17
#define WINDOW_OP_FRAME 18
#define WINDOW_OP_SCALED 19
#define WINDOW_OP_DRAG_FILE 20
#define WINDOW_OP_DROPS 21
#define WINDOW_OP_BUFFER 22
#define WINDOW_OP_FULLSCREEN 23
#define WINDOW_OP_CHOOSE_KINDS 30
#define WINDOW_OP_OPEN_PATH 31
#define WINDOW_OP_POPUP 24

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t window_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Program to server: this part of the window has new pixels. Each 0 to SIZE_MAX. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_damage_encode(unsigned char *out, size_t room, uint16_t x, uint16_t y, uint16_t width, uint16_t height)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u16(out, room, &at, x))
        return 0;
    if (!taaj_put_u16(out, room, &at, y))
        return 0;
    if (!taaj_put_u16(out, room, &at, width))
        return 0;
    if (!taaj_put_u16(out, room, &at, height))
        return 0;
    return at;
}

/* Program to server: a new title, at most TITLE_MAX bytes. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_title_encode(unsigned char *out, size_t room, const void *title, size_t title_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_bytes(out, room, &at, title, title_length))
        return 0;
    return at;
}

/* Program to server: the next damage shows this many new characters (K44, K114). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_wrote_encode(unsigned char *out, size_t room, uint32_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u32(out, room, &at, count))
        return 0;
    return at;
}

/* Program to server: the answer to Copy, `length` bytes of text in the memory object. Handles: memory. Its length, or 0 if it does not fit. */
static inline size_t window_copied_encode(unsigned char *out, size_t room, uint32_t length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_u32(out, room, &at, length))
        return 0;
    return at;
}

/* Program to server: the answer to Resize, the window now this size (1 to SIZE_MAX each), its pixels in the memory object. Handles: memory. Its length, or 0 if it does not fit. */
static inline size_t window_resized_encode(unsigned char *out, size_t room, uint32_t width, uint32_t height)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_u32(out, room, &at, width))
        return 0;
    if (!taaj_put_u32(out, room, &at, height))
        return 0;
    return at;
}

/* Program to server: the window asks for the user's attention. Nothing follows. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_attention_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    return at;
}

/* Program to server: one of the user's settings; `kind` is the display's message for it (ACCEL, CONTRAST, ZOOM, LAYOUT, READER). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_setting_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t value)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, value))
        return 0;
    return at;
}

/* Program to server: text for the screen reader to say (K127), 1 to SAY_MAX bytes - said only while the reader is on and the window has the focus. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_say_encode(unsigned char *out, size_t room, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    if (!taaj_put_bytes(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* Program to server: this window is an input method's (K234) - never focused; while on, the keys meant for the focused window come to it. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_input_method_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    return at;
}

/* Program to server, from the input method's window: text, 1 to TITLE_MAX bytes of UTF-8, typed into the window the keys were meant for (K234). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_commit_encode(unsigned char *out, size_t room, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 10))
        return 0;
    if (!taaj_put_bytes(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* Program to server: where the window's caret is, in its pixels - an input method's window goes under it (K234). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_caret_encode(unsigned char *out, size_t room, uint16_t x, uint16_t y, uint16_t height)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 11))
        return 0;
    if (!taaj_put_u16(out, room, &at, x))
        return 0;
    if (!taaj_put_u16(out, room, &at, y))
        return 0;
    if (!taaj_put_u16(out, room, &at, height))
        return 0;
    return at;
}

/* Program to server: `on` 1 - send this window every move of the pointer over its content as a Pointer event (buttons 0 when none are held), at most one a frame; 0 - only the moves from a press to its release, as every window starts. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_motion_encode(unsigned char *out, size_t room, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 12))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Program to server: the desktop's picture (K231), width x height pixels in the screen's pixel format in the memory object (at least width x height x 4 bytes, sealed: one that is not sealed and cannot be sealed by the server is refused), stretched to cover the desk below the panel's band; 0 x 0: none, the theme's own background again (the memory object then any). Each 0 to SIZE_MAX, both 0 or neither. Handles: memory. Its length, or 0 if it does not fit. */
static inline size_t window_wallpaper_encode(unsigned char *out, size_t room, uint32_t width, uint32_t height)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 13))
        return 0;
    if (!taaj_put_u32(out, room, &at, width))
        return 0;
    if (!taaj_put_u32(out, room, &at, height))
        return 0;
    return at;
}

/* Program to server, while the user's press in its window is held: a drag (K233) of `length` bytes of text (1 to CLIPBOARD_MAX) in the memory object. Let go over another window's content, that window is sent the text as a Paste; let go elsewhere, or Escape, and nothing is dropped. Handles: memory. Its length, or 0 if it does not fit. */
static inline size_t window_drag_encode(unsigned char *out, size_t room, uint32_t length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 14))
        return 0;
    if (!taaj_put_u32(out, room, &at, length))
        return 0;
    return at;
}

/* Program to server: how opaque the window's content is (K231), 255 solid (as every window starts); less, what is behind shows through. The server takes the nearest step of 8 below 255, never below 135; the title bar and border stay solid. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_opacity_encode(unsigned char *out, size_t room, uint8_t opacity)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 15))
        return 0;
    if (!taaj_put_u8(out, room, &at, opacity))
        return 0;
    return at;
}

/* Program to server: a file asked of the file chooser (K279) - `save` 1 for a save, 0 an open; a title of at most 48 bytes (gui::chooser::TITLE_MAX) shown in the chooser's window; a suggested name, for a save, a plain name (no '/', not . or .., at most NAME_MAX 64 bytes, not ending .saving) - never a path: where the chooser starts is its own choice. One at a time per window: a second while one is open is answered Chosen (Refused). The answer is the event Chosen. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_choose_encode(unsigned char *out, size_t room, uint8_t save, const void *title, size_t title_length, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 16))
        return 0;
    if (!taaj_put_u8(out, room, &at, save))
        return 0;
    if (!taaj_put_text8(out, room, &at, title, title_length))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* Program to server: the file a save was given is written (`kept` 1), and the chooser may put it in place of the old one in one step; 0, given up - the chooser removes it, and the old file stays as it was. A window that closes first has given up. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_done_encode(unsigned char *out, size_t room, uint8_t kept)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 17))
        return 0;
    if (!taaj_put_u8(out, room, &at, kept))
        return 0;
    return at;
}

/* Program to server (window-frames-1): tell me when what this window has damaged so far is on the screen - answered by the event Shown with this `serial`, once: after the frame that composes it is drawn and flushed; with no damage waiting, at the display's next tick; a window minimised, or the screen off, at most one a second (throttled, never not at all). One waits a window: a second before the first is answered answers the first at once, discarded (its pixels were drawn over before they were shown). A display that does not know it ignores it - the program then paces itself. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_frame_encode(unsigned char *out, size_t room, uint32_t serial)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 18))
        return 0;
    if (!taaj_put_u32(out, room, &at, serial))
        return 0;
    return at;
}

/* Program to server (desktop-k232-1): the window's pixels are drawn at this scale from the next Resized on, 1 to 3 of its pixels to each of the desktop's. The first says the program can draw at any scale it is told (the event Scale); until then the window is drawn at 1 and enlarged by the display, as every window was. Each Scale is answered with this, then the Resized that answers the Resize after it. Everything the program says stays in its own pixels. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_scaled_encode(unsigned char *out, size_t room, uint8_t scale)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 19))
        return 0;
    if (!taaj_put_u8(out, room, &at, scale))
        return 0;
    return at;
}

/* Program to server, while the user's press in its window is held (desktop-k232-1, K233): a file joins the drag under way from this window, or starts one - its plain name (no '/', not . or .., at most 64 bytes), `writable` 1 if the window it is dropped on may write it. The one handle is the file, opened by this program: read-only unless `writable`. Let go over a window that takes drops (Drops), that window is sent Dropped with the file; over one that does not, the drag's text, if any, is pasted as before and the file given to no one; Escape, nothing. Handles: file. Its length, or 0 if it does not fit. */
static inline size_t window_drag_file_encode(unsigned char *out, size_t room, uint8_t writable, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 20))
        return 0;
    if (!taaj_put_u8(out, room, &at, writable))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* Program to server (desktop-k232-1): files may (1) or may not (0) be dropped on this window; every window starts not taking them. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_drops_encode(unsigned char *out, size_t room, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 21))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Program to server (k229-compose-1, K229 step 3; request 22, after desktop-k232-1's 19-21): this window's pixels are a GPU resource the program draws into with virgl, shared by the GPU's driver (gpu3d.idl's Share) - its number and its proof. The display composes it on the GPU in place of the window's memory, until the window closes, it is resized, or Buffer comes with share 0 (no handle): the memory again. Answered by the event Buffered. Damage, Frame and the rest work as ever; Frame's Shown comes once the host's GPU has drawn the frame. Handles: proof. Its length, or 0 if it does not fit. */
static inline size_t window_buffer_encode(unsigned char *out, size_t room, uint32_t share)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 22))
        return 0;
    if (!taaj_put_u32(out, room, &at, share))
        return 0;
    return at;
}

/* Program to server: cover the whole screen, panel and all (`on` 1), or not any more (0) - K125, k125-lock-1. Allowed only to a program whose manifest says `fullscreen` (its door's permission, Program below), and only while its window has the focus; else answered Fullscreen with 2 (refused). The user's Super+F does it for any window. Leaving is always allowed; Super+F and Ctrl+Alt+Delete always leave. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_fullscreen_encode(unsigned char *out, size_t room, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 23))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Program to server (K279's extension rules, small-power-1; 30, leaving 24-29 for K233's popups): Choose, taking only files of `kinds` - extensions without their dot, comma-separated, each 1 to 8 lower-case ASCII letters and digits, at most 8 (gui::chooser::kinds_valid), never empty (that is Choose). The chooser lists only files of those kinds, and a save's name gets the first kind's extension when it has none of them. As Choose otherwise; answered by Chosen. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_choose_kinds_encode(unsigned char *out, size_t room, uint8_t save, const void *title, size_t title_length, const void *name, size_t name_length, const void *kinds, size_t kinds_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 30))
        return 0;
    if (!taaj_put_u8(out, room, &at, save))
        return 0;
    if (!taaj_put_text8(out, room, &at, title, title_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_text(out, room, &at, kinds, kinds_length))
        return 0;
    return at;
}

/* Program to server (files-launch-1; 31, after ChooseKinds's 30 - 25-29 still K233's): open this file or folder as the desk opens one, if the program's manifest says `opens` (Program's permits bit 2). The display asks the terminal's shell, which starts the program that opens its kind (gui::launcher::opener) with the path as its one argument and that program's own manifest's rights - never the asking program's. Only while the window has the focus. The path: absolute, not the root alone, at most LAUNCH_MAX (56) bytes, printable ASCII with no blank, quote or backslash (gui::protocol::open_path_valid, abi::stream::launched_path's rule); any other is dropped. Nothing answers it. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_open_path_encode(unsigned char *out, size_t room, const void *path, size_t path_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 31))
        return 0;
    if (!taaj_put_bytes(out, room, &at, path, path_length))
        return 0;
    return at;
}

/* Program to server (k233-popup-1, K233, mail 543): a popup or dialog of this window - asked on its own channel, so only its owner can. `kind` 1 MENU (takes the keys and the pointer while open; a press outside its chain ends it), 2 TOOLTIP (takes nothing; any press ends it and goes on where it was aimed - only a menu's ending press is swallowed), 3 DIALOG (a framed window kept above this one, centred on it); `edge` 0 below the anchor (flipped above if it fits only there), 1 right of it (flipped left), a DIALOG's 0; the anchor (x and y are i32, here u32 of the same bits) in this window's pixels from its content's top-left, its sides 0 to SIZE_MAX, cut to the content (wholly outside: refused); the new window's size in this window's pixels, 1 to SIZE_MAX each; a title of at most TITLE_MAX bytes. A MENU or TOOLTIP only while this window (or the window under its menus) has the focus, at most 8 menus deep, one tool tip. The handles, as OPEN's: the new window's channel and its memory of width x height x 4 bytes; the answer, Opened or Refused, comes on the new channel. Ended with its parent. Handles: channel, memory. Its length, or 0 if it does not fit. */
static inline size_t window_popup_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t edge, uint32_t x, uint32_t y, uint16_t anchor_width, uint16_t anchor_height, uint16_t width, uint16_t height, const void *title, size_t title_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 24))
        return 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, edge))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u16(out, room, &at, anchor_width))
        return 0;
    if (!taaj_put_u16(out, room, &at, anchor_height))
        return 0;
    if (!taaj_put_u16(out, room, &at, width))
        return 0;
    if (!taaj_put_u16(out, room, &at, height))
        return 0;
    if (!taaj_put_bytes(out, room, &at, title, title_length))
        return 0;
    return at;
}

/* Program to server, on "windows": kind 1 (OPEN), a window of this size (1 to SIZE_MAX each) and title (at most TITLE_MAX bytes). The handles: the window's channel, and its memory of width x height x 4 bytes. Handles: channel, memory. Its length, or 0 if it does not fit. */
static inline size_t window_open_encode(unsigned char *out, size_t room, uint8_t kind, uint16_t width, uint16_t height, const void *title, size_t title_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u16(out, room, &at, width))
        return 0;
    if (!taaj_put_u16(out, room, &at, height))
        return 0;
    if (!taaj_put_bytes(out, room, &at, title, title_length))
        return 0;
    return at;
}

/* Program to server, on "windows": kind 2 (NOTIFY), a notification of 1 to NOTICE_MAX bytes of UTF-8. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_notify_encode(unsigned char *out, size_t room, uint8_t kind, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* Log-in to server, on "windows.sessions" - the display's session door, which only the log-in is given (K279, chooser-session-2; its own door since k279-door-1): kind 3 (SESSION), nothing after it, and exactly three handles: the session's door (a channel's receiving end; its programs' "windows"), its own file chooser's requests (a channel's sending end), its hold (one end of a channel; the log-in keeps the other and closes it when the session ends). On the machine's "windows" (refused, 5), on a session's door (refused, 1), or with other handles, all three are closed and nothing is registered. Answered on the hold: SessionRegistered or SessionRefused. A window opened through a session's door has its choices passed to that session's chooser only. Handles: channel, channel, channel. Its length, or 0 if it does not fit. */
static inline size_t window_session_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Log-in to server, on a session's hold (K279, k279-restart-1): kind 4 (SESSION_CHOOSER), nothing after it, and exactly one handle: the requests (a channel's sending end) of the session's file chooser, started again after the one before ended. Put in its place: a choice the old one had open is answered Cancelled, and the session's windows choose through the new one. Answered on the hold: SessionRegistered (the session's own number) or SessionRefused (3 the handle is the display's already, 4 the session is not live). Anything else on the hold is dropped, its handles closed. Handles: channel. Its length, or 0 if it does not fit. */
static inline size_t window_session_chooser_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Program to server, on "windows" or any door a window may be opened through (desktop-basics-1): kind 7 (DESK_PICTURE), the desktop's picture without a window - `wallpaper`'s - of width x height pixels (both 1 to SIZE_MAX, or both 0 for none: the drawn wallpaper again), laid as `fit` says (0 fill, 1 fit, 2 centre), in XRGB8888. Exactly one handle: a sealed memory object of at least width x height x 4 bytes (one not sealed, or that cannot be sealed, is refused, as Wallpaper's is). Not answered; refused: the handle closed, and why logged. Handles: memory. Its length, or 0 if it does not fit. */
static inline size_t window_desk_picture_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t width, uint32_t height, uint8_t fit)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, width))
        return 0;
    if (!taaj_put_u32(out, room, &at, height))
        return 0;
    if (!taaj_put_u8(out, room, &at, fit))
        return 0;
    return at;
}

/* Init's shell to server, on "windows.sessions" (K125, k125-lock-1): kind 5 (PROGRAM), a program's own door - `permits` a bit each: 1 if its windows may cover the screen when it asks (its manifest's `fullscreen`), 2 if they may ask the desk to open a file or folder (OpenPath; its manifest's `opens`, files-launch-1), 4 if it is a publisher's app, a third party's, whose windows may not be the input method (InputMethod; publishers-1) - a display before that bit refuses the door; no other bit - and exactly one handle: the receiving end of a channel whose sending end the shell gives the program as its "windows". Windows opened through it count against one program's limit (the setting desktop.window-limit). Not answered: refused (other bytes, other handles, the display's table of doors full), the handle is closed. Handles: channel. Its length, or 0 if it does not fit. */
static inline size_t window_program_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t permits)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, permits))
        return 0;
    return at;
}

/* Log-in to server, on "windows.sessions" (K125, k125-lock-1): kind 6 (CHECKER), nothing after it, and exactly one handle: one end of a channel the log-in keeps the other end of for its session's life. The screen lock then opens only with the session's user's password: the display sends CheckAsk on it, the log-in answers CheckRight or CheckWrong. Closed, the session ended. Handles: channel. Its length, or 0 if it does not fit. */
static inline size_t window_checker_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Server to log-in, on the checker: kind 1, is this (1 to 64 bytes) the session's user's password? Wiped by both sides once used. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_check_ask_encode(unsigned char *out, size_t room, uint8_t kind, const void *password, size_t password_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_bytes(out, room, &at, password, password_length))
        return 0;
    return at;
}

/* Server to log-in, on the checker (keyd-lock-1): kind 2, the screen is locked - nothing after it, not answered. The log-in locks the session's user's key ring (keyd's Lock on its copy of the session's ring channel) and opens it again (keyd's Session) with the password that next opens the lock, once it found it right. Sent at each lock, and again by a display started again locked; one for a ring locked already changes nothing. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_check_locked_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Log-in to server, on the checker: kind 1, it is. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_check_right_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Log-in to server, on the checker: kind 2, it is not - and the log-in checks again for that name only after `wait_ms`. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_check_wrong_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t wait_ms)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, wait_ms))
        return 0;
    return at;
}

/* Server to log-in, on a session's hold: kind 1, registered as this session. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_session_registered_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t id)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, id))
        return 0;
    return at;
}

/* Server to log-in, on a session's hold: kind 2, refused - 1 it came through a session's door, 2 SESSIONS_MAX are registered, 3 a handle of it is another session's already, 4 (to SessionChooser) its session is not live, 5 it came on the machine's "windows", not the session door. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_session_refused_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t why)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, why))
        return 0;
    return at;
}

/* Server to program: kind 1 (OPENED), the window's number and the screen's pixel format. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_opened_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t id, uint8_t red_size, uint8_t red_shift, uint8_t green_size, uint8_t green_shift, uint8_t blue_size, uint8_t blue_shift)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, id))
        return 0;
    if (!taaj_put_u8(out, room, &at, red_size))
        return 0;
    if (!taaj_put_u8(out, room, &at, red_shift))
        return 0;
    if (!taaj_put_u8(out, room, &at, green_size))
        return 0;
    if (!taaj_put_u8(out, room, &at, green_shift))
        return 0;
    if (!taaj_put_u8(out, room, &at, blue_size))
        return 0;
    if (!taaj_put_u8(out, room, &at, blue_shift))
        return 0;
    return at;
}

/* Server to program: kind 2 (REFUSED), why, in words for a person. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_refused_encode(unsigned char *out, size_t room, uint8_t kind, const void *why, size_t why_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_bytes(out, room, &at, why, why_length))
        return 0;
    return at;
}

/* Server to program: kind 3 (KEY), the bytes a terminal sends for the keys typed; at least one. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_key_encode(unsigned char *out, size_t room, uint8_t kind, const void *bytes, size_t bytes_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_bytes(out, room, &at, bytes, bytes_length))
        return 0;
    return at;
}

/* Server to program: kind 4 (POINTER), where (x and y are i32, here u32 of the same bits) and the buttons held. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_pointer_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t x, uint32_t y, uint8_t buttons)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u8(out, room, &at, buttons))
        return 0;
    return at;
}

/* Server to program: kind 5 (FOCUS), 1 got the focus, 0 lost it. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_focus_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t focused)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, focused))
        return 0;
    return at;
}

/* Server to program: kind 6 (CLOSE), its close box was clicked. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_close_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Server to program: kind 7 (KEY_CODE), a key code (Linux's), 1 down or 0 up, and the modifiers held (1 SHIFT, 2 CONTROL, 4 ALT, 8 SUPER). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_key_code_encode(unsigned char *out, size_t room, uint8_t kind, uint16_t code, uint8_t down, uint8_t modifiers)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u16(out, room, &at, code))
        return 0;
    if (!taaj_put_u8(out, room, &at, down))
        return 0;
    if (!taaj_put_u8(out, room, &at, modifiers))
        return 0;
    return at;
}

/* Server to program: kind 8 (WHEEL), where (i32s, here u32 of the same bits) and the clicks (an i8, here u8 of the same bits). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_wheel_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t x, uint32_t y, uint8_t clicks)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u8(out, room, &at, clicks))
        return 0;
    return at;
}

/* Server to program: kind 9 (COPY), the user asked to copy. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_copy_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Server to program: kind 10 (PASTE), `length` bytes of text in the read-only memory object. Handles: memory. Its length, or 0 if it does not fit. */
static inline size_t window_paste_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, length))
        return 0;
    return at;
}

/* Server to program: kind 11 (RESIZE), draw at this size and answer Resized. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_resize_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t width, uint32_t height)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, width))
        return 0;
    if (!taaj_put_u32(out, room, &at, height))
        return 0;
    return at;
}

/* Server to program: kind 12 (CUT), as Copy, and the program takes the selection out. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_cut_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Server to program, to the terminal only: kind 13 (LAUNCH), the name of a program to start, or (desktop-basics-1) a path to open or a desktop command, 1 to LAUNCH_MAX (56) bytes - what fits a 64-byte stream message after abi::stream::LAUNCH's 8 bytes. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_launch_encode(unsigned char *out, size_t room, uint8_t kind, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_bytes(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* Server to program: kind 14 (CONTRAST), high contrast 1 on, 0 off. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_contrast_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Server to program: kind 15 (READER), the screen reader 1 on, 0 off (K127). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_reader_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Server to program, to the terminal only: kind 16 (SPEAK), what the screen reader's voice says, 0 to SAY_MAX bytes - none to stop (K127). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_speak_encode(unsigned char *out, size_t room, uint8_t kind, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_bytes(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* Server to program: kind 17 (LIGHT), the light theme 1 on, 0 off (K231) - high contrast, when on, still wins. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_light_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Server to program, to the input method's window only: kind 18, the input method 1 on, 0 off (K234). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_input_method_on_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Server to program, to the terminal only: kind 19 (SPEAK_AFTER), the focused window's own text for the screen reader's voice, 1 to SAY_MAX bytes - said once the display's words (Speak) are said, never cutting them off (K127). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_speak_after_encode(unsigned char *out, size_t room, uint8_t kind, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_bytes(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* Server to program: kind 20 (REDRAW, K204's rest, desktop-19), draw the whole window again and send its damage - a display started again showed it from what it kept. Nothing follows. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_redraw_encode(unsigned char *out, size_t room, uint8_t kind)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    return at;
}

/* Server to program: kind 25 (SUBPIXEL, m8-small-1, K231), draw text 0 in grey, 1 for an LCD's RGB stripes, 2 for BGR (gui::subpixel). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_subpixel_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t way)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, way))
        return 0;
    return at;
}

/* Server to program: kind 30 (ACCENT, look-1), the accent colour - red, green, blue: the colour of a focus ring, a selection, anything the program marks as the system's (toolkit::Role::Accent, Focus, Selection; Theme::accented). Sent to every window when it changes, and to a new one after Opened while it is not the default amber (E8A838); to every kept window, amber too, after the display restarts. High contrast, when on, still wins. A program that does not know it stays amber. (29 is PLACED; provisional.) Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_accent_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t red, uint8_t green, uint8_t blue)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, red))
        return 0;
    if (!taaj_put_u8(out, room, &at, green))
        return 0;
    if (!taaj_put_u8(out, room, &at, blue))
        return 0;
    return at;
}

/* Server to program: kind 31 (REDUCE_MOTION, widgets-1, K231), reduce motion 1 on, 0 off: while on, the program moves nothing by itself (a busy progress bar stands still, striped). Sent as Accent is: to every window when it changes, and to a new one after Opened while it is on; to every kept window after the display restarts. A program that does not know it moves as before. (30 is ACCENT; provisional.) Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_reduce_motion_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Server to program, on a popup's channel: kind 28 (POPUP_DONE, k233-popup-1) - the popup ended: `why` 1 a press outside its chain, 2 its parent changed (closed, moved, resized, put away, lost the focus; the screens changed, a system screen came up), 3 another took its place. It is off the screen already; the server closes its end of the channel next. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_popup_done_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t why)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, why))
        return 0;
    return at;
}

/* Server to program, on a menu's or tool tip's channel: kind 29 (PLACED, k233-popup-1), once after Opened - where it went after flipping and sliding to stay on the screen: its content's top-left (i32s, here u32 of the same bits) in its parent's pixels from the parent's content's top-left. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_placed_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t x, uint32_t y)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    return at;
}

/* Server to program: kind 27 (FULLSCREEN_STATE), K125, k125-lock-1 - `state` 1 the window covers the screen now (a Resize to the screen's size comes too), 0 it no longer does (and a Resize back), 2 its Fullscreen was refused. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_fullscreen_state_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t state)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, state))
        return 0;
    return at;
}

/* Server to program: kind 21 (CHOSEN), the file chooser's answer to Choose (K279) - `status` 0 picked, 1 cancelled, 2 failed, 3 refused - and, when picked, the plain name the user chose and the one file: open only to read for an open, only to write for a save (an empty file beside the one chosen, put in place on Done). No handle when not picked. Handles: file. Its length, or 0 if it does not fit. */
static inline size_t window_chosen_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t status, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* Server to program: kind 22 (SHOWN), the answer to Frame (window-frames-1) - its `serial`; `shown` 1 drawn on the screen; 0 not drawn - the window minimised or the screen off, answered throttled; 2 discarded - drawn over by the window's next frame before it was shown; `time` the monotonic clock's nanoseconds (CLOCK_MONOTONIC) when the frame was flushed, or when it was answered if not shown; `refresh` nanoseconds from one of the display's frames to the next (its tick, 10,000,000). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_shown_encode(unsigned char *out, size_t room, uint8_t kind, uint32_t serial, uint8_t shown, uint64_t time, uint32_t refresh)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, serial))
        return 0;
    if (!taaj_put_u8(out, room, &at, shown))
        return 0;
    if (!taaj_put_u64(out, room, &at, time))
        return 0;
    if (!taaj_put_u32(out, room, &at, refresh))
        return 0;
    return at;
}

/* Server to program, to a window that sent Scaled (desktop-k232-1): kind 23 (SCALE), draw at this scale, 1 to 3 - that of the monitor holding most of the window; sent when it first says Scaled and whenever the scale changes, then a Resize to its size at that scale. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_scale_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t scale)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, scale))
        return 0;
    return at;
}

/* Server to program, to a window that takes drops (desktop-k232-1, K233): kind 24 (DROPPED), a file the user dragged from another window and let go over this one's content - its plain name, never a path, and `writable` 1 if the source let it be written. The one handle is that file only, read-only unless `writable`. Handles: file. Its length, or 0 if it does not fit. */
static inline size_t window_dropped_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t writable, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, writable))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* Server to program: kind 26 (BUFFERED; after 22-24 and TheJat-WSL's 25), the answer to Buffer (k229-compose-1) - and said again when the GPU's pixels stop being shown - `status` 0 the window is composed from the GPU resource; 1 the window's memory is shown: the display composes no GPU resources (no 3D device, or another screen), or Buffer came with share 0; 2 refused - not a share, not its proof, or bound to another window; 3 gone - the resource destroyed, or the GPU's driver started again: the window's memory is shown again. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t window_buffered_encode(unsigned char *out, size_t room, uint8_t kind, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

#endif
