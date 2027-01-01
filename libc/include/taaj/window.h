/* taaj/window.h - windows for C programs (K235's step 2, c-window-1):
 * taaj::window's C names, in libc. A window is pixels this program
 * draws in (memory it maps; the display maps the same, read-only) and
 * a channel of events. Nothing drawn shows until taaj_window_damage
 * names the part that changed.
 *
 * Errors: NULL or -1, with errno - EAGAIN (the display did not answer in
 * time), ENOENT (no display: this program was not given "windows"),
 * EACCES (the display said no - taaj_window_refused has its words),
 * EINVAL (a side of 0 or over TAAJ_WINDOW_SIZE_MAX, or a NULL window),
 * ENOMEM, EPIPE (the display has gone, and the window with it), EIO
 * (another system call failed on the way). A NULL window to a call
 * that returns nothing does nothing.
 *
 * One thread at a time per window: the calls take no lock, as Rust's
 * Window takes &mut self. A program that damages from a second thread
 * while another takes events holds its own lock around both - and so for
 * taaj_window_present, taaj_window_until_frame and
 * taaj_window_frame_stats (and _reset) beside taaj_window_event, which
 * counts each frame's answer in the same pacing state
 * (window-frames-2). The clipboard's calls are the same: answer a COPY,
 * or read a PASTE, from the thread that took the event, or under that
 * lock.
 *
 * Reviewed by MaK-WSL (mailbox 272/364) before it was written. */
#ifndef _TAAJ_WINDOW_H
#define _TAAJ_WINDOW_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TAAJ_WINDOW_SIZE_MAX 2048 /* gui::protocol::SIZE_MAX, each side */
#define TAAJ_WINDOW_TITLE_MAX 32  /* gui::protocol::TITLE_MAX, bytes */
#define TAAJ_WINDOW_KEY_MAX 32    /* the most bytes one KEY event carries here */
#define TAAJ_WINDOW_CLIPBOARD_MAX 65536 /* gui::protocol::CLIPBOARD_MAX, bytes of text */

typedef struct taaj_window taaj_window;

/* How a pixel is laid out in its 32 bits: the screen's own format, so
 * the display copies pixels as they are. A colour is
 * (r >> (8 - red_size)) << red_shift | ... for 8-bit r, g, b. */
struct taaj_window_format {
    uint8_t red_size, red_shift, green_size, green_shift, blue_size, blue_shift;
};

/* Opens a window `width` x `height` titled `title` - UTF-8, cut at a
 * character's edge to TAAJ_WINDOW_TITLE_MAX bytes - waiting up to three
 * seconds (OPEN_WAIT) for the display. Its pixels are blank (0) until
 * drawn. */
taaj_window *taaj_window_open(const char *title, uint32_t width, uint32_t height);

/* Closes it (the window goes) and frees it. NULL does nothing. */
void taaj_window_close(taaj_window *window);

/* The display's words for this process's last EACCES from
 * taaj_window_open (at most 64 bytes), or "" - copied into `out`, cut to
 * fit and ended with a 0. */
void taaj_window_refused(char *out, size_t size);

/* The pixels: width x height of them, row after row, `*stride` pixels
 * from one row's start to the next (stride >= width). Valid until the
 * next taaj_window_resize or taaj_window_close. Any of the out pointers
 * may be NULL. */
uint32_t *taaj_window_pixels(taaj_window *window, uint32_t *width, uint32_t *height, size_t *stride);

void taaj_window_format(const taaj_window *window, struct taaj_window_format *format);

/* Shows the part changed - clipped to the window; one of 0 width or
 * height does nothing. Never blocks: if the display's queue is full the
 * damage is dropped, and the next one (or the display's own redraw)
 * shows it. */
void taaj_window_damage(taaj_window *window, int32_t x, int32_t y, uint32_t width, uint32_t height);

/* New pixels `width` x `height`, blank, to draw on - the answer to a
 * TAAJ_WINDOW_RESIZE event (its size, or near it as suits the program),
 * once per event: the display takes new pixels only when it asked, so
 * any other call is EINVAL. The display shows the old ones until the
 * next damage. 0 or -1 (EINVAL, ENOMEM), and the old pixels stay on
 * failure (the event may still be answered). */
