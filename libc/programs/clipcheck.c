/* clipcheck - copy and paste from C (TheTaaJ clipboard-libc-1), through
   taaj/window.h: TAAJ_WINDOW_COPY, _CUT and _PASTE, taaj_window_clipboard_offer
   and taaj_window_clipboard_read, over the display's own clipboard (K120).
   For clipboard-test.sh, which starts it in the background (`clipcheck &`)
   and presses the display's keys as each step says it waits:
     Ctrl+Shift+V, n    a paste with nothing copied: none comes before n;
     Ctrl+Shift+X       the cut answered with 0 bytes; Ctrl+Shift+V pastes
                        them back: an empty paste;
     Ctrl+Shift+C       the copy answered with 70000 bytes of "x" and "é"s,
                        cut to 65535 (the "é" across 65536 left out whole);
                        Ctrl+Shift+V twice: read whole, then its first 10;
     Ctrl+Shift+C       the copy answered with TEXT; a second window, B,
                        opens with the focus, and Ctrl+Shift+V pastes TEXT
                        into it - exactly; both windows close.
   Then the test pastes TEXT into the terminal (`echo ` and Ctrl+Shift+V):
   from a C program to a Rust one. Each step says so ("[clipcheck] ...");
   the last line counts the checks. */

#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <taaj/window.h>

_Static_assert(sizeof(struct taaj_window_event) == 40, "the event as libc's window.rs lays it out");
_Static_assert(offsetof(struct taaj_window_event, u) == 4, "the union after the kind");
_Static_assert(TAAJ_WINDOW_CLIPBOARD_MAX == 65536, "gui::protocol::CLIPBOARD_MAX");

#define TEXT "clipcheck says hi"
#define BIG 70000

static int checks, failed;

#define CHECK(ok, what)                                                   \
    do {                                                                  \
        checks++;                                                         \
        if (!(ok)) {                                                      \
            failed++;                                                     \
            printf("[clipcheck] FAILED: %s (errno %d)\n", what, errno);   \
        }                                                                 \
    } while (0)

static unsigned char big[BIG], back[BIG];

static taaj_window *open_drawn(const char *title) {
    taaj_window *window = taaj_window_open(title, 300, 100);
    if (window == NULL) {
        char why[65];
        taaj_window_refused(why, sizeof why);
        printf("[clipcheck] FAILED: no window %s (errno %d, \"%s\")\n", title, errno, why);
        return NULL;
    }
    uint32_t width, height;
    size_t stride;
    uint32_t *pixels = taaj_window_pixels(window, &width, &height, &stride);
    for (uint32_t row = 0; row < height; row++)
        for (uint32_t column = 0; column < width; column++)
            pixels[row * stride + column] = 0xffffffff;
    taaj_window_damage(window, 0, 0, width, height);
    return window;
}

/* Takes events until one of `kind` (and, for a KEY, starting with
   `key`), saying each; a PASTE that is not waited for is a FAILED. 0, or
   -1 if the window has gone. */
static int until(taaj_window *window, enum taaj_window_kind kind, char key, struct taaj_window_event *e) {
    for (;;) {
        if (taaj_window_event(window, e) != 0)
            return -1;
        if (e->kind == kind && (kind != TAAJ_WINDOW_KEY || (e->u.key.length > 0 && e->u.key.bytes[0] == (uint8_t)key)))
            return 0;
        if (e->kind == TAAJ_WINDOW_PASTE) {
            printf("[clipcheck] FAILED: a paste of %u bytes not asked for\n", e->u.paste.length);
            failed++;
        } else if (e->kind == TAAJ_WINDOW_COPY || e->kind == TAAJ_WINDOW_CUT) {
            printf("[clipcheck] a copy not waited for: not answered\n");
        }
    }
}

#define WAIT(window, kind, key, what)                                      \
    do {                                                                   \
        printf("[clipcheck] waiting for %s\n", what);                      \
        if (until(window, kind, key, &e) != 0) {                           \
            printf("[clipcheck] FAILED: the window went before %s\n", what); \
            return 1;                                                      \
        }                                                                  \
    } while (0)

