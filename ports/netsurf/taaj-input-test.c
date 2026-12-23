/*
 * taaj-input-test.c - a host check of taaj-input.h (ports/netsurf,
 * k235-window-1): a TheTaaJ window's events as libnsfb's.
 *
 *   make netsurf-input-test
 *
 * Built with the host's compiler against libnsfb_event.h from NetSurf's
 * tree (make netsurf64 unpacks it) and libc's taaj/window.h, which needs
 * nothing of TheTaaJ's. Checks:
 * - every key of a US PC keyboard: its Linux code gives the libnsfb
 *   code the front end's keymap turns into the key's character (a
 *   letter, a digit, punctuation), or the key's name;
 * - no two Linux codes give the same libnsfb code, and a code not in
 *   the table gives nothing;
 * - down and up stay down and up; Shift, Ctrl and Alt are passed on, and
 *   the ones held are let go when the focus is lost;
 * - the pointer: a move to the place, then each button that changed, in
 *   SDL's numbering (left 1, middle 2, right 3), and nothing for a move
 *   with the same buttons;
 * - the wheel: a move, then a down and up of button 4 (away) or 5
 *   (towards) for each click, at most TAAJ_INPUT_WHEEL_MAX;
 * - the resize, the close box, and the kinds libnsfb has nothing for.
 *
 * Prints each failure and a count; exits 1 if any failed.
 */
#include <stdio.h>
#include <string.h>

#include "taaj-input.h"

static int checks;
static int failed;

#define CHECK(condition, ...)                                   \
    do {                                                        \
        checks++;                                               \
        if (!(condition)) {                                     \
            failed++;                                           \
            printf("FAILED: ");                                 \
            printf(__VA_ARGS__);                                \
            printf("\n");                                       \
        }                                                       \
    } while (0)

static struct taaj_window_event keycode(uint16_t code, int down)
{
    struct taaj_window_event e;

    memset(&e, 0, sizeof(e));
    e.kind = TAAJ_WINDOW_KEYCODE;
    e.u.keycode.code = code;
    e.u.keycode.down = (uint8_t)down;
    return e;
}

static struct taaj_window_event pointer(int32_t x, int32_t y, uint8_t buttons)
{
    struct taaj_window_event e;

    memset(&e, 0, sizeof(e));
    e.kind = TAAJ_WINDOW_POINTER;
    e.u.pointer.x = x;
    e.u.pointer.y = y;
    e.u.pointer.buttons = buttons;
    return e;
}

static struct taaj_window_event wheel(int32_t x, int32_t y, int8_t clicks)
{
    struct taaj_window_event e;

    memset(&e, 0, sizeof(e));
    e.kind = TAAJ_WINDOW_WHEEL;
    e.u.wheel.x = x;
    e.u.wheel.y = y;
    e.u.wheel.clicks = clicks;
    return e;
}

static struct taaj_window_event of_kind(enum taaj_window_kind kind, int on)
{
    struct taaj_window_event e;

    memset(&e, 0, sizeof(e));
    e.kind = kind;
    e.u.on = on;
    return e;
}

static int is_key(const nsfb_event_t *e, enum nsfb_event_type_e type, enum nsfb_key_code_e code)
{
    return e->type == type && e->value.keycode == code;
}

static int is_move(const nsfb_event_t *e, int x, int y)
{
    return e->type == NSFB_EVENT_MOVE_ABSOLUTE && e->value.vector.x == x && e->value.vector.y == y;
}

/* Linux key codes (linux/input-event-codes.h) of a US PC keyboard's
 * character keys, and the character the key types without Shift: the
 * libnsfb code must be that character (fbtk's keymap is ASCII). */
static const struct { uint16_t code; char c; } characters[] = {
    { 2, '1' }, { 3, '2' }, { 4, '3' }, { 5, '4' }, { 6, '5' }, { 7, '6' },
    { 8, '7' }, { 9, '8' }, { 10, '9' }, { 11, '0' }, { 12, '-' }, { 13, '=' },
    { 16, 'q' }, { 17, 'w' }, { 18, 'e' }, { 19, 'r' }, { 20, 't' }, { 21, 'y' },
    { 22, 'u' }, { 23, 'i' }, { 24, 'o' }, { 25, 'p' }, { 26, '[' }, { 27, ']' },
    { 30, 'a' }, { 31, 's' }, { 32, 'd' }, { 33, 'f' }, { 34, 'g' }, { 35, 'h' },
    { 36, 'j' }, { 37, 'k' }, { 38, 'l' }, { 39, ';' }, { 40, '\'' }, { 41, '`' },
    { 43, '\\' }, { 44, 'z' }, { 45, 'x' }, { 46, 'c' }, { 47, 'v' }, { 48, 'b' },
    { 49, 'n' }, { 50, 'm' }, { 51, ',' }, { 52, '.' }, { 53, '/' }, { 57, ' ' },
    { 14, '\b' }, { 15, '\t' }, { 28, '\r' }, { 1, 27 },
};

