/*
 * taaj-input.h - a TheTaaJ window's events as libnsfb's (ports/netsurf,
 * K235 step 2, k235-window-1).
 *
 * Licenced under the MIT License, as libnsfb is.
 *
 * tools/build-netsurf.sh copies this file into NetSurf's tree as
 * libnsfb/src/surface/taaj_input.h, where the "taaj" surface (taaj.c,
 * netsurf-taaj.patch) includes it. It is a header of static functions
 * and no state of its own, so that ports/netsurf/taaj-input-test.c can
 * check it on the host (make netsurf-input-test) without a window.
 *
 * What the window says (libc's taaj/window.h) and what NetSurf's
 * framebuffer front end wants (libnsfb_event.h) differ:
 *
 * - Keys: the window gives each key going down and up as a Linux key
 *   code (TAAJ_WINDOW_KEYCODE). libnsfb's key codes are SDL 1.2's: the
 *   key's unshifted character on a US keyboard ('a', '1', ';'), or a
 *   name for the rest (NSFB_KEY_UP, NSFB_KEY_LSHIFT). The front end
 *   works out the character itself from the code and the Shift and Ctrl
 *   keys it has seen go down (fbtk's keymap and sh_keymap), so the
 *   modifier keys are passed on as keys too. A US layout, then: the
 *   window's KEY bytes (what the keyboard's layout typed) are not used,
 *   because libnsfb has no event for a character. Keys with no libnsfb
 *   code are dropped.
 * - The pointer: the window says where it is and which buttons are held
 *   (1 left, 2 right, 4 middle), and only while a button is down. That
 *   becomes a move to the place, then a key down or up for each button
 *   that changed: NSFB_KEY_MOUSE_1 left, _2 middle, _3 right, as SDL's
 *   surface numbers them.
 * - The wheel: a move to where the pointer is, then for each click a
 *   down and an up of NSFB_KEY_MOUSE_4 (away from the user: scroll up)
 *   or NSFB_KEY_MOUSE_5 (towards: down), at most TAAJ_INPUT_WHEEL_MAX
 *   clicks from one event.
 * - The window's size dragged to: NSFB_EVENT_RESIZE, which the front end
 *   answers by setting the surface's geometry (taaj.c resizes the
 *   window's pixels then).
 * - The close box: NSFB_CONTROL_QUIT, so NetSurf ends as on its own quit.
 * - The focus lost: an up for every modifier key still down, so Shift
 *   or Ctrl is not left held for the front end (the key's own up goes
 *   to the window with the focus).
 */
#ifndef TAAJ_INPUT_H
#define TAAJ_INPUT_H

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#include <taaj/window.h>

#include "libnsfb.h"
#include "libnsfb_event.h"

/* The most libnsfb events one window event becomes: a move, then the
 * wheel's clicks (two each) or the three buttons, or the six modifier
 * keys' ups. */
#define TAAJ_INPUT_WHEEL_MAX 8
#define TAAJ_INPUT_EVENTS_MAX (1 + 2 * TAAJ_INPUT_WHEEL_MAX)

/* What a window's events leave behind: the buttons held at the last
 * pointer event, and the modifier keys held (a bit for each of
 * taaj_input_modifiers). */
struct taaj_input {
    uint8_t buttons;
    uint8_t modifiers;
};

/* The modifier keys, in the order of their bits in modifiers. */
static const enum nsfb_key_code_e taaj_input_modifiers[] = {
    NSFB_KEY_LSHIFT, NSFB_KEY_RSHIFT, NSFB_KEY_LCTRL,
    NSFB_KEY_RCTRL, NSFB_KEY_LALT, NSFB_KEY_RALT,
};
#define TAAJ_INPUT_MODIFIER_COUNT \
    ((int)(sizeof(taaj_input_modifiers) / sizeof(taaj_input_modifiers[0])))

/* Linux's key codes (linux/input-event-codes.h, which the window gives)
 * to libnsfb's, for the keys a PC keyboard has. 0 (NSFB_KEY_UNKNOWN) for
 * a code not here. */