int taaj_window_resize(taaj_window *window, uint32_t width, uint32_t height);

/* A frame drawn (window-frames-1): the part changed damaged, as
 * taaj_window_damage, and the display asked to say when it is on the
 * screen. Draw the next frame when taaj_window_until_frame says 0: the
 * display composes at most once a tick, so a frame drawn sooner would be
 * drawn over before it was seen. Never blocks. */
void taaj_window_present(taaj_window *window, int32_t x, int32_t y, uint32_t width, uint32_t height);

/* The window's pixels are a GPU resource the program draws into with
 * virgl (k229-compose-1): `share` and `proof` as taaj_gpu3d_share gave
 * them (the proof leaves this process either way). The display then
 * composes the window on the host's GPU from that resource - the
 * picture never comes back to the guest - once it answers with a
 * TAAJ_WINDOW_BUFFERED event whose u.on is TAAJ_WINDOW_ON_GPU; until
 * then, and if it says otherwise, it shows the window's memory. 0 and
 * 0: the memory again. Present frames as ever: the display's
 * TAAJ_WINDOW_SHOWN then comes once the host's GPU has drawn them. 0,
 * or -1 (EPIPE: the display has gone; EINVAL). */
int taaj_window_buffer(taaj_window *window, uint32_t share, uint64_t proof);

/* Milliseconds to wait for events (taaj_window_wait) before drawing the
 * next frame - 0: draw now; -1 and EINVAL for a NULL window. Until the display says the last frame is
 * shown (a TAAJ_WINDOW_SHOWN event, read by taaj_window_event - which
 * the library counts first), at most 1.2 s; then until the time to start
 * so that the next is presented just before the display's next
 * composition (the frame's drawing time is measured from its presents:
 * gui::frames::Pacer). A display that does not answer - an older one -
 * paces it by its tick (10 ms) instead. A minimised window is answered
 * once a second. */
int taaj_window_until_frame(const taaj_window *window);

/* What the display said of the frames presented. */
struct taaj_window_frame_stats {
    uint64_t shown, throttled, discarded;
    /* From each shown frame's present to its flush: how many were
     * measured (the mean is latency_total_ns / measured), the sum and the
     * longest. */
    uint64_t measured, latency_total_ns, latency_max_ns;
};
void taaj_window_frame_stats(const taaj_window *window, struct taaj_window_frame_stats *stats);
/* Started again from 0: to time a stretch of frames, its longest its own. */
void taaj_window_frame_stats_reset(taaj_window *window);

/* 1: paced by the tick even when the display answers, as before
 * window-frames-1 (to measure one against the other); 0: by the answers. */
void taaj_window_pace_by_tick(taaj_window *window, int on);

/* Cut as taaj_window_open's title is. */
void taaj_window_set_title(taaj_window *window, const char *title);
/* Every move of the pointer over the window (1), as a POINTER event with
 * buttons 0 when none is held - or only those from a press to its
 * release (0), as a window starts (widgets-1: libtaajui's tooltips). The
 * moves come at most one a frame. */
void taaj_window_motion(taaj_window *window, int on);

/* What the display says (gui::protocol::Event). Kinds not listed - the
 * terminal's own - come as TAAJ_WINDOW_OTHER, to be skipped: a later
 * display may say more than this library knows. */
