/* cwindow - a window from C (TheTaaJ c-window-1, K235's step 2), through
   taaj/window.h: the calls' errors; a window opened with a title that a
   4-byte character crosses at byte 32 (cut before it); drawn in the
   display's format and damaged; a timed wait; keys taken; resized to new,
   blank pixels when the display asks (and refused when it has not) and
   drawn again; closed. And (qt-1) taaj_window_fd: poll() says when an
   event is there, before g; the descriptor closed with the window. For cwindow-test.sh, which presses g, resizes
   the window by keys (Alt+F8) and presses q, checking the screen:
     440x240: magenta 200x100 at (10, 10), green 200x100 at (220, 10),
              the rest white;
     resized: all blue, at the size the display asked for.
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

    if (until_key('q') != 0) {
        printf("[cwindow] FAILED: the window went before q\n");
        return 1;
    }
    taaj_window_close(window);
    errno = 0;
    CHECK(fcntl(fd, F_GETFD) == -1 && errno == EBADF, "the window's descriptor closed with it");
    printf("[cwindow] closed\n");
    printf("[cwindow] %d checks, %d failed\n", checks, failed);
    return failed != 0;
}