static const struct {
    uint16_t linux_code;
    enum nsfb_key_code_e nsfb;
} taaj_input_keys[] = {
    { 1, NSFB_KEY_ESCAPE },
    { 2, NSFB_KEY_1 }, { 3, NSFB_KEY_2 }, { 4, NSFB_KEY_3 },
    { 5, NSFB_KEY_4 }, { 6, NSFB_KEY_5 }, { 7, NSFB_KEY_6 },
    { 8, NSFB_KEY_7 }, { 9, NSFB_KEY_8 }, { 10, NSFB_KEY_9 },
    { 11, NSFB_KEY_0 }, { 12, NSFB_KEY_MINUS }, { 13, NSFB_KEY_EQUALS },
    { 14, NSFB_KEY_BACKSPACE }, { 15, NSFB_KEY_TAB },
    { 16, NSFB_KEY_q }, { 17, NSFB_KEY_w }, { 18, NSFB_KEY_e },
    { 19, NSFB_KEY_r }, { 20, NSFB_KEY_t }, { 21, NSFB_KEY_y },
    { 22, NSFB_KEY_u }, { 23, NSFB_KEY_i }, { 24, NSFB_KEY_o },
    { 25, NSFB_KEY_p }, { 26, NSFB_KEY_LEFTBRACKET },
    { 27, NSFB_KEY_RIGHTBRACKET }, { 28, NSFB_KEY_RETURN },
    { 29, NSFB_KEY_LCTRL },
    { 30, NSFB_KEY_a }, { 31, NSFB_KEY_s }, { 32, NSFB_KEY_d },
    { 33, NSFB_KEY_f }, { 34, NSFB_KEY_g }, { 35, NSFB_KEY_h },
    { 36, NSFB_KEY_j }, { 37, NSFB_KEY_k }, { 38, NSFB_KEY_l },
    { 39, NSFB_KEY_SEMICOLON }, { 40, NSFB_KEY_QUOTE },
    { 41, NSFB_KEY_BACKQUOTE }, { 42, NSFB_KEY_LSHIFT },
    { 43, NSFB_KEY_BACKSLASH },
    { 44, NSFB_KEY_z }, { 45, NSFB_KEY_x }, { 46, NSFB_KEY_c },
    { 47, NSFB_KEY_v }, { 48, NSFB_KEY_b }, { 49, NSFB_KEY_n },
    { 50, NSFB_KEY_m }, { 51, NSFB_KEY_COMMA }, { 52, NSFB_KEY_PERIOD },
    { 53, NSFB_KEY_SLASH }, { 54, NSFB_KEY_RSHIFT },
    { 55, NSFB_KEY_KP_MULTIPLY }, { 56, NSFB_KEY_LALT },
    { 57, NSFB_KEY_SPACE }, { 58, NSFB_KEY_CAPSLOCK },
    { 59, NSFB_KEY_F1 }, { 60, NSFB_KEY_F2 }, { 61, NSFB_KEY_F3 },
    { 62, NSFB_KEY_F4 }, { 63, NSFB_KEY_F5 }, { 64, NSFB_KEY_F6 },
    { 65, NSFB_KEY_F7 }, { 66, NSFB_KEY_F8 }, { 67, NSFB_KEY_F9 },
    { 68, NSFB_KEY_F10 }, { 69, NSFB_KEY_NUMLOCK },
    { 70, NSFB_KEY_SCROLLOCK },
    { 71, NSFB_KEY_KP7 }, { 72, NSFB_KEY_KP8 }, { 73, NSFB_KEY_KP9 },
    { 74, NSFB_KEY_KP_MINUS },
    { 75, NSFB_KEY_KP4 }, { 76, NSFB_KEY_KP5 }, { 77, NSFB_KEY_KP6 },
    { 78, NSFB_KEY_KP_PLUS },
    { 79, NSFB_KEY_KP1 }, { 80, NSFB_KEY_KP2 }, { 81, NSFB_KEY_KP3 },
    { 82, NSFB_KEY_KP0 }, { 83, NSFB_KEY_KP_PERIOD },
    { 87, NSFB_KEY_F11 }, { 88, NSFB_KEY_F12 },
    { 96, NSFB_KEY_KP_ENTER }, { 97, NSFB_KEY_RCTRL },
    { 98, NSFB_KEY_KP_DIVIDE }, { 99, NSFB_KEY_PRINT },
    { 100, NSFB_KEY_RALT },
    { 102, NSFB_KEY_HOME }, { 103, NSFB_KEY_UP }, { 104, NSFB_KEY_PAGEUP },
    { 105, NSFB_KEY_LEFT }, { 106, NSFB_KEY_RIGHT }, { 107, NSFB_KEY_END },
    { 108, NSFB_KEY_DOWN }, { 109, NSFB_KEY_PAGEDOWN },
    { 110, NSFB_KEY_INSERT }, { 111, NSFB_KEY_DELETE },
    { 117, NSFB_KEY_KP_EQUALS }, { 119, NSFB_KEY_PAUSE },
    { 125, NSFB_KEY_LSUPER }, { 126, NSFB_KEY_RSUPER },
    { 127, NSFB_KEY_MENU },
};

/* libnsfb's code for a Linux key code, or NSFB_KEY_UNKNOWN. */
static enum nsfb_key_code_e taaj_input_key(uint16_t linux_code)
{
    size_t i;