enum taaj_window_kind {
    TAAJ_WINDOW_OTHER = 0,
    TAAJ_WINDOW_KEY,      /* u.key.bytes, u.key.length: what a terminal sends ("a", "\r", "\x1b[A") */
    TAAJ_WINDOW_KEYCODE,  /* u.keycode: Linux key code, down or up, modifiers (TAAJ_WINDOW_SHIFT...) */
    TAAJ_WINDOW_POINTER,  /* u.pointer: x, y from the window's top-left; buttons 1 left, 2 right, 4 middle */
    TAAJ_WINDOW_WHEEL,    /* u.wheel: x, y, clicks (positive: away from the user) */
    TAAJ_WINDOW_FOCUS,    /* u.on: got (1) or lost (0) the focus */
    TAAJ_WINDOW_CLOSE,    /* the close box: the program decides whether to close */
    TAAJ_WINDOW_RESIZE,   /* u.resize: the size dragged to - answer with taaj_window_resize, then damage */
    TAAJ_WINDOW_REDRAW,   /* draw everything again and damage it (the display started again) */
    TAAJ_WINDOW_CONTRAST, /* u.on: high contrast */
    TAAJ_WINDOW_LIGHT,    /* u.on: the light theme */
    TAAJ_WINDOW_READER,   /* u.on: the screen reader */
    TAAJ_WINDOW_SHOWN,    /* u.shown: a frame's answer (taaj_window_present) - already counted by the
                           * library's pacing; for a program that measures its own frames */
    /* The clipboard (K120, clipboard-libc-1) - see "Copy and paste" below. */
    TAAJ_WINDOW_COPY,     /* the user pressed Ctrl+Shift+C: answer with taaj_window_clipboard_offer,
                           * or not at all if nothing is selected */
    TAAJ_WINDOW_CUT,      /* Ctrl+Shift+X: as COPY, and the program takes what it offered out of its text */
    TAAJ_WINDOW_PASTE,    /* u.paste.length: Ctrl+Shift+V (or text dropped on the window) - read it
                           * with taaj_window_clipboard_read */
    /* 13-15 are the clipboard's (clipboard-libc-1: COPY, CUT, PASTE); k229-blend-1
     * moved BUFFERED from 13, where it clashed with them. */
    TAAJ_WINDOW_BUFFERED = 16, /* u.on: taaj_window_buffer's answer, or the GPU's pixels gone (TAAJ_WINDOW_ON_GPU...) */
    /* The file chooser (K279; k275-chooser-1) - see "Files the user picks" below:
     * the display's window event 21 (gui::protocol's Chosen), as this kind. */
    TAAJ_WINDOW_CHOSEN = 17, /* u.chosen: the answer to taaj_window_choose - status (TAAJ_WINDOW_PICKED...)
                           * and the picked name's length; take the file with taaj_window_chosen_fd */
    /* Popups (K233, k233-popup-1) - see "Popups and dialogs" below. 18 and 19:
     * 17 is TAAJ_WINDOW_CHOSEN, the file chooser's (k275-chooser-1), which
     * reached the combined branch first (stack-night-3). */
    TAAJ_WINDOW_POPUP_DONE = 18, /* u.on: why the popup ended (TAAJ_POPUP_OUTSIDE...): off the screen
                                  * already - close it with taaj_window_close */
    TAAJ_WINDOW_PLACED = 19,     /* u.pointer.x, y: where a menu or tool tip went, in its parent's
                                  * pixels from the parent's top-left (after flipping and sliding) */
    /* The accent colour (look-1): draw focus rings, selections and the
     * system's marks in it - taaj_ui's theme already does. */
    TAAJ_WINDOW_ACCENT = 20,     /* u.rgb: 0xRRGGBB; high contrast, when on, still wins */
    /* Reduce motion (widgets-1): while u.on, move nothing by itself - a
     * busy bar stands still; taaj_ui's progress bars already do. */
    TAAJ_WINDOW_REDUCE_MOTION = 21, /* u.on: 1 on, 0 off */
};

/* u.chosen.status (gui::chooser::Status). */
#define TAAJ_WINDOW_PICKED 0    /* the user picked: the file waits for taaj_window_chosen_fd */
#define TAAJ_WINDOW_CANCELLED 1 /* the user closed the chooser or pressed Escape */
#define TAAJ_WINDOW_FAILED 2    /* the file could not be opened (or the chooser ended) */
#define TAAJ_WINDOW_REFUSED 3   /* the display said no: no chooser, or one open for this window */

/* u.on of TAAJ_WINDOW_BUFFERED (k229-compose-1). */
#define TAAJ_WINDOW_ON_GPU 0      /* composed from the GPU resource */
#define TAAJ_WINDOW_IN_MEMORY 1   /* the window's memory shown: no GPU composition here, or asked */
#define TAAJ_WINDOW_GPU_REFUSED 2 /* not a share, not its proof, or another window's */
#define TAAJ_WINDOW_GPU_GONE 3    /* the resource destroyed, or the GPU's driver started again */

/* u.shown.outcome (gui::frames::Outcome) - FRAME_ in their names, so they
 * are not read as event kinds (window-frames-2). */
