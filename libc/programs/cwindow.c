/* cwindow - a window from C (TheTaaJ c-window-1, K235's step 2), through
   taaj/window.h: the calls' errors; a window opened with a title that a
   4-byte character crosses at byte 32 (cut before it); drawn in the
   display's format and damaged; a timed wait; keys taken; resized to new,
   blank pixels when the display asks (and refused when it has not) and
   drawn again; closed. And (qt-1) taaj_window_fd: poll() says when an
   event is there, before g; the descriptor closed with the window. For cwindow-test.sh, which presses g, resizes
   the window by keys (Alt+F8) and presses p, checking the screen:
     440x240: magenta 200x100 at (10, 10), green 200x100 at (220, 10),
              the rest white;
     resized: all blue, at the size the display asked for.
   Then (k233-popup-1, K233) popups: p opens a tool tip (yellow 80x24),
   a menu (cyan 120x80) and its submenu (orange 100x60) - the screen
   taken; k goes to the submenu; a click on the menu's item chooses it
   with the mouse (the menu closed, its submenu and the tool tip ended by
   the display); m opens the menu again, Down and Enter choose with the
   keys; m again, and a click outside ends it; d opens a dialog centred
   on the window, and a menu of the dialog; q closes the window - the
   dialog and its menu end with it.
   Each step says so ("[cwindow] ..."); the last line counts the checks. */

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <taaj/window.h>
#include <time.h>
#include <unistd.h>

_Static_assert(sizeof(struct taaj_window_event) == 40, "the event as libc's window.rs lays it out");
_Static_assert(offsetof(struct taaj_window_event, u) == 4, "the union after the kind");

static int checks, failed;

#define CHECK(ok, what)                                                   \
    do {                                                                  \
        checks++;                                                         \
        if (!(ok)) {                                                      \
            failed++;                                                     \
            printf("[cwindow] FAILED: %s (errno %d)\n", what, errno);     \
        }                                                                 \
    } while (0)

static taaj_window *window;
static struct taaj_window_format format;
/* 1: the two blocks; 2: resized, blue. What a REDRAW draws again. */
static int phase;
static int resizes;

static uint32_t colour(unsigned r, unsigned g, unsigned b) {
    return (uint32_t)(r >> (8 - format.red_size)) << format.red_shift |
           (uint32_t)(g >> (8 - format.green_size)) << format.green_shift |
           (uint32_t)(b >> (8 - format.blue_size)) << format.blue_shift;
}

static void fill(uint32_t x, uint32_t y, uint32_t w, uint32_t h, uint32_t pixel) {
    uint32_t width, height;
    size_t stride;
    uint32_t *pixels = taaj_window_pixels(window, &width, &height, &stride);
    for (uint32_t row = y; row < y + h && row < height; row++)
        for (uint32_t column = x; column < x + w && column < width; column++)
            pixels[row * stride + column] = pixel;
}

static void draw(void) {
    if (phase == 1) {
        fill(0, 0, 440, 240, colour(255, 255, 255));
        fill(10, 10, 200, 100, colour(255, 0, 255));
        fill(220, 10, 200, 100, colour(0, 255, 0));
    } else {
        fill(0, 0, TAAJ_WINDOW_SIZE_MAX, TAAJ_WINDOW_SIZE_MAX, colour(0, 0, 255));
    }
    /* Far wider than the window, from outside it: clipped to it. */
    taaj_window_damage(window, -50, -50, 10000, 10000);
}

static long long now_ns(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}

/* The display asked for `width` x `height`: new pixels, blank, drawn
   blue. */
static void resize(uint32_t width, uint32_t height) {
    uint32_t w, h;
    size_t stride;
    errno = 0;
    CHECK(taaj_window_resize(window, 0, height) == -1 && errno == EINVAL, "a resize to a side of 0 is refused");
    CHECK(taaj_window_resize(window, width, height) == 0, "resized as the display asked");
    uint32_t *pixels = taaj_window_pixels(window, &w, &h, &stride);
    CHECK(pixels != NULL && w == width && h == height && stride >= w, "the new pixels are the size asked for");
    if (pixels != NULL && w > 0 && h > 0)
        CHECK(pixels[0] == 0 && pixels[(h - 1) * stride + w - 1] == 0, "the new pixels are blank");
    errno = 0;
    CHECK(taaj_window_resize(window, width, height) == -1 && errno == EINVAL, "one answer per resize asked");
    phase = 2;
    resizes++;
    draw();
    taaj_window_set_title(window, "cwindow resized");
    printf("[cwindow] resized %ux%u\n", width, height);
}