/* And the keys with names. */
static const struct { uint16_t code; enum nsfb_key_code_e key; const char *name; } named[] = {
    { 29, NSFB_KEY_LCTRL, "left Ctrl" }, { 97, NSFB_KEY_RCTRL, "right Ctrl" },
    { 42, NSFB_KEY_LSHIFT, "left Shift" }, { 54, NSFB_KEY_RSHIFT, "right Shift" },
    { 56, NSFB_KEY_LALT, "left Alt" }, { 100, NSFB_KEY_RALT, "right Alt (AltGr)" },
    { 58, NSFB_KEY_CAPSLOCK, "Caps Lock" }, { 69, NSFB_KEY_NUMLOCK, "Num Lock" },
    { 70, NSFB_KEY_SCROLLOCK, "Scroll Lock" },
    { 103, NSFB_KEY_UP, "Up" }, { 108, NSFB_KEY_DOWN, "Down" },
    { 105, NSFB_KEY_LEFT, "Left" }, { 106, NSFB_KEY_RIGHT, "Right" },
    { 102, NSFB_KEY_HOME, "Home" }, { 107, NSFB_KEY_END, "End" },
    { 104, NSFB_KEY_PAGEUP, "Page Up" }, { 109, NSFB_KEY_PAGEDOWN, "Page Down" },
    { 110, NSFB_KEY_INSERT, "Insert" }, { 111, NSFB_KEY_DELETE, "Delete" },
    { 59, NSFB_KEY_F1, "F1" }, { 60, NSFB_KEY_F2, "F2" }, { 61, NSFB_KEY_F3, "F3" },
    { 62, NSFB_KEY_F4, "F4" }, { 63, NSFB_KEY_F5, "F5" }, { 64, NSFB_KEY_F6, "F6" },
    { 65, NSFB_KEY_F7, "F7" }, { 66, NSFB_KEY_F8, "F8" }, { 67, NSFB_KEY_F9, "F9" },
    { 68, NSFB_KEY_F10, "F10" }, { 87, NSFB_KEY_F11, "F11" }, { 88, NSFB_KEY_F12, "F12" },
    { 82, NSFB_KEY_KP0, "keypad 0" }, { 79, NSFB_KEY_KP1, "keypad 1" },
    { 80, NSFB_KEY_KP2, "keypad 2" }, { 81, NSFB_KEY_KP3, "keypad 3" },
    { 75, NSFB_KEY_KP4, "keypad 4" }, { 76, NSFB_KEY_KP5, "keypad 5" },
    { 77, NSFB_KEY_KP6, "keypad 6" }, { 71, NSFB_KEY_KP7, "keypad 7" },
    { 72, NSFB_KEY_KP8, "keypad 8" }, { 73, NSFB_KEY_KP9, "keypad 9" },
    { 83, NSFB_KEY_KP_PERIOD, "keypad ." }, { 98, NSFB_KEY_KP_DIVIDE, "keypad /" },
    { 55, NSFB_KEY_KP_MULTIPLY, "keypad *" }, { 74, NSFB_KEY_KP_MINUS, "keypad -" },
    { 78, NSFB_KEY_KP_PLUS, "keypad +" }, { 96, NSFB_KEY_KP_ENTER, "keypad Enter" },
    { 117, NSFB_KEY_KP_EQUALS, "keypad =" },
    { 99, NSFB_KEY_PRINT, "Print Screen" }, { 119, NSFB_KEY_PAUSE, "Pause" },
    { 125, NSFB_KEY_LSUPER, "left Super" }, { 126, NSFB_KEY_RSUPER, "right Super" },
    { 127, NSFB_KEY_MENU, "Menu" },
};

#define COUNT(a) (sizeof(a) / sizeof((a)[0]))