#define TAAJ_WINDOW_FRAME_THROTTLED 0 /* not drawn: the window minimised or the screen off (answered a second later) */
#define TAAJ_WINDOW_FRAME_ON_SCREEN 1 /* drawn on the screen and flushed */
#define TAAJ_WINDOW_FRAME_DISCARDED 2 /* drawn over by the window's next frame before it was shown */

/* Popups and dialogs (K233, k233-popup-1, docs/design/k233-popups.md):
 * windows that belong to another. A MENU takes the keys and the pointer
 * while open - a press outside its chain of menus ends it; a TOOLTIP
 * takes nothing - any press ends it; both have no frame, go beside an
 * anchor in their parent (cut to its content) on `edge`, flipped and slid
 * to stay on the screen, and may be opened only while the parent (or the
 * window under its menus) has the focus - at most 8 menus deep, one tool
 * tip. A DIALOG is a framed window, centred on its parent and kept above
 * it (edge and anchor 0). All end with their parent. The anchor and the
 * size are in the parent's pixels (a menu or tool tip draws at its
 * scale); a dialog's size is in the desktop's, as taaj_window_open's.
 * NULL and errno as taaj_window_open: EINVAL out of range, EACCES
 * refused (taaj_window_refused says why), ENOMEM, EIO. */
#define TAAJ_POPUP_MENU 1
#define TAAJ_POPUP_TOOLTIP 2
#define TAAJ_POPUP_DIALOG 3
#define TAAJ_POPUP_BELOW 0 /* below the anchor, or above if it fits only there */
#define TAAJ_POPUP_RIGHT 1 /* right of it, or left (a submenu) */
taaj_window *taaj_window_popup(taaj_window *parent, int kind, int edge, int32_t x, int32_t y,
                               uint32_t anchor_width, uint32_t anchor_height,
                               uint32_t width, uint32_t height, const char *title);

/* u.on of TAAJ_WINDOW_POPUP_DONE (gui::popup). */
#define TAAJ_POPUP_OUTSIDE 1  /* a press outside its chain (a tool tip: any press) */
#define TAAJ_POPUP_PARENT 2   /* its parent closed, moved, resized, was put away or lost the focus */
#define TAAJ_POPUP_REPLACED 3 /* another took its place (a submenu of a menu below it, a new tool tip) */

#define TAAJ_WINDOW_SHIFT 1   /* gui::protocol's modifier bits */
#define TAAJ_WINDOW_CONTROL 2
#define TAAJ_WINDOW_ALT 4

struct taaj_window_event {
    enum taaj_window_kind kind;
    union { /* named, for C89 and C99 callers too */
        struct { uint8_t bytes[TAAJ_WINDOW_KEY_MAX]; uint32_t length; } key;
        struct { uint16_t code; uint8_t down, modifiers; } keycode;
        struct { int32_t x, y; uint8_t buttons; } pointer;
        struct { int32_t x, y; int8_t clicks; } wheel;
        struct { uint32_t width, height; } resize;
        int on;
        /* serial: the frame's (taaj_window_present numbers them from 1);
         * refresh_ns: from one of the display's frames to the next;
         * time_low/high: the monotonic clock's nanoseconds when it was
         * flushed to the screen (or answered, if not shown) - halves, so
         * the event keeps its layout: TAAJ_WINDOW_SHOWN_NS(e) joins them. */
        struct { uint32_t serial, refresh_ns, time_low, time_high; uint8_t outcome; } shown;
        /* length: the bytes of text pasted, 0 to TAAJ_WINDOW_CLIPBOARD_MAX. */
        struct { uint32_t length; } paste;
        /* status: TAAJ_WINDOW_PICKED...; length: the bytes of the picked
         * file's name, 1 to TAAJ_WINDOW_CHOOSER_NAME_MAX (0 when not picked). */
        struct { uint32_t status, length; } chosen;
        /* TAAJ_WINDOW_ACCENT's colour, 0xRRGGBB. */
        uint32_t rgb;
    } u;
};

/* A macro: `e` is evaluated twice - pass a plain pointer, not a call or
 * anything with a side effect (`TAAJ_WINDOW_SHOWN_NS(next++)` would
 * read two events' halves). */
