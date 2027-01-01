/* libxkbcommon-test.c - libxkbcommon 1.13.3 on TheTaaJ (webkit-1: how
 * WPE WebKit reads keys, WPEKeymapXKB), its boot test. Run by
 * tools/port-boot-test.sh in the disk's top directory, which holds:
 *
 *   keymaps/   TheTaaJ's layouts as xkb keymaps (input/src/xkb.rs; made
 *              by tools/build-libxkbcommon.sh from input/src/lib.rs):
 *              layouts (the names), NAME.xkb, NAME.answers
 *   test/data/ upstream's test data (a subset of xkeyboard-config, and
 *              X11's Compose data), for upstream's tests and for the
 *              files the environment names here
 *   upstream/  upstream's tests that apply, built for TheTaaJ
 *
 * 1. Every keymap compiles (as WPE compiles one, and without flags), and
 *    every key with every Shift, Caps Lock and AltGr combination gives
 *    what TheTaaJ's own Decoder gives (the answer files): the keysym and
 *    its UTF-8, with the modifiers set by mask (as a platform sets a
 *    state) and by the modifier keys themselves (their actions), and
 *    again after the keymap is written out and compiled back.
 * 2. WPEKeymapXKB's modifier code, as WPE 2.54.6 has it: its masks, its
 *    get_modifiers and translate_keyboard_state.
 * 3. The environment is never read, no default include path is added,
 *    no Compose file is looked for (ports/libxkbcommon/libxkbcommon.patch),
 *    while an include path the program appends still works.
 * 4. Hostile keymaps, rules and Compose files: absolute and %-expanded
 *    includes refused, deep and recursive includes, huge and deeply
 *    nested text, fuzzed keymaps and Compose tables.
 * 5. Threads: keymaps compiled and used in four at once.
 * 6. Upstream's tests that apply (not in the host build).
 *
 * -DXKB_TEST_HOST builds it for the host (with AddressSanitizer and
 * UBSan, by hand), where it runs in a directory laid out the same way,
 * without part 6. */
#define _GNU_SOURCE
#define PORT_TEST "libxkbcommon-test"
#include "port-test.h"

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <spawn.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon-compose.h>
#include <xkbcommon/xkbcommon.h>

/* Fuzzing rounds: the boot's (the host's run by hand takes more). */
#ifndef FUZZ_ROUNDS
#define FUZZ_ROUNDS 3000
#endif

/* The directory the test runs in, "" for "/" (paths are made as
 * HERE + "/" + name, never "//"). */
static char here[4096];

static char *path_of(const char *name) {
    static char paths[8][4200];
    static int next;
    char *path = paths[next++ % 8];
    snprintf(path, sizeof paths[0], "%s/%s", here, name);
    return path;
}

static char *read_all(const char *path, size_t *length) {
    FILE *f = fopen(path, "rb");
    if (!f)
        return NULL;
    size_t size = 0, room = 65536;
    char *data = malloc(room + 1);
    size_t got;
    while (data && (got = fread(data + size, 1, room - size, f)) > 0) {
        size += got;
        if (size == room) {
            char *bigger = realloc(data, room * 2 + 1);
            if (!bigger) {
                free(data);
                data = NULL;
                break;
            }
            data = bigger;
            room *= 2;
        }
    }
    fclose(f);
    if (data)
        data[size] = 0;
    if (length)
        *length = size;
    return data;
}

static int write_all(const char *path, const char *text) {
    FILE *f = fopen(path, "wb");
    if (!f)
        return 0;
    size_t length = strlen(text);
    int ok = fwrite(text, 1, length, f) == length;
    return fclose(f) == 0 && ok;
}

/* The library's messages, kept (the last ones) so that a refusal can be
 * checked for its reason, and counted. */
static char last_log[8192];
static int log_lines;

static void keep_log(struct xkb_context *context, enum xkb_log_level level, const char *format, va_list args) {
    (void)context;
    (void)level;
    size_t used = strlen(last_log);
    if (used > sizeof last_log - 1024)
        used = 0, last_log[0] = 0;
    vsnprintf(last_log + used, sizeof last_log - used, format, args);
    log_lines++;
}

/* The threads' messages: none is expected, and last_log is not theirs
 * to write. */
static void drop_log(struct xkb_context *context, enum xkb_log_level level, const char *format, va_list args) {
    (void)context;
    (void)level;
    (void)format;
    (void)args;
}

static struct xkb_context *quiet_context(enum xkb_context_flags flags) {
    struct xkb_context *context = xkb_context_new(flags);
    if (context) {
        xkb_context_set_log_fn(context, keep_log);
        xkb_context_set_log_level(context, XKB_LOG_LEVEL_ERROR);
    }
    return context;
}

static void clear_log(void) {
    last_log[0] = 0;
}

/* A small, fixed generator: the same cases on both machines. */
static uint64_t rng_state = 0x5eed0fc0ffee1234ull;
static uint32_t rng(void) {
    rng_state ^= rng_state << 13;
    rng_state ^= rng_state >> 7;
    rng_state ^= rng_state << 17;
    return (uint32_t)(rng_state >> 11);
}

/* ---- 1. TheTaaJ's keymaps ---- */

#define MAX_LAYOUTS 32
static char layout_names[MAX_LAYOUTS][16];
static int layout_count;
static char *keymap_texts[MAX_LAYOUTS];

static void read_layouts(void) {
    char *names = read_all(path_of("keymaps/layouts"), NULL);
    check(names != NULL);
    if (!names)
        return;
    for (char *line = strtok(names, "\n"); line && layout_count < MAX_LAYOUTS; line = strtok(NULL, "\n")) {
        check(strlen(line) > 0 && strlen(line) < sizeof layout_names[0]);
        snprintf(layout_names[layout_count], sizeof layout_names[0], "%s", line);
        char name[64];
        snprintf(name, sizeof name, "keymaps/%s.xkb", line);
        keymap_texts[layout_count] = read_all(path_of(name), NULL);
        check(keymap_texts[layout_count] != NULL);
        layout_count++;
    }
    free(names);
    /* input/src/lib.rs's Layout::ALL has 17; a change there shows here. */
    check(layout_count == 17);
}

struct answer {
    unsigned code;
    int shift, lock, altgr;
    uint32_t keysym;
    char utf8[16];
};