/* One event, said; a REDRAW draws again, a RESIZE is answered. */
static void said(const struct taaj_window_event *e) {
    switch (e->kind) {
    case TAAJ_WINDOW_KEY:
        printf("[cwindow] key %.*s (%u bytes)\n", (int)e->u.key.length, (const char *)e->u.key.bytes, e->u.key.length);
        break;
    case TAAJ_WINDOW_KEYCODE:
        printf("[cwindow] key code %u %s\n", e->u.keycode.code, e->u.keycode.down ? "down" : "up");
        break;
    case TAAJ_WINDOW_FOCUS:
        printf("[cwindow] focus %d\n", e->u.on);
        break;
    case TAAJ_WINDOW_RESIZE:
        printf("[cwindow] asked for %ux%u\n", e->u.resize.width, e->u.resize.height);
        resize(e->u.resize.width, e->u.resize.height);
        break;
    case TAAJ_WINDOW_REDRAW:
        printf("[cwindow] redraw\n");
        draw();
        break;
    default:
        printf("[cwindow] event %d\n", (int)e->kind);
        break;
    }
}

/* Takes events until a KEY that starts with `want`. 0, or -1 if the
   window has gone. */
static int until_key(char want) {
    struct taaj_window_event e;
    printf("[cwindow] waiting for %c\n", want);
    for (;;) {
        if (taaj_window_event(window, &e) != 0)
            return -1;
        said(&e);
        if (e.kind == TAAJ_WINDOW_KEY && e.u.key.length > 0 && e.u.key.bytes[0] == (uint8_t)want)
            return 0;
    }
}

/* The popups (k233-popup-1): the windows open, by name. */
enum { MAIN, TIP, MENU, SUB, DIALOG, DMENU, WINDOWS };
static const char *const names[WINDOWS] = {"window", "tip", "menu", "sub", "dialog", "dmenu"};
static taaj_window *open_windows[WINDOWS];
static uint8_t menu_buttons;
static int menu_row;
static int quitting;

/* Fills all of popup `which` with one colour and damages it. */
static void paint(int which, unsigned r, unsigned g, unsigned b) {
    uint32_t width, height;
    size_t stride;
    uint32_t *pixels = taaj_window_pixels(open_windows[which], &width, &height, &stride);
    if (pixels == NULL)
        return;
    for (uint32_t row = 0; row < height; row++)
        for (uint32_t column = 0; column < width; column++)
            pixels[row * stride + column] = colour(r, g, b);
    taaj_window_damage(open_windows[which], 0, 0, width, height);
}

/* Opens popup `which` of window `parent`; says it, and where it went
   (its PLACED, the first event a menu or tool tip is sent). */
static void open_popup(int which, int parent, int kind, int edge, int32_t x, int32_t y, uint32_t aw, uint32_t ah,
                       uint32_t width, uint32_t height, unsigned r, unsigned g, unsigned b) {
    open_windows[which] = taaj_window_popup(open_windows[parent], kind, edge, x, y, aw, ah, width, height, names[which]);
    if (open_windows[which] == NULL) {
        char why[65];
        taaj_window_refused(why, sizeof why);
        printf("[cwindow] FAILED: no %s (errno %d, \"%s\")\n", names[which], errno, why);
        failed++;
        return;
    }
    printf("[cwindow] %s open\n", names[which]);
    paint(which, r, g, b);
    if (kind == TAAJ_POPUP_DIALOG)
        return;
    struct taaj_window_event e;
    int placed = taaj_window_wait(open_windows[which], 3000) == 1 && taaj_window_event(open_windows[which], &e) == 0 &&
                 e.kind == TAAJ_WINDOW_PLACED;
    CHECK(placed, "a popup is told where it went first");
    if (placed)
        printf("[cwindow] %s placed at %d,%d\n", names[which], e.u.pointer.x, e.u.pointer.y);
}

static void close_popup(int which) {
    taaj_window_close(open_windows[which]);
    open_windows[which] = NULL;
}