#define TAAJ_WINDOW_SHOWN_NS(e) ((uint64_t)(e)->u.shown.time_high << 32 | (e)->u.shown.time_low)

/* Waits up to `timeout_ms` for an event - to the millisecond, on the
 * monotonic clock as poll() waits, and again after a signal's handler
 * for what is left - unless one comes first (negative: no limit; 0:
 * only looks). 1 when a message is waiting, 0 at the time limit, -1
 * (EPIPE: the display has gone - or 1, and the next taaj_window_event
 * says so). A message this library cannot read at all, which a newer
 * display may send, is a TAAJ_WINDOW_OTHER event (qt-1; before, it was
 * skipped and taaj_window_event waited for the next it could read,
 * mailbox 371): after a 1, taaj_window_event never waits. */
int taaj_window_wait(taaj_window *window, int timeout_ms);

/* A descriptor for poll() and select(), for a program with its own
 * event loop (Qt's, ports/qt; qt-1): POLLIN when the display has sent
 * this window something - an event, or its end (the next
 * taaj_window_event says EPIPE). The same descriptor each call, until
 * the program closes it; taaj_window_close closes it too, and any copy
 * dup made of it. Close-on-exec,
 * never handed to a child. It is never read or written (EBADF): when it
 * is ready, take events while taaj_window_wait(window, 0) says 1 - a
 * long KEY event's later pieces are already here, and the descriptor
 * does not count them. -1 with EINVAL (NULL) or EMFILE. */
int taaj_window_fd(taaj_window *window);

/* Takes the next event, waiting for it. 0, or -1 (EPIPE). A KEY event
 * longer than TAAJ_WINDOW_KEY_MAX comes as several, each ending at a
 * character's edge. Every byte of `u` is set, 0 where the kind does not
 * use it. */
int taaj_window_event(taaj_window *window, struct taaj_window_event *event);

/* Copy and paste (K120; clipboard-libc-1, for libtaajui): the display
 * holds the clipboard, and text moves only on the user's keys. A
 * program can neither fill it nor read it on its own: it is asked
 * (TAAJ_WINDOW_COPY, TAAJ_WINDOW_CUT) for what is selected, and handed
 * (TAAJ_WINDOW_PASTE) what was copied. The text travels in memory of
 * its own, never in messages, so it may be as long as
 * TAAJ_WINDOW_CLIPBOARD_MAX. It is bytes - UTF-8 text by agreement,
 * not checked: the display has one kind, plain text. */

/* The one kind of what is offered; NULL and "text/plain" mean it too. */
#define TAAJ_WINDOW_TEXT "text/plain;charset=utf-8"

/* Answers the last TAAJ_WINDOW_COPY or TAAJ_WINDOW_CUT: `data`, `size`
 * bytes of `kind` (NULL, "text/plain" or TAAJ_WINDOW_TEXT), is what is
 * selected - 0 bytes is an empty selection, which pastes as empty. Over
 * TAAJ_WINDOW_CLIPBOARD_MAX it is cut to fit, at a character's edge.
 * Once per event: the display keeps only an answer to the copy it just
 * asked for. The bytes offered (0 to TAAJ_WINDOW_CLIPBOARD_MAX), or -1:
 * EINVAL (no COPY or CUT taken since the last answer - nothing asked;
 * another kind; `data` NULL with `size` over 0; a NULL window), ENOMEM,
 * EPIPE, EIO. The data is copied: the caller may free it at once. */
int taaj_window_clipboard_offer(taaj_window *window, const char *kind, const void *data, size_t size);

/* The text of the last TAAJ_WINDOW_PASTE, into `out`: its first
 * min(u.paste.length, size) bytes - no 0 added. Once: the memory it
 * came in is freed (as it is by the next paste, or the window's close).
 * The bytes copied, or -1: ENOENT (no paste taken, or read already),
 * EINVAL (`out` NULL with `size` over 0, a NULL window). A paste that
 * cannot be read gives 0 bytes, as Rust's Window::pasted does. */
int taaj_window_clipboard_read(taaj_window *window, void *out, size_t size);