static void check_keys(void)
{
    size_t i;
    size_t j;
    unsigned code;
    unsigned mapped = 0;

    for (i = 0; i < COUNT(characters); i++) {
        enum nsfb_key_code_e got = taaj_input_key(characters[i].code);
        CHECK(got == (enum nsfb_key_code_e)(unsigned char)characters[i].c,
              "Linux key %u gives libnsfb %d, not %d ('%c')", characters[i].code, got,
              characters[i].c, characters[i].c >= ' ' ? characters[i].c : '?');
    }
    for (i = 0; i < COUNT(named); i++) {
        enum nsfb_key_code_e got = taaj_input_key(named[i].code);
        CHECK(got == named[i].key, "Linux key %u (%s) gives libnsfb %d, not %d", named[i].code,
              named[i].name, got, named[i].key);
    }
    /* Every entry of the table is one of the keys above: nothing in it
     * unchecked. */
    for (i = 0; i < COUNT(taaj_input_keys); i++) {
        int known = 0;
        for (j = 0; j < COUNT(characters); j++) {
            known |= characters[j].code == taaj_input_keys[i].linux_code;
        }
        for (j = 0; j < COUNT(named); j++) {
            known |= named[j].code == taaj_input_keys[i].linux_code;
        }
        CHECK(known, "the table's Linux key %u is not checked here", taaj_input_keys[i].linux_code);
        for (j = i + 1; j < COUNT(taaj_input_keys); j++) {
            CHECK(taaj_input_keys[i].linux_code != taaj_input_keys[j].linux_code,
                  "Linux key %u is in the table twice", taaj_input_keys[i].linux_code);
            CHECK(taaj_input_keys[i].nsfb != taaj_input_keys[j].nsfb,
                  "Linux keys %u and %u both give libnsfb %d", taaj_input_keys[i].linux_code,
                  taaj_input_keys[j].linux_code, taaj_input_keys[i].nsfb);
        }
    }
    for (code = 0; code < 1024; code++) {
        mapped += taaj_input_key((uint16_t)code) != NSFB_KEY_UNKNOWN;
    }
    CHECK(mapped == COUNT(taaj_input_keys), "%u Linux codes give a key, the table has %zu", mapped,
          COUNT(taaj_input_keys));
    CHECK(taaj_input_key(0) == NSFB_KEY_UNKNOWN && taaj_input_key(240) == NSFB_KEY_UNKNOWN &&
              taaj_input_key(65535) == NSFB_KEY_UNKNOWN,
          "a code not in the table gives a key");
}

static void check_key_events(void)
{
    struct taaj_input state = { 0, 0 };
    nsfb_event_t out[TAAJ_INPUT_EVENTS_MAX];
    struct taaj_window_event e;
    int n;

    e = keycode(30, 1);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 && is_key(&out[0], NSFB_EVENT_KEY_DOWN, NSFB_KEY_a), "A down is not one KEY_DOWN a");
    e = keycode(30, 0);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 && is_key(&out[0], NSFB_EVENT_KEY_UP, NSFB_KEY_a), "A up is not one KEY_UP a");
    e = keycode(240, 1);
    CHECK(taaj_input_translate(&state, &e, out) == 0, "a key with no code gave an event");

    /* Shift, then Ctrl, then the focus lost: both let go. */
    e = keycode(42, 1);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 && is_key(&out[0], NSFB_EVENT_KEY_DOWN, NSFB_KEY_LSHIFT), "Shift down is not passed on");
    e = keycode(97, 1);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 && is_key(&out[0], NSFB_EVENT_KEY_DOWN, NSFB_KEY_RCTRL), "right Ctrl down is not passed on");
    e = of_kind(TAAJ_WINDOW_FOCUS, 1);
    CHECK(taaj_input_translate(&state, &e, out) == 0, "the focus got gave an event");
    e = of_kind(TAAJ_WINDOW_FOCUS, 0);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 2 && is_key(&out[0], NSFB_EVENT_KEY_UP, NSFB_KEY_LSHIFT) &&
              is_key(&out[1], NSFB_EVENT_KEY_UP, NSFB_KEY_RCTRL),
          "the focus lost did not let go of Shift and Ctrl (%d events)", n);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 0, "the focus lost again let go of keys not held (%d events)", n);

    /* A modifier's own up clears it: nothing to let go after. */
    e = keycode(56, 1);
    taaj_input_translate(&state, &e, out);
    e = keycode(56, 0);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 && is_key(&out[0], NSFB_EVENT_KEY_UP, NSFB_KEY_LALT), "Alt up is not passed on");
    e = of_kind(TAAJ_WINDOW_FOCUS, 0);
    CHECK(taaj_input_translate(&state, &e, out) == 0, "Alt let go twice");
}