    for (i = 0; i < sizeof(taaj_input_keys) / sizeof(taaj_input_keys[0]); i++) {
        if (taaj_input_keys[i].linux_code == linux_code) {
            return taaj_input_keys[i].nsfb;
        }
    }
    return NSFB_KEY_UNKNOWN;
}

static int taaj_input_key_event(nsfb_event_t *out, int n, enum nsfb_key_code_e code, int down)
{
    memset(&out[n], 0, sizeof(out[n]));
    out[n].type = down ? NSFB_EVENT_KEY_DOWN : NSFB_EVENT_KEY_UP;
    out[n].value.keycode = code;
    return n + 1;
}

static int taaj_input_move(nsfb_event_t *out, int n, int32_t x, int32_t y)
{
    memset(&out[n], 0, sizeof(out[n]));
    out[n].type = NSFB_EVENT_MOVE_ABSOLUTE;
    out[n].value.vector.x = x;
    out[n].value.vector.y = y;
    return n + 1;
}

/* The libnsfb events `event` is, into out (room for
 * TAAJ_INPUT_EVENTS_MAX), in the order they happened; how many. 0 for a
 * window event libnsfb has nothing for (a key with no code, KEY's bytes,
 * the focus got, the themes, REDRAW, which taaj.c handles itself). */
static int taaj_input_translate(struct taaj_input *state, const struct taaj_window_event *event,
                                nsfb_event_t *out)
{
    /* The window's button bits, and libnsfb's key for each. */
    static const struct { uint8_t bit; enum nsfb_key_code_e key; } buttons[] = {
        { 1, NSFB_KEY_MOUSE_1 }, { 4, NSFB_KEY_MOUSE_2 }, { 2, NSFB_KEY_MOUSE_3 },
    };
    enum nsfb_key_code_e code;
    int n = 0;
    int i;

    switch (event->kind) {
    case TAAJ_WINDOW_KEYCODE:
        code = taaj_input_key(event->u.keycode.code);
        if (code == NSFB_KEY_UNKNOWN) {
            return 0;
        }
        for (i = 0; i < TAAJ_INPUT_MODIFIER_COUNT; i++) {
            if (taaj_input_modifiers[i] == code) {
                if (event->u.keycode.down) {
                    state->modifiers |= (uint8_t)(1u << i);
                } else {
                    state->modifiers &= (uint8_t)~(1u << i);
                }
            }
        }
        return taaj_input_key_event(out, n, code, event->u.keycode.down);

    case TAAJ_WINDOW_POINTER:
        n = taaj_input_move(out, n, event->u.pointer.x, event->u.pointer.y);
        for (i = 0; i < 3; i++) {
            uint8_t was = state->buttons & buttons[i].bit;
            uint8_t now = event->u.pointer.buttons & buttons[i].bit;
            if (was != now) {
                n = taaj_input_key_event(out, n, buttons[i].key, now != 0);
            }
        }
        state->buttons = event->u.pointer.buttons & 7;
        return n;

    case TAAJ_WINDOW_WHEEL: {
        int clicks = event->u.wheel.clicks;
        enum nsfb_key_code_e key = clicks > 0 ? NSFB_KEY_MOUSE_4 : NSFB_KEY_MOUSE_5;

        if (clicks < 0) {
            clicks = -clicks;
        }
        if (clicks == 0) {
            return 0;
        }
        if (clicks > TAAJ_INPUT_WHEEL_MAX) {
            clicks = TAAJ_INPUT_WHEEL_MAX;
        }
        n = taaj_input_move(out, n, event->u.wheel.x, event->u.wheel.y);
        for (i = 0; i < clicks; i++) {
            n = taaj_input_key_event(out, n, key, 1);
            n = taaj_input_key_event(out, n, key, 0);
        }
        return n;
    }

    case TAAJ_WINDOW_RESIZE:
        memset(&out[0], 0, sizeof(out[0]));
        out[0].type = NSFB_EVENT_RESIZE;
        out[0].value.resize.w = (int)event->u.resize.width;
        out[0].value.resize.h = (int)event->u.resize.height;
        return 1;

    case TAAJ_WINDOW_CLOSE:
        memset(&out[0], 0, sizeof(out[0]));
        out[0].type = NSFB_EVENT_CONTROL;
        out[0].value.controlcode = NSFB_CONTROL_QUIT;
        return 1;

    case TAAJ_WINDOW_FOCUS:
        if (event->u.on) {
            return 0;
        }
        for (i = 0; i < TAAJ_INPUT_MODIFIER_COUNT; i++) {
            if (state->modifiers & (1u << i)) {
                n = taaj_input_key_event(out, n, taaj_input_modifiers[i], 0);
            }
        }
        state->modifiers = 0;
        return n;

    default:
        return 0;
    }
}

#endif