int main(void) {
    struct taaj_window_event e;
    unsigned char small[16];

    /* Errors, before any window. */
    errno = 0;
    CHECK(taaj_window_clipboard_offer(NULL, NULL, "x", 1) == -1 && errno == EINVAL, "a NULL window offers nothing");
    errno = 0;
    CHECK(taaj_window_clipboard_read(NULL, small, sizeof small) == -1 && errno == EINVAL, "a NULL window reads nothing");

    taaj_window *a = open_drawn("clip A");
    if (a == NULL)
        return 1;
    printf("[clipcheck] A open\n");
    errno = 0;
    CHECK(taaj_window_clipboard_offer(a, NULL, "x", 1) == -1 && errno == EINVAL, "an offer nobody asked for is refused");
    errno = 0;
    CHECK(taaj_window_clipboard_read(a, small, sizeof small) == -1 && errno == ENOENT, "nothing pasted, nothing to read");

    /* Ctrl+Shift+V with the clipboard empty: no paste before n. */
    WAIT(a, TAAJ_WINDOW_KEY, 'n', "n");
    printf("[clipcheck] nothing pasted from an empty clipboard\n");

    /* The cut: kinds and pointers checked, then an empty selection. */
    WAIT(a, TAAJ_WINDOW_CUT, 0, "a cut");
    errno = 0;
    CHECK(taaj_window_clipboard_offer(a, "text/html", "x", 1) == -1 && errno == EINVAL, "another kind than text is refused");
    errno = 0;
    CHECK(taaj_window_clipboard_offer(a, "text/plain", NULL, 1) == -1 && errno == EINVAL, "NULL data of 1 byte is refused");
    CHECK(taaj_window_clipboard_offer(a, "text/plain", NULL, 0) == 0, "an empty selection is offered");
    errno = 0;
    CHECK(taaj_window_clipboard_offer(a, NULL, "x", 1) == -1 && errno == EINVAL, "one answer per cut");
    printf("[clipcheck] offered 0 bytes\n");
    WAIT(a, TAAJ_WINDOW_PASTE, 0, "an empty paste");
    CHECK(e.u.paste.length == 0, "the empty paste is 0 bytes");
    small[0] = 'z';
    CHECK(taaj_window_clipboard_read(a, small, sizeof small) == 0 && small[0] == 'z', "the empty paste reads 0 bytes");
    errno = 0;
    CHECK(taaj_window_clipboard_read(a, small, sizeof small) == -1 && errno == ENOENT, "a paste is read once");
    printf("[clipcheck] pasted 0 bytes\n");

    /* Large: "x" then "é"s, so that one crosses byte 65536. */
    big[0] = 'x';
    for (size_t i = 1; i + 1 < BIG; i += 2) {
        big[i] = 0xc3;
        big[i + 1] = 0xa9;
    }
    big[BIG - 1] = 'y';
    WAIT(a, TAAJ_WINDOW_COPY, 0, "a large copy");
    int offered = taaj_window_clipboard_offer(a, TAAJ_WINDOW_TEXT, big, BIG);
    printf("[clipcheck] offered %d bytes of %d\n", offered, BIG);
    CHECK(offered == TAAJ_WINDOW_CLIPBOARD_MAX - 1, "70000 bytes cut to 65535, before the character across the end");
    WAIT(a, TAAJ_WINDOW_PASTE, 0, "a large paste");
    CHECK(e.u.paste.length == (uint32_t)offered, "the paste's length is what was offered");
    memset(back, 0, sizeof back);
    int got = taaj_window_clipboard_read(a, back, sizeof back);
    printf("[clipcheck] pasted %d bytes\n", got);
    CHECK(got == offered && memcmp(back, big, (size_t)offered) == 0, "the large paste is exactly what was offered");
    CHECK(back[offered] == 0, "nothing past the paste written");
    WAIT(a, TAAJ_WINDOW_PASTE, 0, "the large paste again");
    memset(small, 0, sizeof small);
    got = taaj_window_clipboard_read(a, small, 10);
    CHECK(got == 10 && memcmp(small, big, 10) == 0 && small[10] == 0, "a short buffer takes the paste's start, and no more");
    printf("[clipcheck] pasted again: %d bytes\n", got);

    /* Text, from A to a second window. */
    WAIT(a, TAAJ_WINDOW_COPY, 0, "a copy");
    offered = taaj_window_clipboard_offer(a, TAAJ_WINDOW_TEXT, TEXT, strlen(TEXT));
    CHECK(offered == (int)strlen(TEXT), "the text is offered whole");
    printf("[clipcheck] offered \"%s\"\n", TEXT);
    taaj_window *b = open_drawn("clip B");
    if (b == NULL)
        return 1;
    printf("[clipcheck] B open\n");
    WAIT(b, TAAJ_WINDOW_PASTE, 0, "a paste into B");
    memset(small, 0, sizeof small);
    char text[64] = {0};
    got = taaj_window_clipboard_read(b, text, sizeof text - 1);
    printf("[clipcheck] B pasted \"%s\" (%d bytes)\n", text, got);
    CHECK(e.u.paste.length == strlen(TEXT) && got == (int)strlen(TEXT) && strcmp(text, TEXT) == 0,
          "B gets exactly what A offered");
    errno = 0;
    CHECK(taaj_window_clipboard_offer(b, NULL, "x", 1) == -1 && errno == EINVAL, "B was not asked: its offer is refused");
    /* A was not pasted into: nothing for it to read. */
    while (taaj_window_wait(a, 0) == 1) {
        if (taaj_window_event(a, &e) != 0)
            break;
        CHECK(e.kind != TAAJ_WINDOW_PASTE, "the paste went to B alone");
    }
    errno = 0;
    CHECK(taaj_window_clipboard_read(a, small, sizeof small) == -1 && errno == ENOENT, "A has nothing to read");

    taaj_window_close(b);
    taaj_window_close(a);
    printf("[clipcheck] closed\n");
    printf("[clipcheck] %d checks, %d failed\n", checks, failed);
    return failed != 0;
}