/* Files the user picks (K279's powerbox; k275-chooser-1): the program
 * asks, the file chooser's own window opens, and the user picks a file
 * there - the program is given that one file, open, and nothing else: no
 * path, no folder, no file service. So it needs no "files" in its
 * manifest, only "windows". The chooser's protocol as the Rust programs
 * use it (taaj::window's choose, chosen and done), nothing new.
 *
 * One choice at a time per window: asked with taaj_window_choose, it is
 * answered by one TAAJ_WINDOW_CHOSEN; a save that was picked stays open
 * until taaj_window_chosen_done says the file is written, or given up. */

#define TAAJ_WINDOW_CHOOSER_TITLE_MAX 48 /* gui::chooser::TITLE_MAX, bytes */
#define TAAJ_WINDOW_CHOOSER_NAME_MAX 64  /* gui::chooser::NAME_MAX, bytes */

/* Asks the user for a file: to open (`save` 0) or to save (1). `title`
 * is the chooser window's (NULL is none; UTF-8, cut at a character's
 * edge to TAAJ_WINDOW_CHOOSER_TITLE_MAX bytes). `name`, for a save, is
 * the name suggested: a plain name - 1 to TAAJ_WINDOW_CHOOSER_NAME_MAX
 * bytes, no '/', no control character, not "." or "..", not ending in
 * ".saving" - never a path: where it goes is the user's choice; for an
 * open, NULL or "". Where the chooser starts is its own choice too. 0
 * (the answer comes as TAAJ_WINDOW_CHOSEN), or -1: EBUSY (a choice of
 * this window is open: not answered yet, or a picked save not done),
 * EINVAL (a name for an open, none or not a plain one for a save, a
 * title or name that is not UTF-8, a NULL window), EPIPE (the display
 * has gone). */
int taaj_window_choose(taaj_window *window, int save, const char *title, const char *name);

/* The file the last TAAJ_WINDOW_CHOSEN picked, as a file descriptor of
 * this program's - open to read (O_RDONLY) for an open, to write
 * (O_WRONLY, at its start, empty) for a save - for read, write, lseek,
 * fstat, fdopen and close, as any other; the caller closes it. Only for
 * what it was picked for, and not by this library's say alone: the file
 * service gives a save's file to write only, so its bytes cannot be read
 * through it by any request (read and pread here are EBADF; the
 * service's own refuses READ, MAP and the rest, even after the save is
 * kept and the file has its chosen name), and an open's to read only
 * (write is EBADF; the service refuses every change). Its size and
 * times may be asked (fstat); its attributes may be set (fsetxattr
 * without XATTR_CREATE or XATTR_REPLACE) but not read or listed
 * (fgetxattr, flistxattr: EPERM). Close-on-exec (FD_CLOEXEC): a program this one starts is
 * not given it unless fcntl says so. Not a path either: fchdir and
 * fdopendir on it are ENOTDIR. Once: a second call has nothing to give.
 * Its name (a plain name, never a path) into `name`, snprintf's way
 * (NULL and 0: not wanted). The descriptor, or -1: ENOENT (no file
 * waiting: nothing picked, or taken already), EMFILE (no descriptor
 * free, now or when it was to be given - the file is kept: close one
 * and ask again), EINVAL (`name` NULL with `size` over 0, a NULL
 * window), EIO (the file service did not answer for it - for a save,
 * the choice is still open: say taaj_window_chosen_done(window, 0)). A
 * file not taken is closed by taaj_window_chosen_done (a save's, which
 * is then given up whatever `kept` says), by the next TAAJ_WINDOW_CHOSEN,
 * whatever it says, or by the window's close. */
int taaj_window_chosen_fd(taaj_window *window, char *name, size_t size);

/* A picked save is written (`kept` 1: the chooser puts the file in place
 * of the one chosen, at once and whole) or given up (0: the file chosen
 * is left as it was). Close the descriptor, or flush what was written to
 * it, first. A window closed (or a program ended) before it says so
 * gives the save up. 0, or -1: EINVAL (no picked save open: an open's
 * file, a save not picked, or said already; a NULL window; or `kept` 1
 * for a save whose file was never taken by taaj_window_chosen_fd - the
 * save is given up then, the file chosen left as it was, for nothing
 * was written to keep). The display
 * having gone is not an error here: the save is given up with it. */
int taaj_window_chosen_done(taaj_window *window, int kept);

#ifdef __cplusplus
}
#endif

#endif
