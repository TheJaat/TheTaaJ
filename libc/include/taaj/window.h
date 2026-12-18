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
 * while another takes events holds its own lock around both.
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

/* Cut as taaj_window_open's title is. */
void taaj_window_set_title(taaj_window *window, const char *title);

/* What the display says (gui::protocol::Event). Kinds not listed - copy,
 * paste, the chooser's, the terminal's own - come as TAAJ_WINDOW_OTHER,
 * to be skipped: a later display may say more than this library knows. */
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
};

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
    } u;
};

/* Waits up to `timeout_ms` for an event - to the millisecond, on the
 * monotonic clock as poll() waits, and again after a signal's handler
 * for what is left - unless one comes first (negative: no limit; 0:
 * only looks). 1 when a message is waiting, 0 at the time limit, -1
 * (EPIPE: the display has gone - or 1, and the next taaj_window_event
 * says so). A message this library cannot read at all, which a newer
 * display may send, is skipped: after a 1, taaj_window_event may still
 * wait for the next it can (MaK-WSL, mailbox 371). */
int taaj_window_wait(taaj_window *window, int timeout_ms);

/* Takes the next event, waiting for it. 0, or -1 (EPIPE). A KEY event
 * longer than TAAJ_WINDOW_KEY_MAX comes as several, each ending at a
 * character's edge. Every byte of `u` is set, 0 where the kind does not
 * use it. */
int taaj_window_event(taaj_window *window, struct taaj_window_event *event);

#ifdef __cplusplus
}
#endif

#endif