/* One event of window `which`. */
static void popup_event(int which, const struct taaj_window_event *e) {
    const char *name = names[which];
    switch (e->kind) {
    case TAAJ_WINDOW_KEY: {
        const uint8_t *key = e->u.key.bytes;
        uint32_t length = e->u.key.length;
        if (length == 1 && key[0] >= ' ')
            printf("[cwindow] key %c in %s\n", key[0], name);
        else
            printf("[cwindow] key of %u bytes in %s\n", length, name);
        if (which == MENU && length == 3 && memcmp(key, "\x1b[B", 3) == 0) {
            menu_row++;
        } else if (which == MENU && length == 1 && (key[0] == '\r' || key[0] == '\n')) {
            printf("[cwindow] chose item %d with the keys\n", menu_row);
            close_popup(MENU);
        } else if (which == MAIN && length == 1 && key[0] == 'm' && open_windows[MENU] == NULL) {
            menu_row = 0;
            open_popup(MENU, MAIN, TAAJ_POPUP_MENU, TAAJ_POPUP_BELOW, 20, 10, 100, 20, 120, 80, 0, 255, 255);
        } else if (which == MAIN && length == 1 && key[0] == 'd' && open_windows[DIALOG] == NULL) {
            open_popup(DIALOG, MAIN, TAAJ_POPUP_DIALOG, TAAJ_POPUP_BELOW, 0, 0, 0, 0, 200, 100, 0, 128, 0);
            open_popup(DMENU, DIALOG, TAAJ_POPUP_MENU, TAAJ_POPUP_BELOW, 10, 10, 50, 20, 100, 50, 255, 255, 255);
        } else if (length == 1 && key[0] == 'q') {
            close_popup(MAIN);
            quitting = 1;
            printf("[cwindow] closed\n");
        }
        break;
    }
    case TAAJ_WINDOW_POINTER:
        printf("[cwindow] pointer %d,%d buttons %u in %s\n", e->u.pointer.x, e->u.pointer.y, e->u.pointer.buttons, name);
        if (which == MENU) {
            if (menu_buttons != 0 && e->u.pointer.buttons == 0) {
                printf("[cwindow] chose item at %d,%d with the mouse\n", e->u.pointer.x, e->u.pointer.y);
                close_popup(MENU);
            }
            menu_buttons = e->u.pointer.buttons;
        }
        break;
    case TAAJ_WINDOW_POPUP_DONE:
        printf("[cwindow] popup %s done %d\n", name, e->u.on);
        CHECK(e->u.on >= TAAJ_POPUP_OUTSIDE && e->u.on <= TAAJ_POPUP_REPLACED, "a popup's end says why");
        close_popup(which);
        break;
    case TAAJ_WINDOW_PLACED:
        printf("[cwindow] FAILED: %s placed again\n", name);
        failed++;
        break;
    default:
        break;
    }
}

/* Every window's events until the q's work is seen through: the window
   closed, the dialog's channel closed by the display and its menu ended. */