static struct answer *read_answers(const char *layout, int *count) {
    /* Its own buffer, not path_of's: part 5 reads answers in threads. */
    char path[4200];
    snprintf(path, sizeof path, "%s/keymaps/%s.answers", here, layout);
    char *text = read_all(path, NULL);
    *count = 0;
    if (!text)
        return NULL;
    int room = 2048;
    struct answer *answers = malloc(sizeof *answers * (size_t)room);
    char *save = NULL;
    for (char *line = strtok_r(text, "\n", &save); line && answers; line = strtok_r(NULL, "\n", &save)) {
        unsigned code;
        char held[8], keysym[16], hex[40];
        if (sscanf(line, "%u %7s %15s %39s", &code, held, keysym, hex) != 4) {
            check(!"an answer line reads");
            continue;
        }
        if (*count == room) {
            room *= 2;
            struct answer *bigger = realloc(answers, sizeof *answers * (size_t)room);
            if (!bigger)
                break;
            answers = bigger;
        }
        struct answer *a = &answers[(*count)++];
        a->code = code;
        a->shift = strchr(held, 'S') != NULL;
        a->lock = strchr(held, 'L') != NULL;
        a->altgr = strchr(held, 'G') != NULL;
        a->keysym = (uint32_t)strtoul(keysym, NULL, 16);
        memset(a->utf8, 0, sizeof a->utf8);
        if (strcmp(hex, "-") != 0)
            for (size_t i = 0; hex[2 * i] && hex[2 * i + 1] && i < sizeof a->utf8 - 1; i++) {
                unsigned byte;
                sscanf(hex + 2 * i, "%2x", &byte);
                a->utf8[i] = (char)byte;
            }
    }
    free(text);
    return answers;
}

/* The keysym and UTF-8 xkb gives for CODE in STATE match the answer. */
static int gives(struct xkb_state *state, const struct answer *a) {
    xkb_keycode_t keycode = a->code + 8;
    char utf8[64];
    xkb_state_key_get_utf8(state, keycode, utf8, sizeof utf8);
    return xkb_state_key_get_one_sym(state, keycode) == a->keysym && strcmp(utf8, a->utf8) == 0;
}

static xkb_mod_mask_t bit(struct xkb_keymap *keymap, const char *name) {
    xkb_mod_index_t index = xkb_keymap_mod_get_index(keymap, name);
    return index == XKB_MOD_INVALID || index >= 32 ? 0 : (xkb_mod_mask_t)1 << index;
}

/* Every answer, with the modifiers as a mask and then by their keys. */
static void check_answers(struct xkb_keymap *keymap, const char *layout, int by_keys) {
    int count;
    struct answer *answers = read_answers(layout, &count);
    check(answers != NULL && count > 400);
    if (!answers)
        return;
    xkb_mod_mask_t shift = bit(keymap, XKB_MOD_NAME_SHIFT), lock = bit(keymap, XKB_MOD_NAME_CAPS), mod5 = bit(keymap, "Mod5");
    check(shift && lock && mod5);
    int wrong_mask = 0, wrong_keys = 0;
    for (int i = 0; i < count; i++) {
        const struct answer *a = &answers[i];
        struct xkb_state *state = xkb_state_new(keymap);
        if (!state) {
            wrong_mask++;
            continue;
        }
        xkb_state_update_mask(state, (a->shift ? shift : 0) | (a->altgr ? mod5 : 0), 0, a->lock ? lock : 0, 0, 0, 0);
        if (!gives(state, a)) {
            if (wrong_mask++ < 5)
                printf("  %s key %u S%d L%d G%d: keysym 0x%x, not 0x%x\n", layout, a->code, a->shift, a->lock, a->altgr,
                       xkb_state_key_get_one_sym(state, a->code + 8), a->keysym);
        }
        xkb_state_unref(state);
        if (!by_keys)
            continue;
        /* The same by the modifier keys: Shift_L (42), Caps Lock (58)
         * pressed and let go, the right Alt (100) held. */
        state = xkb_state_new(keymap);
        if (!state) {
            wrong_keys++;
            continue;
        }
        if (a->lock) {
            xkb_state_update_key(state, 58 + 8, XKB_KEY_DOWN);
            xkb_state_update_key(state, 58 + 8, XKB_KEY_UP);
        }
        if (a->shift)
            xkb_state_update_key(state, 42 + 8, XKB_KEY_DOWN);
        if (a->altgr)
            xkb_state_update_key(state, 100 + 8, XKB_KEY_DOWN);
        if (!gives(state, a) || xkb_state_led_name_is_active(state, XKB_LED_NAME_CAPS) != a->lock)
            wrong_keys++;
        xkb_state_unref(state);
    }
    check(wrong_mask == 0);
    if (by_keys)
        check(wrong_keys == 0);
    free(answers);
}