static void check_pointer(void)
{
    struct taaj_input state = { 0, 0 };
    nsfb_event_t out[TAAJ_INPUT_EVENTS_MAX];
    struct taaj_window_event e;
    int n;

    e = pointer(10, 20, 1);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 2 && is_move(&out[0], 10, 20) && is_key(&out[1], NSFB_EVENT_KEY_DOWN, NSFB_KEY_MOUSE_1),
          "the left button down is not a move then MOUSE_1 down (%d events)", n);
    e = pointer(15, 25, 1);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 && is_move(&out[0], 15, 25), "a drag is not a move alone (%d events)", n);
    e = pointer(15, 25, 1 | 2 | 4);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 3 && is_move(&out[0], 15, 25) && is_key(&out[1], NSFB_EVENT_KEY_DOWN, NSFB_KEY_MOUSE_2) &&
              is_key(&out[2], NSFB_EVENT_KEY_DOWN, NSFB_KEY_MOUSE_3),
          "middle and right down are not MOUSE_2 and MOUSE_3 down (%d events)", n);
    e = pointer(-5, 700, 0);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 4 && is_move(&out[0], -5, 700) && is_key(&out[1], NSFB_EVENT_KEY_UP, NSFB_KEY_MOUSE_1) &&
              is_key(&out[2], NSFB_EVENT_KEY_UP, NSFB_KEY_MOUSE_2) &&
              is_key(&out[3], NSFB_EVENT_KEY_UP, NSFB_KEY_MOUSE_3),
          "all three up (outside the window) are not three ups (%d events)", n);
    CHECK(state.buttons == 0, "buttons still held after all went up");
    e = pointer(1, 1, 2 | 8);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 2 && is_key(&out[1], NSFB_EVENT_KEY_DOWN, NSFB_KEY_MOUSE_3) && state.buttons == 2,
          "a button bit the window does not define was taken for one");
}

static void check_wheel(void)
{
    struct taaj_input state = { 0, 0 };
    nsfb_event_t out[TAAJ_INPUT_EVENTS_MAX];
    struct taaj_window_event e;
    int n;
    int i;

    e = wheel(100, 200, 1);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 3 && is_move(&out[0], 100, 200) && is_key(&out[1], NSFB_EVENT_KEY_DOWN, NSFB_KEY_MOUSE_4) &&
              is_key(&out[2], NSFB_EVENT_KEY_UP, NSFB_KEY_MOUSE_4),
          "a click away is not a move, MOUSE_4 down and up (%d events)", n);
    e = wheel(3, 4, -3);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 7 && is_move(&out[0], 3, 4), "three clicks towards are not a move and six (%d events)", n);
    for (i = 1; i < n; i++) {
        CHECK(is_key(&out[i], i % 2 ? NSFB_EVENT_KEY_DOWN : NSFB_EVENT_KEY_UP, NSFB_KEY_MOUSE_5),
              "click event %d towards is not MOUSE_5 %s", i, i % 2 ? "down" : "up");
    }
    e = wheel(0, 0, 127);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 + 2 * TAAJ_INPUT_WHEEL_MAX && n <= TAAJ_INPUT_EVENTS_MAX,
          "127 clicks are not cut to %d (%d events)", TAAJ_INPUT_WHEEL_MAX, n);
    e = wheel(0, 0, -128);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 + 2 * TAAJ_INPUT_WHEEL_MAX, "-128 clicks are not cut (%d events)", n);
    e = wheel(0, 0, 0);
    CHECK(taaj_input_translate(&state, &e, out) == 0, "no clicks gave an event");
}

static void check_others(void)
{
    struct taaj_input state = { 0, 0 };
    nsfb_event_t out[TAAJ_INPUT_EVENTS_MAX];
    struct taaj_window_event e;
    static const enum taaj_window_kind nothing[] = {
        TAAJ_WINDOW_OTHER, TAAJ_WINDOW_KEY, TAAJ_WINDOW_REDRAW,
        TAAJ_WINDOW_CONTRAST, TAAJ_WINDOW_LIGHT, TAAJ_WINDOW_READER,
    };
    size_t i;
    int n;

    memset(&e, 0, sizeof(e));
    e.kind = TAAJ_WINDOW_RESIZE;
    e.u.resize.width = 640;
    e.u.resize.height = 480;
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 && out[0].type == NSFB_EVENT_RESIZE && out[0].value.resize.w == 640 &&
              out[0].value.resize.h == 480,
          "a resize to 640 x 480 is not NSFB_EVENT_RESIZE 640 x 480");
    e = of_kind(TAAJ_WINDOW_CLOSE, 0);
    n = taaj_input_translate(&state, &e, out);
    CHECK(n == 1 && out[0].type == NSFB_EVENT_CONTROL && out[0].value.controlcode == NSFB_CONTROL_QUIT,
          "the close box is not NSFB_CONTROL_QUIT");
    for (i = 0; i < COUNT(nothing); i++) {
        e = of_kind(nothing[i], 1);
        CHECK(taaj_input_translate(&state, &e, out) == 0, "window event kind %d gave an event", nothing[i]);
    }
}

int main(void)
{
    check_keys();
    check_key_events();
    check_pointer();
    check_wheel();
    check_others();
    printf("netsurf-input-test: %d checks, %d failed\n", checks, failed);
    return failed != 0;
}