static void popups(void) {
    char why[65];
    errno = 0;
    CHECK(taaj_window_popup(NULL, TAAJ_POPUP_MENU, 0, 0, 0, 1, 1, 10, 10, "x") == NULL && errno == EINVAL, "a NULL parent is refused");
    errno = 0;
    CHECK(taaj_window_popup(window, 4, 0, 0, 0, 1, 1, 10, 10, "x") == NULL && errno == EINVAL, "an unknown kind is refused");
    errno = 0;
    CHECK(taaj_window_popup(window, TAAJ_POPUP_MENU, 2, 0, 0, 1, 1, 10, 10, "x") == NULL && errno == EINVAL, "an unknown edge is refused");
    errno = 0;
    CHECK(taaj_window_popup(window, TAAJ_POPUP_MENU, 0, 0, 0, 1, 1, 0, 10, "x") == NULL && errno == EINVAL, "a side of 0 is refused");
    errno = 0;
    CHECK(taaj_window_popup(window, TAAJ_POPUP_DIALOG, TAAJ_POPUP_RIGHT, 0, 0, 0, 0, 10, 10, "x") == NULL && errno == EINVAL, "a dialog with an edge is refused");
    errno = 0;
    CHECK(taaj_window_popup(window, TAAJ_POPUP_MENU, 0, 5000, 10, 1, 1, 10, 10, "x") == NULL && errno == EACCES, "an anchor outside the window is refused");
    taaj_window_refused(why, sizeof why);
    printf("[cwindow] refused: %s\n", why);
    errno = 0;
    CHECK(taaj_window_popup(window, TAAJ_POPUP_MENU, 0, 10, 10, 1, 1, 2000, 10, "x") == NULL && errno == EACCES, "a popup bigger than the screen is refused");

    errno = 0;
    CHECK(taaj_window_popup(window, TAAJ_POPUP_TOOLTIP, 0, 10, 10, 1, 1, 481, 24, "x") == NULL && errno == EACCES, "a tool tip wider than 480 is refused");
    errno = 0;
    CHECK(taaj_window_popup(window, TAAJ_POPUP_MENU, 0, 10, 10, 1, 1, 600, 100, "x") == NULL && errno == EACCES, "a menu wider than half the screen is refused");

    open_windows[MAIN] = window;
    open_popup(TIP, MAIN, TAAJ_POPUP_TOOLTIP, TAAJ_POPUP_BELOW, 300, 10, 20, 20, 80, 24, 255, 255, 0);
    open_popup(MENU, MAIN, TAAJ_POPUP_MENU, TAAJ_POPUP_BELOW, 20, 10, 100, 20, 120, 80, 0, 255, 255);
    open_popup(SUB, MENU, TAAJ_POPUP_MENU, TAAJ_POPUP_RIGHT, 0, 20, 120, 20, 100, 60, 255, 128, 0);
    printf("[cwindow] popups open\n");
    int dialog_ended = 0, idle = 0;
    while (!(quitting && open_windows[DMENU] == NULL && dialog_ended) && idle < 6000) {
        int any = 0;
        for (int which = 0; which < WINDOWS; which++) {
            struct taaj_window_event e;
            int ready = open_windows[which] == NULL ? 0 : taaj_window_wait(open_windows[which], 0);
            if (ready == 0)
                continue;
            any = 1;
            /* Its channel closed by the display: an error now or at the
               next event. */
            if (ready != 1 || taaj_window_event(open_windows[which], &e) != 0) {
                printf("[cwindow] %s ended (errno %d)\n", names[which], errno);
                if (which == DIALOG)
                    dialog_ended = quitting;
                close_popup(which);
                continue;
            }
            popup_event(which, &e);
        }
        if (!any) {
            struct timespec pause = {0, 10000000};
            nanosleep(&pause, NULL);
            idle += quitting;
        }
    }
    CHECK(dialog_ended, "the dialog ended with its parent");
    CHECK(open_windows[DMENU] == NULL, "the dialog's menu ended with it");
    window = NULL;
}