static void part_keymaps(void) {
    read_layouts();
    for (int i = 0; i < layout_count; i++) {
        if (!keymap_texts[i])
            continue;
        /* WPE's context (createXKBContext): no default include paths. */
        struct xkb_context *context = quiet_context(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
        check(context != NULL);
        clear_log();
        int logged = log_lines;
        struct xkb_keymap *keymap = xkb_keymap_new_from_string(context, keymap_texts[i], XKB_KEYMAP_FORMAT_TEXT_V1,
                                                               XKB_KEYMAP_COMPILE_NO_FLAGS);
        check(keymap != NULL);
        /* Not a message: the keymaps are clean. */
        check(log_lines == logged);
        if (!keymap) {
            printf("  %s: %s\n", layout_names[i], last_log);
            xkb_context_unref(context);
            continue;
        }
        check(xkb_keymap_num_layouts(keymap) == 1);
        /* Escape (1) to Menu (127), plus 8. */
        check(xkb_keymap_min_keycode(keymap) == 9 && xkb_keymap_max_keycode(keymap) == 135);
        check(xkb_keymap_led_get_index(keymap, XKB_LED_NAME_CAPS) != XKB_LED_INVALID);
        check_answers(keymap, layout_names[i], 1);

        /* Written out and compiled back: the same answers. */
        char *written = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
        check(written != NULL);
        struct xkb_keymap *again = written ? xkb_keymap_new_from_string(context, written, XKB_KEYMAP_FORMAT_TEXT_V1, 0) : NULL;
        check(again != NULL);
        if (again) {
            check_answers(again, layout_names[i], 0);
            char *twice = xkb_keymap_get_as_string(again, XKB_KEYMAP_FORMAT_TEXT_V1);
            check(twice && written && strcmp(twice, written) == 0);
            free(twice);
            xkb_keymap_unref(again);
        }
        free(written);
        xkb_keymap_unref(keymap);

        /* A context made without flags compiles it the same. */
        struct xkb_context *plain = quiet_context(XKB_CONTEXT_NO_FLAGS);
        check(plain != NULL && xkb_context_num_include_paths(plain) == 0);
        keymap = plain ? xkb_keymap_new_from_string(plain, keymap_texts[i], XKB_KEYMAP_FORMAT_TEXT_V1, 0) : NULL;
        check(keymap != NULL);
        xkb_keymap_unref(keymap);
        xkb_context_unref(plain);
        xkb_context_unref(context);
    }
}

/* ---- 2. WPEKeymapXKB's modifier code (WPE 2.54.6) ---- */

enum {
    WPE_MODIFIER_KEYBOARD_CONTROL = 1 << 0,
    WPE_MODIFIER_KEYBOARD_SHIFT = 1 << 1,
    WPE_MODIFIER_KEYBOARD_ALT = 1 << 2,
    WPE_MODIFIER_KEYBOARD_META = 1 << 3,
    WPE_MODIFIER_KEYBOARD_CAPS_LOCK = 1 << 4,
};

/* xkbModifiersFromWPEModifiers, as WPE writes it: each index shifted in
 * unchecked, which part 2 may do only after checking every index is
 * valid (WebKit patch list: XKB_MOD_INVALID is undefined behaviour). */
static xkb_mod_mask_t wpe_to_xkb(struct xkb_keymap *keymap, unsigned modifiers) {
    xkb_mod_mask_t mask = 0;
    if (modifiers & WPE_MODIFIER_KEYBOARD_CONTROL)
        mask |= 1u << xkb_keymap_mod_get_index(keymap, XKB_MOD_NAME_CTRL);
    if (modifiers & WPE_MODIFIER_KEYBOARD_SHIFT)
        mask |= 1u << xkb_keymap_mod_get_index(keymap, XKB_MOD_NAME_SHIFT);
    if (modifiers & WPE_MODIFIER_KEYBOARD_ALT)
        mask |= 1u << xkb_keymap_mod_get_index(keymap, XKB_MOD_NAME_ALT);
    if (modifiers & WPE_MODIFIER_KEYBOARD_META)
        mask |= 1u << xkb_keymap_mod_get_index(keymap, "Meta");
    if (modifiers & WPE_MODIFIER_KEYBOARD_CAPS_LOCK)
        mask |= 1u << xkb_keymap_mod_get_index(keymap, XKB_MOD_NAME_CAPS);
    return mask;
}

/* wpeModifiersFromXKBModifiers. */
static unsigned xkb_to_wpe(struct xkb_keymap *keymap, struct xkb_state *state, xkb_mod_mask_t mask) {
    unsigned modifiers = 0;
    if (mask & (1u << xkb_keymap_mod_get_index(keymap, XKB_MOD_NAME_CTRL)))
        modifiers |= WPE_MODIFIER_KEYBOARD_CONTROL;
    if (mask & (1u << xkb_keymap_mod_get_index(keymap, XKB_MOD_NAME_SHIFT)))
        modifiers |= WPE_MODIFIER_KEYBOARD_SHIFT;
    if (mask & (1u << xkb_keymap_mod_get_index(keymap, XKB_MOD_NAME_ALT)))
        modifiers |= WPE_MODIFIER_KEYBOARD_ALT;
    if (mask & (1u << xkb_keymap_mod_get_index(keymap, "Meta")))
        modifiers |= WPE_MODIFIER_KEYBOARD_META;
    if (xkb_state_led_name_is_active(state, XKB_LED_NAME_CAPS))
        modifiers |= WPE_MODIFIER_KEYBOARD_CAPS_LOCK;
    return modifiers;
}

/* wpeKeymapXKBTranslateKeyboardState: the keysym and level, and the
 * modifiers it consumed. */
static xkb_keysym_t wpe_translate(struct xkb_keymap *keymap, xkb_keycode_t keycode, unsigned modifiers, int *level,
                                  unsigned *consumed) {
    struct xkb_state *state = xkb_state_new(keymap);
    if (!state)
        return XKB_KEY_NoSymbol;
    xkb_mod_mask_t mask = wpe_to_xkb(keymap, modifiers);
    xkb_state_update_mask(state, mask, 0, 0, 0, 0, 0);
    xkb_keysym_t keysym = xkb_state_key_get_one_sym(state, keycode);
    *level = (int)xkb_state_key_get_level(state, keycode, xkb_state_key_get_layout(state, keycode));
    xkb_mod_mask_t used = mask & ~xkb_state_mod_mask_remove_consumed(state, keycode, mask);
    *consumed = xkb_to_wpe(keymap, state, used);
    xkb_state_unref(state);
    return keysym;
}

/* wpeKeymapXKBGetModifiers, of a state. */
static unsigned wpe_modifiers(struct xkb_keymap *keymap, struct xkb_state *state) {
    return xkb_to_wpe(keymap, state, xkb_state_serialize_mods(state, XKB_STATE_MODS_EFFECTIVE));
}

static unsigned modifiers_after(struct xkb_keymap *keymap, const unsigned *codes, int count) {
    struct xkb_state *state = xkb_state_new(keymap);
    if (!state)
        return 0xffff;
    for (int i = 0; i < count; i++)
        xkb_state_update_key(state, codes[i] + 8, XKB_KEY_DOWN);
    unsigned modifiers = wpe_modifiers(keymap, state);
    xkb_state_unref(state);
    return modifiers;
}

static void part_wpe(void) {
    for (int i = 0; i < layout_count; i++) {
        struct xkb_context *context = quiet_context(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
        struct xkb_keymap *keymap = context && keymap_texts[i]
            ? xkb_keymap_new_from_string(context, keymap_texts[i], XKB_KEYMAP_FORMAT_TEXT_V1, 0) : NULL;
        check(keymap != NULL);
        if (!keymap) {
            xkb_context_unref(context);
            continue;
        }
        /* Every name WPE asks for is there, below 32: no undefined shift. */
        const char *names[] = {XKB_MOD_NAME_CTRL, XKB_MOD_NAME_SHIFT, XKB_MOD_NAME_ALT, "Meta", XKB_MOD_NAME_CAPS};
        int valid = 1;
        for (int n = 0; n < 5; n++) {
            xkb_mod_index_t index = xkb_keymap_mod_get_index(keymap, names[n]);
            valid &= index != XKB_MOD_INVALID && index < 32;
        }
        check(valid);
        if (!valid) {
            xkb_keymap_unref(keymap);
            xkb_context_unref(context);
            continue;
        }
        int has_altgr = strcmp(layout_names[i], "us") != 0 && strcmp(layout_names[i], "dvorak") != 0 &&
                        strcmp(layout_names[i], "ru") != 0 && strcmp(layout_names[i], "bg") != 0;
        int colemak = strcmp(layout_names[i], "colemak") == 0;
        /* get_modifiers, as the modifier keys leave the state. */
        unsigned ctrl[] = {29}, ctrl_r[] = {97}, shift_r[] = {54}, alt[] = {56}, altgr[] = {100}, super[] = {125};
        check(modifiers_after(keymap, ctrl, 1) == WPE_MODIFIER_KEYBOARD_CONTROL);
        check(modifiers_after(keymap, ctrl_r, 1) == WPE_MODIFIER_KEYBOARD_CONTROL);
        check(modifiers_after(keymap, shift_r, 1) == WPE_MODIFIER_KEYBOARD_SHIFT);
        /* Alt is Mod1 (XKB_MOD_NAME_ALT). Meta is Mod1 too, but as a
         * virtual modifier its index is 8 or more, and the effective mask
         * xkb_state_serialize_mods gives holds real modifiers only: so WPE's
         * get_modifiers never reports Meta, on this keymap as on any
         * (WebKit integration list). */
        check(xkb_keymap_mod_get_index(keymap, "Meta") >= 8);
        check(modifiers_after(keymap, alt, 1) == WPE_MODIFIER_KEYBOARD_ALT);
        /* AltGr is none of WPE's modifiers where it is AltGr. */
        check(modifiers_after(keymap, altgr, 1) == (has_altgr ? 0u : (unsigned)WPE_MODIFIER_KEYBOARD_ALT));
        check(modifiers_after(keymap, super, 1) == 0);
        /* Caps Lock by its indicator, after the key is let go. */
        struct xkb_state *state = xkb_state_new(keymap);
        check(state != NULL);
        if (state) {
            xkb_state_update_key(state, 58 + 8, XKB_KEY_DOWN);
            xkb_state_update_key(state, 58 + 8, XKB_KEY_UP);
            check(wpe_modifiers(keymap, state) == (colemak ? 0u : (unsigned)WPE_MODIFIER_KEYBOARD_CAPS_LOCK));
            xkb_state_unref(state);
        }

        /* translate_keyboard_state for every key, with each of WPE's
         * Shift and Caps Lock: what the answer files say. */
        int count;
        struct answer *answers = read_answers(layout_names[i], &count);
        check(answers != NULL);
        int wrong = 0, seen = 0;
        for (int a = 0; answers && a < count; a++) {
            if (answers[a].altgr)
                continue;
            unsigned modifiers = (answers[a].shift ? WPE_MODIFIER_KEYBOARD_SHIFT : 0) |
                                 (answers[a].lock ? WPE_MODIFIER_KEYBOARD_CAPS_LOCK : 0);
            int level;
            unsigned consumed;
            seen++;
            xkb_keysym_t got = wpe_translate(keymap, answers[a].code + 8, modifiers, &level, &consumed);
            if (got != answers[a].keysym && wrong++ < 3)
                printf("  %s: WPE's translation of key %u (%x): 0x%x, not 0x%x\n", layout_names[i], answers[a].code,
                       modifiers, got, answers[a].keysym);
        }
        /* 108 keys, with Shift and Caps Lock (Colemak: Shift alone). */
        check(seen >= 216 && wrong == 0);
        free(answers);

        /* The levels and what is consumed, on the Q key's place (16):
         * Shift is consumed; WPE's Caps Lock is a depressed Lock in its
         * mask, which the indicator (whichModState = Locked, as in
         * xkeyboard-config) never shows, so WPE never reports it consumed. */
        int level;
        unsigned consumed;
        xkb_keysym_t plain = wpe_translate(keymap, 16 + 8, 0, &level, &consumed);
        check(level == 0 && consumed == 0);
        xkb_keysym_t shifted = wpe_translate(keymap, 16 + 8, WPE_MODIFIER_KEYBOARD_SHIFT, &level, &consumed);
        check(level == 1 && consumed == WPE_MODIFIER_KEYBOARD_SHIFT && shifted != plain);
        wpe_translate(keymap, 16 + 8, WPE_MODIFIER_KEYBOARD_CAPS_LOCK, &level, &consumed);
        check(consumed == 0);
        /* Control and Alt are consumed by no key: shortcuts see them. */
        wpe_translate(keymap, 16 + 8, WPE_MODIFIER_KEYBOARD_CONTROL | WPE_MODIFIER_KEYBOARD_ALT, &level, &consumed);
        check(level == 0 && consumed == 0);
        /* WPE's Meta, given to translate_keyboard_state, is its virtual
         * bit, which the state resolves to Mod1: the same as Alt. */
        struct xkb_state *meta = xkb_state_new(keymap), *alt_state = xkb_state_new(keymap);
        check(meta && alt_state);
        if (meta && alt_state) {
            xkb_state_update_mask(meta, wpe_to_xkb(keymap, WPE_MODIFIER_KEYBOARD_META), 0, 0, 0, 0, 0);
            xkb_state_update_mask(alt_state, wpe_to_xkb(keymap, WPE_MODIFIER_KEYBOARD_ALT), 0, 0, 0, 0, 0);
            check(xkb_state_serialize_mods(meta, XKB_STATE_MODS_EFFECTIVE) == bit(keymap, "Mod1"));
            check(xkb_state_serialize_mods(alt_state, XKB_STATE_MODS_EFFECTIVE) == bit(keymap, "Mod1"));
        }
        xkb_state_unref(meta);
        xkb_state_unref(alt_state);
        /* The keymap's keys by keysym, as get_entries_for_keyval walks
         * them: Escape on 1 alone. */
        int escapes = 0;
        for (xkb_keycode_t keycode = xkb_keymap_min_keycode(keymap); keycode < xkb_keymap_max_keycode(keymap); keycode++) {
            const xkb_keysym_t *syms;
            int levels = (int)xkb_keymap_num_levels_for_key(keymap, keycode, 0);
            for (int l = 0; l < levels; l++) {
                int n = xkb_keymap_key_get_syms_by_level(keymap, keycode, 0, (xkb_level_index_t)l, &syms);
                for (int s = 0; s < n; s++)
                    escapes += syms[s] == XKB_KEY_Escape ? (int)keycode : 0;
            }
        }
        check(escapes == 1 + 8);
        xkb_keymap_unref(keymap);
        xkb_context_unref(context);
    }
    /* A keymap with no "Meta" (a platform's own, or a compositor's):
     * xkb_keymap_mod_get_index gives XKB_MOD_INVALID, which WPE shifts by
     * (WebKit patch list). */
    struct xkb_context *context = quiet_context(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
    const char *no_meta = "xkb_keymap { xkb_keycodes { <A> = 38; }; xkb_types { type \"ONE_LEVEL\" { modifiers = none; }; };"
                          " xkb_compat { }; xkb_symbols { key <A> { [ a ] }; }; };";
    struct xkb_keymap *keymap = context ? xkb_keymap_new_from_string(context, no_meta, XKB_KEYMAP_FORMAT_TEXT_V1, 0) : NULL;
    check(keymap != NULL);
    check(keymap && xkb_keymap_mod_get_index(keymap, "Meta") == XKB_MOD_INVALID);
    xkb_keymap_unref(keymap);
    xkb_context_unref(context);
}

/* ---- 3. No environment, no default paths, no Compose file ---- */

static void part_environment(void) {
    /* Everything the library would read, pointed at real data: upstream
     * would compile "evdev", "pc105", "de" from XKB_CONFIG_ROOT. */
    char data[4200];
    snprintf(data, sizeof data, "%s", path_of("test/data"));
    setenv("XKB_CONFIG_ROOT", data, 1);
    setenv("XKB_CONFIG_EXTRA_PATH", data, 1);
    setenv("XKB_CONFIG_VERSIONED_EXTENSIONS_PATH", data, 1);
    setenv("XKB_CONFIG_UNVERSIONED_EXTENSIONS_PATH", data, 1);
    setenv("HOME", data, 1);
    setenv("XDG_CONFIG_HOME", data, 1);
    setenv("XKB_DEFAULT_RULES", "evdev", 1);
    setenv("XKB_DEFAULT_MODEL", "pc105", 1);
    setenv("XKB_DEFAULT_LAYOUT", "de", 1);
    setenv("XKB_DEFAULT_VARIANT", "", 1);
    setenv("XKB_DEFAULT_OPTIONS", "ctrl:nocaps", 1);
    setenv("XKB_LOG_LEVEL", "debug", 1);
    setenv("XKB_LOG_VERBOSITY", "10", 1);
    setenv("XLOCALEDIR", path_of("test/data/locale"), 1);
    setenv("XCOMPOSEFILE", path_of("test/data/locale/en_US.UTF-8/Compose"), 1);

    enum xkb_context_flags flagses[] = {XKB_CONTEXT_NO_FLAGS, XKB_CONTEXT_NO_DEFAULT_INCLUDES, XKB_CONTEXT_NO_SECURE_GETENV};
    for (int f = 0; f < 3; f++) {
        struct xkb_context *context = xkb_context_new(flagses[f]);
        check(context != NULL);
        if (!context)
            continue;
        /* XKB_LOG_LEVEL ignored: the default, errors only. */
        check(xkb_context_get_log_level(context) == XKB_LOG_LEVEL_ERROR);
        check(xkb_context_get_log_verbosity(context) == 0);
        xkb_context_set_log_fn(context, keep_log);
        check(xkb_context_num_include_paths(context) == 0);
        /* No default paths, even asked for (WPE asks, and logs once). */
        check(xkb_context_include_path_append_default(context) == 0);
        check(xkb_context_include_path_reset_defaults(context) == 0);
        check(xkb_context_num_include_paths(context) == 0);
        /* So names compile nothing: neither the environment's nor given. */
        check(xkb_keymap_new_from_names(context, NULL, 0) == NULL);
        struct xkb_rule_names names = {"evdev", "pc105", "us", "", ""};
        check(xkb_keymap_new_from_names(context, &names, 0) == NULL);
        /* Given the same data as an appended path, it compiles; and the
         * XKB_DEFAULT_* are not its names: the default layout is us. */
        check(xkb_context_include_path_append(context, data) == 1);
        check(xkb_context_num_include_paths(context) == 1);
        struct xkb_keymap *keymap = xkb_keymap_new_from_names(context, NULL, 0);
        check(keymap != NULL);
        if (keymap) {
            struct xkb_state *state = xkb_state_new(keymap);
            /* The Y key (21) is y, not German's z; Caps Lock is Caps_Lock,
             * not ctrl:nocaps's Control. */
            check(state && xkb_state_key_get_one_sym(state, 21 + 8) == XKB_KEY_y);
            check(state && xkb_state_key_get_one_sym(state, 58 + 8) == XKB_KEY_Caps_Lock);
            xkb_state_unref(state);
            xkb_keymap_unref(keymap);
        }
        /* No Compose file by locale, from any of the variables. */
        const char *locales[] = {"en_US.UTF-8", "C", "de_DE.UTF-8", ""};
        for (int l = 0; l < 4; l++)
            check(xkb_compose_table_new_from_locale(context, locales[l], XKB_COMPOSE_COMPILE_NO_FLAGS) == NULL);
        /* A Compose file given by the program is read (its locale is kept
         * as given: no locale.alias is read). */
        FILE *compose = fopen(path_of("test/data/locale/en_US.UTF-8/Compose"), "rb");
        check(compose != NULL);
        struct xkb_compose_table *table = compose
            ? xkb_compose_table_new_from_file(context, compose, "en_US.UTF-8", XKB_COMPOSE_FORMAT_TEXT_V1, 0) : NULL;
        if (compose)
            fclose(compose);
        check(table != NULL);
        if (table) {
            struct xkb_compose_state *state = xkb_compose_state_new(table, 0);
            check(state != NULL);
            if (state) {
                xkb_compose_state_feed(state, XKB_KEY_dead_acute);
                xkb_compose_state_feed(state, XKB_KEY_e);
                check(xkb_compose_state_get_status(state) == XKB_COMPOSE_COMPOSED);
                check(xkb_compose_state_get_one_sym(state) == XKB_KEY_eacute);
                xkb_compose_state_unref(state);
            }
            xkb_compose_table_unref(table);
        }
        xkb_context_unref(context);
    }
    const char *variables[] = {"XKB_CONFIG_ROOT", "XKB_CONFIG_EXTRA_PATH", "XKB_CONFIG_VERSIONED_EXTENSIONS_PATH",
        "XKB_CONFIG_UNVERSIONED_EXTENSIONS_PATH", "HOME", "XDG_CONFIG_HOME", "XKB_DEFAULT_RULES", "XKB_DEFAULT_MODEL",
        "XKB_DEFAULT_LAYOUT", "XKB_DEFAULT_VARIANT", "XKB_DEFAULT_OPTIONS", "XKB_LOG_LEVEL", "XKB_LOG_VERBOSITY",
        "XLOCALEDIR", "XCOMPOSEFILE"};
    for (size_t v = 0; v < sizeof variables / sizeof *variables; v++)
        unsetenv(variables[v]);
}

/* ---- 4. Hostile input ---- */

static struct xkb_keymap *compile(struct xkb_context *context, const char *text) {
    return xkb_keymap_new_from_buffer(context, text, strlen(text), XKB_KEYMAP_FORMAT_TEXT_V1, 0);
}

/* A keymap whose three parts are included from FILES. */
static int compiles_with(struct xkb_context *context, const char *keycodes, const char *types, const char *symbols) {
    char text[16384];
    snprintf(text, sizeof text,
             "xkb_keymap { xkb_keycodes { include \"%s\" }; xkb_types { include \"%s\" };"
             " xkb_compat { include \"complete\" }; xkb_symbols { include \"%s\" }; };",
             keycodes, types, symbols);
    clear_log();
    struct xkb_keymap *keymap = compile(context, text);
    int ok = keymap != NULL;
    xkb_keymap_unref(keymap);
    return ok;
}

static void make_dir(const char *name) {
    check(mkdir(path_of(name), 0755) == 0 || errno == EEXIST);
}

static void part_includes(void) {
    struct xkb_context *context = quiet_context(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
    check(context != NULL);
    if (!context)
        return;
    char data[4200];
    snprintf(data, sizeof data, "%s", path_of("test/data"));
    check(xkb_context_include_path_append(context, data) == 1);
    /* By name, through the appended path: compiles. */
    check(compiles_with(context, "evdev", "complete", "pc+us"));

    /* The same files by absolute path, and by %S, %E and %H: refused, and
     * said why. */
    char keycodes[4300], types[4300], symbols[4300];
    snprintf(keycodes, sizeof keycodes, "%s/keycodes/evdev", data);
    snprintf(types, sizeof types, "%s/types/complete", data);
    snprintf(symbols, sizeof symbols, "%s/symbols/pc", data);
    check(!compiles_with(context, keycodes, "complete", "pc+us"));
    check(strstr(last_log, "refused") != NULL);
    check(!compiles_with(context, "evdev", types, "pc+us"));
    check(!compiles_with(context, "evdev", "complete", symbols));
    check(!compiles_with(context, "%S/evdev", "complete", "pc+us"));
    check(strstr(last_log, "refused") != NULL);
    check(!compiles_with(context, "evdev", "%E/complete", "pc+us"));
    check(!compiles_with(context, "evdev", "complete", "pc+%H/us"));
    check(!compiles_with(context, "evdev", "complete", "pc+us+%S/us"));

    /* A rules name given absolute: refused, not the assertion upstream
     * stops on. */
    char rules[4300];
    snprintf(rules, sizeof rules, "%s/rules/evdev", data);
    struct xkb_rule_names names = {rules, "pc105", "us", "", ""};
    check(xkb_keymap_new_from_names(context, &names, 0) == NULL);
    names.rules = "evdev";
    struct xkb_keymap *keymap = xkb_keymap_new_from_names(context, &names, 0);
    check(keymap != NULL);
    xkb_keymap_unref(keymap);

    /* Rules files that include: by name it is read; by absolute path or
     * %S it is left out (so these rules give no keymap). Written in a
     * directory of the test's own, appended too. */
    make_dir("hostile");
    make_dir("hostile/rules");
    make_dir("hostile/symbols");
    check(xkb_context_include_path_append(context, path_of("hostile")) == 1);
    char text[8800];
    check(write_all(path_of("hostile/rules/byname"), "! include evdev\n"));
    snprintf(text, sizeof text, "! include %s/rules/evdev\n", data);
    check(write_all(path_of("hostile/rules/byabsolute"), text));
    check(write_all(path_of("hostile/rules/bypercent"), "! include %S/evdev\n"));
    check(write_all(path_of("hostile/rules/loop"), "! include loop\n"));
    names.rules = "byname";
    keymap = xkb_keymap_new_from_names(context, &names, 0);
    check(keymap != NULL);
    xkb_keymap_unref(keymap);
    const char *refused[] = {"byabsolute", "bypercent", "loop"};
    for (int r = 0; r < 3; r++) {
        names.rules = refused[r];
        clear_log();
        check(xkb_keymap_new_from_names(context, &names, 0) == NULL);
    }

    /* A chain of includes deeper than upstream's limit (15), and one that
     * includes itself: both end, refused. */
    for (int depth = 0; depth < 40; depth++) {
        char name[64];
        snprintf(name, sizeof name, "hostile/symbols/chain%d", depth);
        snprintf(text, sizeof text, "xkb_symbols \"x\" { include \"chain%d(x)\" key <AC01> { [ a ] }; };\n", depth + 1);
        check(write_all(path_of(name), text));
    }
    check(write_all(path_of("hostile/symbols/chain40"), "xkb_symbols \"x\" { key <AC01> { [ a ] }; };\n"));
    check(write_all(path_of("hostile/symbols/self"), "xkb_symbols \"x\" { include \"self(x)\" };\n"));
    check(write_all(path_of("hostile/symbols/ping"), "xkb_symbols \"x\" { include \"pong(x)\" };\n"));
    check(write_all(path_of("hostile/symbols/pong"), "xkb_symbols \"x\" { include \"ping(x)\" };\n"));
    check(compiles_with(context, "evdev", "complete", "chain30(x)"));
    check(!compiles_with(context, "evdev", "complete", "chain0(x)"));
    check(!compiles_with(context, "evdev", "complete", "self(x)"));
    check(!compiles_with(context, "evdev", "complete", "ping(x)"));
    /* A ".." component is refused: the same symbols file compiles inside
     * the appended path and not from outside it (hostile/symbols/../..
     * is the test's own directory). Upstream opens it. */
    const char *outside = "xkb_symbols \"x\" { key <AC01> { [ b ] }; };\n";
    check(write_all(path_of("hostile/symbols/inside"), outside));
    check(write_all(path_of("outside"), outside));
    check(compiles_with(context, "evdev", "complete", "pc+us+inside(x)"));
    check(!compiles_with(context, "evdev", "complete", "pc+us+../../outside(x)"));
    check(strstr(last_log, "refused") != NULL);
    make_dir("hostile/symbols/a");
    check(!compiles_with(context, "evdev", "complete", "pc+us+a/../inside(x)"));
    check(strstr(last_log, "refused") != NULL);
    /* "..inside" is a name, not a ".." component: looked for, not found. */
    check(!compiles_with(context, "evdev", "complete", "pc+us+..inside(x)"));
    check(strstr(last_log, "refused") == NULL);
    xkb_context_unref(context);
}

/* Text of LENGTH bytes made by FILL, compiled: no crash, the time bounded
 * by the boot's minutes. */
static void huge(struct xkb_context *context, size_t length, void (*fill)(char *, size_t)) {
    char *text = malloc(length + 1);
    check(text != NULL);
    if (!text)
        return;
    fill(text, length);
    text[length] = 0;
    struct xkb_keymap *keymap = xkb_keymap_new_from_buffer(context, text, length, XKB_KEYMAP_FORMAT_TEXT_V1, 0);
    check(keymap == NULL);
    xkb_keymap_unref(keymap);
    free(text);
}

static void fill_parens(char *text, size_t length) {
    static const char head[] = "xkb_keymap { xkb_symbols { key <A> { [ a ], actions[Group1] = [ SetMods(modifiers=";
    size_t used = strlen(head);
    memcpy(text, head, used);
    while (used < length)
        text[used++] = '(';
}

static void fill_braces(char *text, size_t length) {
    for (size_t i = 0; i < length; i++)
        text[i] = "xkb_keymap {"[i % 12];
}

static void fill_name(char *text, size_t length) {
    static const char head[] = "xkb_keymap { xkb_keycodes { <";
    size_t used = strlen(head);
    memcpy(text, head, used);
    for (; used < length; used++)
        text[used] = (char)('A' + used % 26);
}

static void fill_string(char *text, size_t length) {
    static const char head[] = "xkb_keymap \"";
    size_t used = strlen(head);
    memcpy(text, head, used);
    for (; used < length; used++)
        text[used] = used % 97 == 0 ? '\\' : 'x';
}

static void fill_junk(char *text, size_t length) {
    for (size_t i = 0; i < length; i++)
        text[i] = (char)(rng() & 0xff);
}

/* Many keys: a keymap that is valid, and large. */
static void part_large(void) {
    struct xkb_context *context = quiet_context(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
    check(context != NULL);
    if (!context)
        return;
    huge(context, 4 << 20, fill_parens);
    huge(context, 4 << 20, fill_braces);
    huge(context, 4 << 20, fill_name);
    huge(context, 4 << 20, fill_string);
    huge(context, 4 << 20, fill_junk);
    /* Found by fuzzing (the patch): a global indicator field upstream
     * does not know stopped the process on an assertion. */
    const char *unknown_led = "xkb_keymap { xkb_keycodes { }; xkb_types { };"
                              " xkb_compat { indicator.foo = 1; indicator.bar = \"x\"; }; xkb_symbols { }; };";
    clear_log();
    struct xkb_keymap *led = compile(context, unknown_led);
    check(strstr(last_log, "for default indicator") != NULL);
    xkb_keymap_unref(led);
    /* 2000 keycodes with 4 levels of 8 keysyms each, and 200 types. */
    size_t room = 8 << 20, used = 0;
    char *text = malloc(room);
    check(text != NULL);
    if (text) {
        used += (size_t)snprintf(text + used, room - used, "xkb_keymap { xkb_keycodes { minimum = 8; maximum = 2100;");
        for (int k = 8; k < 2008; k++)
            used += (size_t)snprintf(text + used, room - used, " <K%d> = %d;", k, k);
        used += (size_t)snprintf(text + used, room - used, " }; xkb_types { virtual_modifiers LevelThree = Mod5;");
        for (int t = 0; t < 200; t++)
            used += (size_t)snprintf(text + used, room - used,
                                     " type \"T%d\" { modifiers = Shift+LevelThree; map[Shift] = Level2;"
                                     " map[LevelThree] = Level3; map[Shift+LevelThree] = Level4; };", t);
        used += (size_t)snprintf(text + used, room - used, " }; xkb_compat { }; xkb_symbols {");
        for (int k = 8; k < 2008 && used < room - 4096; k++) {
            used += (size_t)snprintf(text + used, room - used, " key <K%d> { type = \"T%d\", [", k, k % 200);
            for (int l = 0; l < 4; l++) {
                used += (size_t)snprintf(text + used, room - used, "%s {", l ? "," : "");
                for (int s = 0; s < 8; s++)
                    used += (size_t)snprintf(text + used, room - used, "%sU%04X", s ? "," : "", 0x4e00 + (k * 32 + l * 8 + s) % 20000);
                used += (size_t)snprintf(text + used, room - used, "}");
            }
            used += (size_t)snprintf(text + used, room - used, " ] };");
        }
        used += (size_t)snprintf(text + used, room - used, " }; };");
        check(used < room - 16);
        struct xkb_keymap *keymap = xkb_keymap_new_from_buffer(context, text, used, XKB_KEYMAP_FORMAT_TEXT_V1, 0);
        check(keymap != NULL);
        if (keymap) {
            check(xkb_keymap_max_keycode(keymap) >= 2007);
            const xkb_keysym_t *syms;
            check(xkb_keymap_key_get_syms_by_level(keymap, 1000, 0, 3, &syms) == 8);
            char *written = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
            check(written != NULL && strlen(written) > 400000);
            free(written);
            xkb_keymap_unref(keymap);
        }
        free(text);
    }
    xkb_context_unref(context);
}

/* Fuzzed keymaps: TheTaaJ's own, changed byte by byte, cut short, pieces
 * repeated. Each that compiles is used on every key. */
static void mutate(char *text, size_t *length, size_t room) {
    int edits = 1 + (int)(rng() % 8);
    for (int e = 0; e < edits && *length > 0; e++) {
        size_t at = rng() % *length;
        switch (rng() % 6) {
        case 0:
            text[at] = (char)(rng() & 0xff);
            break;
        case 1:
            text[at] = "{}[]();,=\"<>+!~-%/\\0123456789"[rng() % 30];
            break;
        case 2:
            *length = at;
            break;
        case 3:
            if (*length + 64 < room) {
                memmove(text + at + 8, text + at, *length - at);
                memcpy(text + at, "{[(\"<+%!", 8);
                *length += 8;
            }
            break;
        case 4: {
            size_t from = rng() % *length, size = 1 + rng() % 256;
            if (from + size <= *length && *length + size < room) {
                memmove(text + at + size, text + at, *length - at);
                memmove(text + at, text + (from >= at ? from + size : from), size);
                *length += size;
            }
            break;
        }
        default:
            memmove(text + at, text + at + 1, *length - at - 1);
            (*length)--;
        }
    }
}

static int fuzz_compiled;

static void fuzz_keymaps(int rounds) {
    struct xkb_context *context = quiet_context(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
    check(context != NULL);
    if (!context || layout_count == 0)
        return;
    size_t room = 1 << 20;
    char *text = malloc(room);
    check(text != NULL);
    int survived = 1;
    for (int round = 0; text && round < rounds; round++) {
        const char *base = keymap_texts[round % layout_count];
        if (!base)
            continue;
        size_t length = strlen(base);
        if (length >= room)
            continue;
        memcpy(text, base, length);
        mutate(text, &length, room);
        struct xkb_keymap *keymap = xkb_keymap_new_from_buffer(context, text, length, XKB_KEYMAP_FORMAT_TEXT_V1, 0);
        if (keymap) {
            fuzz_compiled++;
            struct xkb_state *state = xkb_state_new(keymap);
            for (xkb_keycode_t k = 8; state && k < 256; k++) {
                char utf8[64];
                xkb_state_update_key(state, k, XKB_KEY_DOWN);
                xkb_state_key_get_one_sym(state, k);
                xkb_state_key_get_utf8(state, k, utf8, sizeof utf8);
                xkb_state_update_key(state, k, XKB_KEY_UP);
            }
            xkb_state_unref(state);
            char *written = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
            /* What the library writes, it reads back. */
            struct xkb_keymap *again = written ? xkb_keymap_new_from_string(context, written, XKB_KEYMAP_FORMAT_TEXT_V1, 0) : NULL;
            survived &= again != NULL;
            xkb_keymap_unref(again);
            free(written);
            xkb_keymap_unref(keymap);
        }
    }
    check(survived);
    /* Some mutations leave a keymap that compiles, so the rest of the
     * library was reached too. */
    check(fuzz_compiled > rounds / 50);
    free(text);
    xkb_context_unref(context);
}

/* Compose tables: hostile buffers from the program (no include can be
 * in one: part 3 and upstream's compose test). */
static void part_compose(int rounds) {
    struct xkb_context *context = quiet_context(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
    check(context != NULL);
    if (!context)
        return;
    size_t base_length;
    char *base = read_all(path_of("test/data/locale/en_US.UTF-8/Compose"), &base_length);
    check(base != NULL && base_length > 100000);
    /* An include anywhere refuses the whole table, the path never read. */
    const char *includes[] = {"include \"/keymaps/layouts\"\n", "include \"%L\"\n", "include \"%H/.XCompose\"\n",
        "include \"%S/en_US.UTF-8/Compose\"\n", "include \"Compose\"\n", "<a> <b> : \"c\"\ninclude \"x\"\n"};
    for (int i = 0; i < 6; i++) {
        clear_log();
        check(xkb_compose_table_new_from_buffer(context, includes[i], strlen(includes[i]), "C", XKB_COMPOSE_FORMAT_TEXT_V1, 0) == NULL);
        check(strstr(last_log, "not allowed on TheTaaJ") != NULL);
    }
    /* Sequences longer than upstream's 10, a huge string, many entries. */
    char line[20000];
    int used = 0;
    for (int i = 0; i < 40; i++)
        used += snprintf(line + used, sizeof line - (size_t)used, "<a> ");
    snprintf(line + used, sizeof line - (size_t)used, ": \"x\"\n");
    struct xkb_compose_table *table = xkb_compose_table_new_from_buffer(context, line, strlen(line), "C", XKB_COMPOSE_FORMAT_TEXT_V1, 0);
    xkb_compose_table_unref(table);
    memset(line, 'x', sizeof line - 1);
    memcpy(line, "<a> <b> : \"", 11);
    line[sizeof line - 3] = '"';
    line[sizeof line - 2] = '\n';
    line[sizeof line - 1] = 0;
    table = xkb_compose_table_new_from_buffer(context, line, strlen(line), "C", XKB_COMPOSE_FORMAT_TEXT_V1, 0);
    xkb_compose_table_unref(table);
    size_t room = 4 << 20;
    char *many = malloc(room);
    check(many != NULL);
    if (many) {
        size_t length = 0;
        for (unsigned i = 0; length < room - 100; i++)
            length += (size_t)snprintf(many + length, room - length, "<U%04X> <U%04X> <U%04X> : \"%u\"\n",
                                       0x4e00 + i % 5000, 0x4e00 + (i / 5000) % 5000, 0x3040 + i % 80, i);
        table = xkb_compose_table_new_from_buffer(context, many, length, "C", XKB_COMPOSE_FORMAT_TEXT_V1, 0);
        check(table != NULL);
        xkb_compose_table_unref(table);
    }
    /* Fuzzed: upstream's own Compose file, changed. */
    size_t fuzz_room = base_length + (1 << 16);
    char *text = base ? malloc(fuzz_room) : NULL;
    int made = 0;
    for (int round = 0; text && round < rounds; round++) {
        size_t start = rng() % (base_length - 4096), length = 4096 + rng() % 60000;
        if (start + length > base_length)
            length = base_length - start;
        memcpy(text, base + start, length);
        mutate(text, &length, fuzz_room);
        table = xkb_compose_table_new_from_buffer(context, text, length, "C", XKB_COMPOSE_FORMAT_TEXT_V1, 0);
        if (table) {
            made++;
            struct xkb_compose_state *state = xkb_compose_state_new(table, 0);
            for (int k = 0; state && k < 200; k++) {
                char utf8[64];
                xkb_compose_state_feed(state, rng() % 2 ? XKB_KEY_dead_acute + rng() % 20 : 0x20 + rng() % 0x5f);
                xkb_compose_state_get_utf8(state, utf8, sizeof utf8);
            }
            xkb_compose_state_unref(state);
            struct xkb_compose_table_iterator *entries = xkb_compose_table_iterator_new(table);
            while (entries && xkb_compose_table_iterator_next(entries))
                ;
            xkb_compose_table_iterator_free(entries);
            xkb_compose_table_unref(table);
        }
    }
    check(made > rounds / 4);
    free(text);
    free(many);
    free(base);
    xkb_context_unref(context);
}

/* ---- 5. Threads ---- */

static void *thread_work(void *argument) {
    intptr_t which = (intptr_t)argument;
    struct xkb_context *context = xkb_context_new(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
    intptr_t wrong = context == NULL;
    if (context)
        xkb_context_set_log_fn(context, drop_log);
    for (int round = 0; context && round < 20; round++) {
        int layout = (int)((which * 5 + round) % layout_count);
        struct xkb_keymap *keymap = keymap_texts[layout]
            ? xkb_keymap_new_from_string(context, keymap_texts[layout], XKB_KEYMAP_FORMAT_TEXT_V1, 0) : NULL;
        if (!keymap) {
            wrong++;
            continue;
        }
        int count;
        struct answer *answers = read_answers(layout_names[layout], &count);
        xkb_mod_mask_t shift = bit(keymap, XKB_MOD_NAME_SHIFT), lock = bit(keymap, XKB_MOD_NAME_CAPS), mod5 = bit(keymap, "Mod5");
        for (int a = 0; answers && a < count; a++) {
            struct xkb_state *state = xkb_state_new(keymap);
            if (!state) {
                wrong++;
                continue;
            }
            xkb_state_update_mask(state, (answers[a].shift ? shift : 0) | (answers[a].altgr ? mod5 : 0), 0,
                                  answers[a].lock ? lock : 0, 0, 0, 0);
            wrong += !gives(state, &answers[a]);
            xkb_state_unref(state);
        }
        wrong += answers == NULL;
        free(answers);
        xkb_keymap_unref(keymap);
    }
    xkb_context_unref(context);
    return (void *)wrong;
}

static void part_threads(void) {
    if (!check(layout_count > 0))
        return;
    pthread_t threads[4];
    int started = 0;
    for (intptr_t t = 0; t < 4; t++)
        started += pthread_create(&threads[started], NULL, thread_work, (void *)t) == 0;
    check(started == 4);
    intptr_t wrong = 0;
    for (int t = 0; t < started; t++) {
        void *result;
        pthread_join(threads[t], &result);
        wrong += (intptr_t)result;
    }
    check(wrong == 0);
}

/* ---- 6. Upstream's tests ---- */

#ifndef XKB_TEST_HOST
/* Upstream's tests that apply, with the test patch (compose, buffercomp
 * and rulescomp: what they asked of the environment and of %-includes
 * turned into refusals). Not run: context, log, rules-file-includes and
 * extensions-directories, which test the environment and the default
 * paths themselves (part 3 tests them gone); symbols-leak-test (Python);
 * the X11, Wayland, registry and tools tests (not built). */
static const char *const upstream_tests[] = {"keysym", "keysym-unicode", "keymap", "filecomp", "rules-file", "stringcomp",
    "buffercomp", "introspection", "atom", "utf8", "state", "keyseq", "rulescomp", "merge-modes", "compose", "utils",
    "messages", "modifiers"};

static int run_upstream(const char *test) {
    char path[128], srcdir[4200];
    snprintf(path, sizeof path, "./upstream/test-%s", test);
    snprintf(srcdir, sizeof srcdir, "top_srcdir=%s", here);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, "upstream.out", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    posix_spawn_file_actions_adddup2(&actions, 1, 2);
    char *args[] = {path, NULL};
    char *env[] = {srcdir, "top_builddir=.", NULL};
    pid_t child;
    int started = posix_spawn(&child, path, &actions, NULL, args, env) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    int status;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

static void show_output(void) {
    FILE *f = fopen("upstream.out", "r");
    if (!f)
        return;
    char line[512];
    long lines = 0, total = 0;
    while (fgets(line, sizeof line, f))
        total++;
    rewind(f);
    while (fgets(line, sizeof line, f))
        if (++lines > total - 30)
            printf("  | %s", line);
    fclose(f);
}

static void part_upstream(void) {
    for (size_t i = 0; i < sizeof upstream_tests / sizeof *upstream_tests; i++) {
        int status = run_upstream(upstream_tests[i]);
        if (!check(status == 0)) {
            printf("  upstream test-%s: %d\n", upstream_tests[i], status);
            show_output();
        }
    }
}
#endif

int main(void) {
    port_start();
    if (!getcwd(here, sizeof here)) {
        check(!"getcwd");
        return port_done();
    }
    if (strcmp(here, "/") == 0)
        here[0] = 0;
    part_keymaps();
    part_wpe();
    part_environment();
    part_includes();
    part_large();
    fuzz_keymaps(FUZZ_ROUNDS);
    part_compose(FUZZ_ROUNDS / 10);
    part_threads();
#ifndef XKB_TEST_HOST
    part_upstream();
#endif
    for (int i = 0; i < layout_count; i++)
        free(keymap_texts[i]);
    return port_done();
}