int main(void) {
    char words[8];
    uint32_t width, height;
    size_t stride;

    /* Errors, before any window. */
    errno = 0;
    CHECK(taaj_window_open("x", 0, 10) == NULL && errno == EINVAL, "a side of 0 is refused");
    errno = 0;
    CHECK(taaj_window_open("x", 10, TAAJ_WINDOW_SIZE_MAX + 1) == NULL && errno == EINVAL, "a side over SIZE_MAX is refused");
    errno = 0;
    CHECK(taaj_window_pixels(NULL, &width, &height, &stride) == NULL && errno == EINVAL, "a NULL window has no pixels");
    errno = 0;
    CHECK(taaj_window_wait(NULL, 0) == -1 && errno == EINVAL, "a NULL window is not waited on");
    errno = 0;
    CHECK(taaj_window_resize(NULL, 10, 10) == -1 && errno == EINVAL, "a NULL window is not resized");
    taaj_window_close(NULL);
    taaj_window_damage(NULL, 0, 0, 1, 1);
    taaj_window_set_title(NULL, "x");
    taaj_window_format(NULL, &format);
    words[0] = 'z';
    taaj_window_refused(words, 0);
    CHECK(words[0] == 'z', "a refusal copied into 0 bytes writes none");
    taaj_window_refused(words, sizeof words);
    CHECK(words[0] == 0, "no refusal yet: \"\"");
    taaj_window_refused(NULL, 8);
    errno = 0;
    CHECK(taaj_window_fd(NULL) == -1 && errno == EINVAL, "a NULL window has no descriptor");

    /* 8 + 23 bytes, then U+1F600 across byte 32: the title is the 31. */
    window = taaj_window_open("cwindow xxxxxxxxxxxxxxxxxxxxxxx\xf0\x9f\x98\x80tail", 440, 240);
    if (window == NULL) {
        char why[65];
        taaj_window_refused(why, sizeof why);
        printf("[cwindow] FAILED: no window (errno %d, \"%s\")\n", errno, why);
        return 1;
    }
    printf("[cwindow] open\n");
    taaj_window_format(window, &format);
    CHECK(format.red_size > 0 && format.red_size <= 8 && format.green_size > 0 && format.green_size <= 8 &&
              format.blue_size > 0 && format.blue_size <= 8,
          "the format's channels are 1 to 8 bits");
    CHECK(taaj_window_pixels(window, &width, &height, &stride) != NULL && width == 440 && height == 240 && stride >= width,
          "the pixels are 440x240");
    phase = 1;
    draw();
    printf("[cwindow] drawn 440x240\n");

    /* What came already (the focus, the display's settings), then a
       wait with nothing to come: the time limit, not before it. */
    struct taaj_window_event e;
    while (taaj_window_wait(window, 0) == 1) {
        if (taaj_window_event(window, &e) != 0)
            break;
        said(&e);
    }
    int waited = -1;
    long long took = 0;
    for (int tries = 0; tries < 5; tries++) {
        long long start = now_ns();
        waited = taaj_window_wait(window, 300);
        took = now_ns() - start;
        if (waited != 1)
            break;
        if (taaj_window_event(window, &e) == 0)
            said(&e);
    }
    printf("[cwindow] waited %lld ms for 300\n", took / 1000000);
    CHECK(waited == 0 && took >= 300000000LL && took < 3000000000LL, "a 300 ms wait ends at 300 ms");

    /* taaj_window_fd (qt-1): a descriptor poll() watches. Nothing waits
       now: not ready. The same one twice; never read; close-on-exec. */
    int fd = taaj_window_fd(window);
    CHECK(fd >= 0, "the window has a descriptor");
    CHECK(taaj_window_fd(window) == fd, "the same descriptor each time");
    CHECK((fcntl(fd, F_GETFD) & FD_CLOEXEC) != 0, "the descriptor is close-on-exec");
    char byte;
    errno = 0;
    CHECK(read(fd, &byte, 1) == -1 && errno == EBADF, "the descriptor is not read");
    struct pollfd p = {fd, POLLIN, 0};
    CHECK(poll(&p, 1, 0) == 0 && p.revents == 0, "nothing waiting: not ready");
    /* Closed by the program: the window stays, and a new one is given. */
    close(fd);
    fd = taaj_window_fd(window);
    CHECK(fd >= 0, "a new descriptor after the program closed it");
    /* Waits for g's events by poll alone (the test presses g). */
    printf("[cwindow] waiting for g (poll)\n");
    p.fd = fd;
    p.revents = 0;
    int ready = poll(&p, 1, 60000);
    CHECK(ready == 1 && (p.revents & POLLIN) != 0, "poll says an event is there");
    printf("[cwindow] poll said %d, revents %d\n", ready, p.revents);

    if (until_key('g') != 0) {
        printf("[cwindow] FAILED: the window went before g\n");
        return 1;
    }

    errno = 0;
    CHECK(taaj_window_resize(window, 300, 200) == -1 && errno == EINVAL, "a resize the display did not ask for is refused");
    CHECK(taaj_window_pixels(window, &width, &height, &stride) != NULL && width == 440 && height == 240,
          "a refused resize keeps the pixels");
    printf("[cwindow] waiting for a resize\n");
    while (resizes == 0) {
        if (taaj_window_event(window, &e) != 0) {
            printf("[cwindow] FAILED: the window went before its resize\n");
            return 1;
        }
        said(&e);
    }

    if (until_key('p') != 0) {
        printf("[cwindow] FAILED: the window went before p\n");
        return 1;
    }
    popups();
    errno = 0;
    CHECK(fcntl(fd, F_GETFD) == -1 && errno == EBADF, "the window's descriptor closed with it");
    printf("[cwindow] %d checks, %d failed\n", checks, failed);
    return failed != 0;
}
