/* taaj/ui.h - TheTaaJ's window toolkit for C programs (K275,
 * k275-capi-1): libtaajui, the gui crate's widgets under C names.
 *
 * Link with libtaajui.a before libc.a (the Makefile's TAAJUI_LDLIBS):
 *     clang $(TAAJ_CFLAGS) -c app.c && ld.lld $(TAAJ_LDFLAGS) app.o \
 *         build/c/libtaajui.a build/c/libc.a -o app
 * The program needs "windows" in its manifest (uses windows) - and
 * nothing more to open and save files the user picks (1.2, "Files the
 * user picks" below).
 *
 * The shape is GTK's - an app, windows, widgets in boxes, signals with a
 * user-data pointer, timers - but the widgets are TheTaaJ's own
 * (gui::widgets, gui::toolkit): they look and behave as the Rust
 * programs' do, the theme (dark, light, high contrast) included.
 *
 * ---- Handles and ownership ------------------------------------------
 *
 * - Every object is an opaque handle: taaj_ui_app *, taaj_ui_widget *
 *   (windows are widgets too), taaj_ui_canvas *. A handle is NOT a
 *   memory address: never dereference it, never free() it. Each carries
 *   a generation, so a handle used after its object is destroyed is
 *   found out (TAAJ_UI_ESTALE) - never memory read after it was freed.
 * - One app at a time per process; every widget belongs to it, and
 *   taaj_ui_app_destroy destroys everything left.
 * - A widget made by taaj_ui_*_new is the caller's until it is added to
 *   a container (taaj_ui_box_add, taaj_ui_scroll_set_child,
 *   taaj_ui_window_set_child): the container then owns it, and
 *   destroying the container destroys it. A widget is in at most one
 *   container (adding it to a second is TAAJ_UI_EBUSY).
 * - taaj_ui_widget_destroy destroys a widget and everything inside it,
 *   taking it out of its container first. A window's close box destroys
 *   the window unless a TAAJ_UI_SIGNAL_CLOSE handler is connected (the
 *   handler then decides). taaj_ui_app_run returns when no window is
 *   left, or after taaj_ui_app_quit.
 * - Strings given are copied (UTF-8, ended by a 0; a broken byte reads
 *   as U+FFFD); the library keeps no pointer the caller gave it, except
 *   user_data, which it only passes back. Strings asked for are copied
 *   into the caller's buffer, snprintf's way: the whole length is
 *   returned, at most size - 1 bytes and a 0 are written (cut at a
 *   character's edge), and a NULL buffer with size 0 asks the length.
 * - A taaj_ui_canvas * is valid only inside the TAAJ_UI_SIGNAL_DRAW
 *   handler it was given to (ESTALE after).
 * - Nothing here is freed by the caller: there are no allocations to
 *   give back but the objects, each with its destroy.
 *
 * ---- Errors -----------------------------------------------------------
 *
 * Calls that can fail return an int: 0 (or a count, or a length), or a
 * negative TAAJ_UI_E* code; calls that make an object return NULL on
 * failure and leave the reason for taaj_ui_last_error(). No call crashes
 * on a NULL, a stale handle, a handle of the wrong kind or an index out
 * of range: each is an error code. A NULL where a string or buffer is
 * wanted is TAAJ_UI_EINVAL; a pointer that is not NULL but not memory
 * the caller owns cannot be checked by anyone, and is the caller's bug.
 * The library is written to have no panics on these paths; if one
 * happened anyway (a bug in it), the program is ended at once (abort)
 * with "[taajui] panic: ..." on standard error and "libtaajui panic:
 * ..." in the system log - it never unwinds into C. Out of memory ends
 * the program the same way.
 *
 * ---- Threads ----------------------------------------------------------
 *
 * One thread: the one that made the app makes every call. A call made
 * while another is in progress (from another thread) returns
 * TAAJ_UI_EBUSY rather than touching the state twice. Handlers run on
 * the app's thread, between events, with nothing held: a handler may
 * make any call - change labels, add widgets, destroy widgets (its own
 * too), add timers - except run the loop again or destroy the app
 * (TAAJ_UI_EBUSY). */
#ifndef _TAAJ_UI_H
#define _TAAJ_UI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The interface's version: TAAJ_UI_VERSION_MAJOR changes when something
 * is taken away or changed, MINOR when something is added. The library
 * says its own with taaj_ui_version(). */
#define TAAJ_UI_VERSION_MAJOR 1
#define TAAJ_UI_VERSION_MINOR 4 /* 1.1: copy and paste (k275-capi-2); 1.2: the file chooser (k275-chooser-1);
                                 * 1.3: the theme (k275-theme-1); 1.4: more widgets (widgets-1) */

typedef struct taaj_ui_app taaj_ui_app;
typedef struct taaj_ui_widget taaj_ui_widget;
typedef struct taaj_ui_canvas taaj_ui_canvas;

#define TAAJ_UI_OK 0
#define TAAJ_UI_EINVAL (-1)    /* a NULL, or an argument out of its range */
#define TAAJ_UI_ESTALE (-2)    /* a handle destroyed, or never made */
#define TAAJ_UI_EKIND (-3)     /* a widget of another kind than the call is for */
#define TAAJ_UI_EBUSY (-4)     /* in a container already; an app already; a call in progress */
#define TAAJ_UI_ENOWINDOW (-5) /* the display did not open the window (no "windows") */
#define TAAJ_UI_ERANGE (-6)    /* an index past the end, or more than a limit */
#define TAAJ_UI_ENONE (-7)     /* nothing to answer: no copy asked, or no paste being handled (1.1);
                                * no picked save to say done (1.2) */

#define TAAJ_UI_TEXT_MAX 65536 /* bytes of one string given, the 0 not counted */
#define TAAJ_UI_ITEMS_MAX 4096 /* rows of a list */
#define TAAJ_UI_OBJECTS_MAX 4096 /* widgets and canvases alive at once */
#define TAAJ_UI_TIMERS_MAX 64
#define TAAJ_UI_WINDOWS_MAX 8

/* (major << 16) | minor, of the library linked. */
uint32_t taaj_ui_version(void);
/* The reason the last call that returned NULL failed (TAAJ_UI_E*). */
int taaj_ui_last_error(void);
/* An error's words ("a handle destroyed, or never made"); static. */
const char *taaj_ui_strerror(int error);

/* ---- The app and its loop --------------------------------------------- */

/* The app: NULL with TAAJ_UI_EBUSY if one is already made. */
taaj_ui_app *taaj_ui_app_new(const char *name);
/* Runs the loop - draws what changed, waits, hands out events and timers
 * - until no window is left or taaj_ui_app_quit. 0, or an error. */
int taaj_ui_app_run(taaj_ui_app *app);
/* One turn of the loop, waiting at most timeout_ms for something (-1:
 * as long as it takes; 0: only looks). 1 when something was handled, 0
 * when the time ran out, or an error. */
int taaj_ui_app_iterate(taaj_ui_app *app, int timeout_ms);
/* taaj_ui_app_run returns after the turn in progress. */
int taaj_ui_app_quit(taaj_ui_app *app);
/* Destroys every window, widget and timer, and the app. Not from a
 * handler (TAAJ_UI_EBUSY). */
int taaj_ui_app_destroy(taaj_ui_app *app);

/* ---- Signals ------------------------------------------------------------ */

enum taaj_ui_signal {
    TAAJ_UI_SIGNAL_CLICKED = 1,  /* button: clicked, or Enter/space with the focus; 1.4: a toolbar's
                                  * button (event->index) */
    TAAJ_UI_SIGNAL_TOGGLED = 2,  /* check box: event->checked is the new state */
    TAAJ_UI_SIGNAL_CHANGED = 3,  /* entry, text view: the text changed; 1.4: a split pane's divider moved,
                                  * a slider's or spin box's value, a date picker's date, a colour
                                  * picker's colour */
    TAAJ_UI_SIGNAL_ACTIVATE = 4, /* entry: Enter; list: a row chosen (event->index); 1.4: a menu
                                  * bar's, menu's or dialog's choice (event->index) */
    TAAJ_UI_SIGNAL_SELECTED = 5, /* list: the selected row moved (event->index); 1.4: a drop-down,
                                  * radio buttons, tabs: the user's choice (event->index) */
    TAAJ_UI_SIGNAL_DRAW = 6,     /* drawing area: draw on event->canvas */
    TAAJ_UI_SIGNAL_POINTER = 7,  /* drawing area: x, y (its own), buttons, clicks (wheel) */
    TAAJ_UI_SIGNAL_KEY = 8,      /* drawing area with the focus; a window: a key nothing took */
    TAAJ_UI_SIGNAL_CLOSE = 9,    /* window: the close box - the handler decides */
    TAAJ_UI_SIGNAL_DESTROY = 10, /* any: destroyed (the handle is already stale) - free user_data */
    /* Window only, 1.1 - see "Copy and paste" below: */
    TAAJ_UI_SIGNAL_COPY = 11,    /* Ctrl+Shift+C, no entry or text view focused: answer, or not */
    TAAJ_UI_SIGNAL_CUT = 12,     /* Ctrl+Shift+X, the same; the program takes the text out itself */
    TAAJ_UI_SIGNAL_PASTE = 13,   /* Ctrl+Shift+V or a drop, no entry or text view focused: read it */
    /* Window only, 1.3 - see "The theme" below: */
    TAAJ_UI_SIGNAL_THEME = 14,   /* the theme changed (light, dark, high contrast): read it again */
};

/* Special keys, in event->key (else a Unicode character). */
#define TAAJ_UI_KEY_ENTER 0x110001u
#define TAAJ_UI_KEY_BACKSPACE 0x110002u
#define TAAJ_UI_KEY_DELETE 0x110003u
#define TAAJ_UI_KEY_TAB 0x110004u
#define TAAJ_UI_KEY_UP 0x110005u
#define TAAJ_UI_KEY_DOWN 0x110006u
#define TAAJ_UI_KEY_LEFT 0x110007u
#define TAAJ_UI_KEY_RIGHT 0x110008u
#define TAAJ_UI_KEY_HOME 0x110009u
#define TAAJ_UI_KEY_END 0x11000Au
#define TAAJ_UI_KEY_PAGE_UP 0x11000Bu
#define TAAJ_UI_KEY_PAGE_DOWN 0x11000Cu
#define TAAJ_UI_KEY_ESCAPE 0x11000Du
#define TAAJ_UI_MOD_SHIFT 1u
#define TAAJ_UI_MOD_CONTROL 2u /* key is then the letter, lower case */

#define TAAJ_UI_BUTTON_LEFT 1u
#define TAAJ_UI_BUTTON_RIGHT 2u
#define TAAJ_UI_BUTTON_MIDDLE 4u

/* What happened. Every field is set: 0 (or -1 for index, NULL for
 * canvas) where the signal does not use it. Valid during the handler. */
struct taaj_ui_event {
    int32_t signal;           /* enum taaj_ui_signal */
    int32_t index;            /* a list's row */
    int32_t x, y;             /* POINTER: from the drawing area's top-left */
    uint32_t buttons;         /* POINTER: TAAJ_UI_BUTTON_* held */
    int32_t clicks;           /* POINTER: the wheel (positive: away from the user) */
    uint32_t key;             /* KEY: a character or TAAJ_UI_KEY_* */
    uint32_t modifiers;       /* KEY: TAAJ_UI_MOD_* */
    int32_t checked;          /* TOGGLED: 1 or 0 */
    uint32_t width, height;   /* DRAW: the canvas's size */
    taaj_ui_canvas *canvas;   /* DRAW */
};

typedef void (*taaj_ui_callback)(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *user_data);

/* Calls `callback` with `user_data` when `signal` happens to `widget`.
 * A positive id (for taaj_ui_signal_disconnect), or an error
 * (TAAJ_UI_EKIND: a signal this widget never sends). Handlers of one
 * signal run in the order connected. */
int taaj_ui_signal_connect(taaj_ui_widget *widget, int signal, taaj_ui_callback callback, void *user_data);
int taaj_ui_signal_disconnect(taaj_ui_widget *widget, int id);

/* ---- Timers ------------------------------------------------------------- */

/* Returns nonzero to run again `interval_ms` later, 0 to stop. */
typedef int (*taaj_ui_timer_callback)(void *user_data);
/* A positive id, or an error. At least 1 ms; the loop runs it when due
 * (never early; late by what the loop was doing). */
int taaj_ui_timer_add(taaj_ui_app *app, uint32_t interval_ms, taaj_ui_timer_callback callback, void *user_data);
int taaj_ui_timer_remove(taaj_ui_app *app, int id);

/* ---- Every widget ------------------------------------------------------- */

int taaj_ui_widget_destroy(taaj_ui_widget *widget);
/* Not smaller than this (0: its own size). */
int taaj_ui_widget_set_size_request(taaj_ui_widget *widget, uint32_t width, uint32_t height);
/* Keyboard focus to this widget (one that takes keys: entry, button,
 * check box, list, text view, a focusable drawing area). Tab and
 * Shift+Tab move it among them, in the order they were added. */
int taaj_ui_widget_grab_focus(taaj_ui_widget *widget);
/* 1 if it has the focus in its window, 0 if not. */
int taaj_ui_widget_has_focus(taaj_ui_widget *widget);
/* Where it is, in its window (after the window was first drawn). */
int taaj_ui_widget_get_rect(taaj_ui_widget *widget, int32_t *x, int32_t *y, uint32_t *width, uint32_t *height);

/* ---- Windows -------------------------------------------------------------- */

/* A window `width` x `height` (each 1 to 2048), titled `title`. NULL with
 * TAAJ_UI_ENOWINDOW when the display does not open it. */
taaj_ui_widget *taaj_ui_window_new(taaj_ui_app *app, const char *title, uint32_t width, uint32_t height);
int taaj_ui_window_set_title(taaj_ui_widget *window, const char *title);
/* The one widget filling the window (a box, usually); the window owns it. */
int taaj_ui_window_set_child(taaj_ui_widget *window, taaj_ui_widget *child);

/* ---- Layout: boxes and a scroll area -------------------------------------- */

/* Children one under another (vertical, 1) or side by side (0),
 * `spacing` pixels apart, inside a margin of `margin`. */
taaj_ui_widget *taaj_ui_box_new(taaj_ui_app *app, int vertical, uint32_t spacing, uint32_t margin);
/* Added after the others; `expand`: takes a share of the room left over
 * (else only its own size). The box owns it. */
int taaj_ui_box_add(taaj_ui_widget *box, taaj_ui_widget *child, int expand);

/* One child, taller than the area if need be, scrolled by the wheel and
 * the bar at its right. The area owns it. */
taaj_ui_widget *taaj_ui_scroll_new(taaj_ui_app *app);
int taaj_ui_scroll_set_child(taaj_ui_widget *scroll, taaj_ui_widget *child);

/* ---- Widgets ---------------------------------------------------------------- */

taaj_ui_widget *taaj_ui_label_new(taaj_ui_app *app, const char *text);
int taaj_ui_label_set_text(taaj_ui_widget *label, const char *text);

taaj_ui_widget *taaj_ui_button_new(taaj_ui_app *app, const char *label);
int taaj_ui_button_set_label(taaj_ui_widget *button, const char *label);

/* One line of text, at most `max` characters (1 to TAAJ_UI_TEXT_MAX). */
taaj_ui_widget *taaj_ui_entry_new(taaj_ui_app *app, uint32_t max);
int taaj_ui_entry_set_text(taaj_ui_widget *entry, const char *text);
/* The length in bytes; the text into buffer (snprintf's way). */
int taaj_ui_entry_get_text(taaj_ui_widget *entry, char *buffer, size_t size);
/* A password entry (1.4), or a plain one again (0): its characters drawn
 * as dots, its selection never copied or cut (Ctrl+Shift+C and X do
 * nothing there), a screen reader told only how many there are
 * ("password field, 6 characters"), and its characters zeroed in the
 * library's memory when replaced, cleared (set_text "") or destroyed,
 * and the library's own copies (of a set_text's string, of a paste)
 * zeroed too. taaj_ui_entry_get_text gives the text into the caller's
 * buffer, and keeps no copy: the caller wipes that buffer when done (explicit_bzero
 * or a volatile loop - memset may be left out by the compiler).
 * taaj_ui_entry_show_password(entry, 1) shows the text itself (a "show"
 * toggle; off at first), still never copied nor said. */
int taaj_ui_entry_set_password(taaj_ui_widget *entry, int on);
int taaj_ui_entry_show_password(taaj_ui_widget *entry, int show);

taaj_ui_widget *taaj_ui_check_new(taaj_ui_app *app, const char *label, int checked);
int taaj_ui_check_set(taaj_ui_widget *check, int checked);
/* 1 or 0. */
int taaj_ui_check_get(taaj_ui_widget *check);

/* Rows of text, one selected; Up, Down, Page Up and Down, Home, End,
 * Enter; a click selects, a click on the selected row activates it. */
taaj_ui_widget *taaj_ui_list_new(taaj_ui_app *app);
/* The new row's index. */
int taaj_ui_list_append(taaj_ui_widget *list, const char *text);
int taaj_ui_list_set(taaj_ui_widget *list, int index, const char *text);
int taaj_ui_list_remove(taaj_ui_widget *list, int index);
int taaj_ui_list_clear(taaj_ui_widget *list);
int taaj_ui_list_count(taaj_ui_widget *list);
/* The selected row, or -1 if none. */
int taaj_ui_list_selected(taaj_ui_widget *list);
/* Selects it (no SELECTED signal: the program did it). */
int taaj_ui_list_select(taaj_ui_widget *list, int index);
int taaj_ui_list_get(taaj_ui_widget *list, int index, char *buffer, size_t size);

/* Lines of text to edit: the arrows, Home, End, Page Up and Down,
 * Enter, Backspace, Delete; the wheel scrolls. Tab moves the focus.
 * Shift with a move selects, Ctrl+A selects everything (1.1); typing
 * replaces the selection. An entry selects the same way. */
taaj_ui_widget *taaj_ui_text_new(taaj_ui_app *app);
int taaj_ui_text_set_text(taaj_ui_widget *text, const char *utf8);
int taaj_ui_text_get_text(taaj_ui_widget *text, char *buffer, size_t size);

/* ---- Copy and paste (1.1, k275-capi-2) ------------------------------------
 *
 * The display holds the clipboard, and text moves only on the user's
 * keys (taaj/window.h's rule): a program can neither fill it nor read it
 * when it likes. Ctrl+Shift+C, X and V go to the window with the focus:
 *
 * - An entry or a text view with the focus answers by itself: a copy
 *   hands the display its selection (nothing selected: no answer, and
 *   the paste after it gives what was copied before); a cut does the
 *   same and takes the selection out (TAAJ_UI_SIGNAL_CHANGED); a paste
 *   puts the text in at the cursor, over the selection (an entry takes
 *   one line: a line end or a tab is a space, other control characters
 *   are left out; the entry's max and TAAJ_UI_TEXT_MAX are kept).
 * - Any other focus (a list, a button, a drawing area, none): the
 *   window's TAAJ_UI_SIGNAL_COPY, _CUT or _PASTE handlers are called -
 *   connect them to the window. A copy or cut is answered with
 *   taaj_ui_clipboard_offer_text from inside a COPY or CUT handler,
 *   once (or not at all: nothing selected); a paste is read with
 *   taaj_ui_clipboard_paste_text from inside a PASTE handler, by every
 *   handler of it. After the handlers both are over: an offer or a read
 *   then is TAAJ_UI_ENONE - there is no "read the clipboard now". */

/* Answers the copy or cut being handled with `utf8` (a string ended by
 * 0, at most TAAJ_UI_TEXT_MAX bytes; the empty string is an empty
 * selection). The bytes the display took - all of it, or cut at a
 * character's edge to 65536 - or TAAJ_UI_ENONE (not in a COPY or CUT
 * handler, or answered already), TAAJ_UI_ENOWINDOW (the display did not
 * take it: it has gone - the ask stays open, so it may be tried again),
 * TAAJ_UI_EKIND (not a window), TAAJ_UI_EINVAL, TAAJ_UI_ESTALE,
 * TAAJ_UI_ERANGE. The text is copied: free it when the call returns. */
int taaj_ui_clipboard_offer_text(taaj_ui_widget *window, const char *utf8);
/* The paste being handled, snprintf's way (NULL and 0 ask its length):
 * UTF-8 - a broken byte read as U+FFFD (three bytes: so a paste of 65536
 * broken bytes reads longer), a 0 byte left out. TAAJ_UI_ENONE outside a
 * PASTE handler. */
int taaj_ui_clipboard_paste_text(taaj_ui_widget *window, char *buffer, size_t size);

/* ---- Files the user picks (1.2, k275-chooser-1) ----------------------------
 *
 * The program asks; the system's file chooser opens a window of its own,
 * where the user - and only the user - picks a file; the program is given
 * that one file, open, as a file descriptor, and nothing else: no path,
 * no folder, no file service (taaj/window.h's chooser, K279's powerbox).
 * So a program that only opens and saves what the user picks needs no
 * "files" in its manifest.
 *
 * - One choice at a time per window: asked with taaj_ui_choose_open or
 *   _save, answered by its callback, called exactly once - with the
 *   user's pick, or CANCELLED, FAILED or REFUSED; and CANCELLED, from
 *   taaj_ui_widget_destroy or taaj_ui_app_destroy, if the window goes
 *   first (the window handle is then stale: use user_data, free it).
 *   The callback runs as a handler does: it may make any call, ask the
 *   next choice too.
 * - A pick brings `fd`, a descriptor of the C library's, which the
 *   program owns and closes: for an open, read-only, at the file's
 *   start; for a save, write-only, empty - the file is written aside
 *   ("NAME.saving") and put in place of the one picked, at once and
 *   whole, by taaj_ui_choose_done(window, 1) after the writing (close
 *   or fflush first), or left as it was by taaj_ui_choose_done(window,
 *   0), or by the window closing first. A save picked is the window's
 *   choice until then (another is TAAJ_UI_EBUSY). `name` is the file's
 *   name - a plain name, never a path - valid during the callback.
 * - Otherwise `fd` is -1 and `name` "". */

#define TAAJ_UI_CHOSEN_PICKED 0    /* fd is the file, name its name */
#define TAAJ_UI_CHOSEN_CANCELLED 1 /* the user closed the chooser; or the window went first */
#define TAAJ_UI_CHOSEN_FAILED 2    /* the file could not be opened (or the chooser ended) */
#define TAAJ_UI_CHOSEN_REFUSED 3   /* the display said no: no chooser, or one open for the window */

typedef void (*taaj_ui_chosen_callback)(taaj_ui_widget *window, int status, int fd, const char *name, void *user_data);

/* Asks the user for a file to open. `title` names the chooser's window
 * (NULL: none; cut at a character's edge to 48 bytes). 0, or
 * TAAJ_UI_EBUSY (a choice of the window's is open), TAAJ_UI_EINVAL (a
 * NULL callback or window), TAAJ_UI_EKIND (not a window),
 * TAAJ_UI_ESTALE, TAAJ_UI_ENOWINDOW (the display has gone). */
int taaj_ui_choose_open(taaj_ui_widget *window, const char *title, taaj_ui_chosen_callback callback, void *user_data);
/* Asks the user where to save, `suggested` offered as the name: a plain
 * name - 1 to 64 bytes, no '/', no control character, not "." or "..",
 * not ending in ".saving" (else TAAJ_UI_EINVAL; it is never cut). Where
 * it goes is the user's choice. Errors as taaj_ui_choose_open's. */
int taaj_ui_choose_save(taaj_ui_widget *window, const char *title, const char *suggested, taaj_ui_chosen_callback callback, void *user_data);
/* The picked save is written (`kept` nonzero: put in place of the file
 * picked) or given up (0). 0, or TAAJ_UI_ENONE (no picked save waits:
 * an open's, a save not picked, or said already), TAAJ_UI_EKIND,
 * TAAJ_UI_EINVAL, TAAJ_UI_ESTALE, TAAJ_UI_ENOWINDOW. */
int taaj_ui_choose_done(taaj_ui_widget *window, int kept);

/* ---- The theme (1.3, k275-theme-1) -----------------------------------------
 *
 * The user picks dark, light or high contrast, and may switch while a
 * program runs; libtaajui's own widgets follow by themselves. A program
 * that draws (a drawing area) or keeps colours of its own asks the theme
 * by *role* - what a colour is for - never by value:
 *
 * - A role's number never changes and is never reused; new roles are
 *   added after the last. What colour a role is changes with the theme
 *   and may change between versions; what it is for does not.
 * - In every theme each of these is at least 4.5:1 (WCAG AA): TEXT on
 *   WINDOW and on TEXT_SELECTION, BUTTON_TEXT on BUTTON and
 *   BUTTON_PRESSED, SELECTION_TEXT on SELECTION and SELECTION_UNFOCUSED.
 * - A library older than the header (a shared libtaajui.so.1 of an
 *   earlier 1.x) answers TAAJ_UI_ERANGE for a role it does not know:
 *   roles below taaj_ui_theme_colors() are always there. Each role added
 *   after 1.3 names here the older role to ask instead (its fallback).
 * - An unknown role is TAAJ_UI_ERANGE here but TAAJ_UI_EINVAL from
 *   taaj_ui_canvas_set_theme_color, which answered so since 1.0 and
 *   keeps it (changing it would change the ABI): test for "< 0".
 * - The theme is the window's: a call takes the window or any widget in
 *   it. A widget in no window yet is TAAJ_UI_EINVAL.
 * - When the theme changes, the window's TAAJ_UI_SIGNAL_THEME handlers
 *   run, once per change, after its widgets were redrawn and its drawing
 *   areas' DRAW handlers asked again: a handler is for what the program
 *   keeps itself (a colour it read, a picture it made). A window starts
 *   dark; when the user's theme is another, the display says so at once,
 *   so the first THEME may come in the first turns of the loop. */

#define TAAJ_UI_COLOR_WINDOW 0              /* a window's background, behind what is drawn */
#define TAAJ_UI_COLOR_PANEL 0               /* the same (1.0's name) */
#define TAAJ_UI_COLOR_TEXT 1                /* text on WINDOW */
#define TAAJ_UI_COLOR_ACCENT 2              /* the system's colour: a cursor, a mark, a highlight */
#define TAAJ_UI_COLOR_BUTTON 3              /* a button's face (1.3, as every role below) */
#define TAAJ_UI_COLOR_BUTTON_PRESSED 4      /* a button's face while pressed */
#define TAAJ_UI_COLOR_BUTTON_TEXT 5         /* text on BUTTON and BUTTON_PRESSED */
#define TAAJ_UI_COLOR_EDGE 6                /* the edge of a field, button, check box without the focus */
#define TAAJ_UI_COLOR_FOCUS 7               /* the edge of what has the keyboard's focus */
#define TAAJ_UI_COLOR_SELECTION 8           /* a selected row of a list with the focus */
#define TAAJ_UI_COLOR_SELECTION_TEXT 9      /* text on SELECTION and SELECTION_UNFOCUSED */
#define TAAJ_UI_COLOR_SELECTION_UNFOCUSED 10 /* a selected row of a list without the focus */
#define TAAJ_UI_COLOR_TEXT_SELECTION 11     /* behind selected text in an entry or text view (text stays TEXT) */
#define TAAJ_UI_COLOR_BORDER 12             /* a line between parts; a scroll bar's track */
#define TAAJ_UI_COLOR_ALERT 13              /* something wrong or dangerous: a close box, an attention mark */
#define TAAJ_UI_COLOR_COUNT 14              /* roles in this header */

/* The role's colour in the theme of `widget`'s window, as 0xRRGGBB in
 * *rgb. 0, or TAAJ_UI_EINVAL (a NULL; a widget in no window), _ESTALE,
 * _EKIND (a canvas), _ERANGE (a role this library does not know). */
int taaj_ui_theme_color(taaj_ui_widget *widget, int role, uint32_t *rgb);
/* How many roles the library linked knows (TAAJ_UI_COLOR_COUNT of the
 * header it was built with; 14 in 1.3). */
int taaj_ui_theme_colors(void);

#define TAAJ_UI_METRIC_TEXT_HEIGHT 0 /* a line of text's height */
#define TAAJ_UI_METRIC_CELL_WIDTH 1  /* one character's advance */
#define TAAJ_UI_METRIC_LINE_HEIGHT 2 /* a text view's line, top to top */
#define TAAJ_UI_METRIC_LIST_ROW 3    /* a list's row */
#define TAAJ_UI_METRIC_SCROLL_BAR 4  /* a scroll bar's width */
#define TAAJ_UI_METRIC_COUNT 5       /* metrics in this header */

/* A size in pixels in the theme of `widget`'s window (positive; the same
 * in every theme today, but asked so that a theme with larger text can
 * change it), or an error as taaj_ui_theme_color's. */
int taaj_ui_theme_metric(taaj_ui_widget *widget, int metric);

#define TAAJ_UI_THEME_LIGHT 1    /* light rather than dark */
#define TAAJ_UI_THEME_CONTRAST 2 /* high contrast (it wins over light or dark) */
/* Which theme `widget`'s window is in: TAAJ_UI_THEME_* or'ed (0: dark),
 * or an error as taaj_ui_theme_color's. */
int taaj_ui_theme_flags(taaj_ui_widget *widget);

/* ---- A drawing area and its canvas ---------------------------------------- */

/* A rectangle the program draws in (TAAJ_UI_SIGNAL_DRAW), `width` x
 * `height` at least. `focusable`: takes the focus and keys. What was
 * drawn is kept, and the handler called again only when the area's size
 * changed or taaj_ui_drawing_queue_draw asked. */
taaj_ui_widget *taaj_ui_drawing_new(taaj_ui_app *app, uint32_t width, uint32_t height, int focusable);
int taaj_ui_drawing_queue_draw(taaj_ui_widget *drawing);

/* Colours are 0xRRGGBB. Coordinates are the area's own, (0, 0) its
 * top-left; whatever falls outside it is cut off. */
int taaj_ui_canvas_set_color(taaj_ui_canvas *canvas, uint32_t rgb);
/* A colour of the window's theme, for a drawing that fits in: a
 * TAAJ_UI_COLOR_* role ("The theme" below). TAAJ_UI_EINVAL for a role
 * the library does not know. */
int taaj_ui_canvas_set_theme_color(taaj_ui_canvas *canvas, int which);
int taaj_ui_canvas_fill_rect(taaj_ui_canvas *canvas, int32_t x, int32_t y, uint32_t width, uint32_t height);
/* The rectangle's edge, `line_width` pixels thick (1 to 64). */
int taaj_ui_canvas_stroke_rect(taaj_ui_canvas *canvas, int32_t x, int32_t y, uint32_t width, uint32_t height, uint32_t line_width);
/* From (x0, y0) to (x1, y1), both ends drawn, one pixel wide. */
int taaj_ui_canvas_line(taaj_ui_canvas *canvas, int32_t x0, int32_t y0, int32_t x1, int32_t y1);
/* One line of text, its top-left at (x, y), in the toolkit's font; the
 * width drawn in pixels. */
int taaj_ui_canvas_text(taaj_ui_canvas *canvas, int32_t x, int32_t y, const char *utf8);
/* A picture: `width` x `height` pixels of 8-bit red, green, blue, alpha
 * (not premultiplied), `stride` bytes from one row to the next (>=
 * width * 4), mixed over what is there by its alpha. Each side at most
 * 8192. */
int taaj_ui_canvas_image(taaj_ui_canvas *canvas, int32_t x, int32_t y, uint32_t width, uint32_t height, const uint8_t *rgba, size_t stride);

/* ---- More widgets (1.4, widgets-1) ------------------------------------------
 *
 * Each looks and behaves as the Rust toolkit's of the same name
 * (gui::widgets): the theme's colours, the accent's shade for the focus
 * ring and what is chosen, high contrast; usable from the keyboard
 * alone. A program's own calls (taaj_ui_combo_select ...) send no
 * signal: only the user's choices do. */

/* A drop-down: a box showing the chosen item, and the list of items that
 * opens under it - a popup of the display's (K233), or, when the display
 * refuses one (the window without the focus), drawn over the window.
 * Keys: Up, Down, Page Up and Down, Home and End choose at once; a
 * letter chooses the next item starting with it; Enter or space opens
 * the list, where the same keys move the lit row, Enter or space chooses
 * it and Escape closes it as it was (Escape is then not sent to the
 * window's KEY handlers). A click on the box opens or closes it, on a row
 * chooses it. TAAJ_UI_SIGNAL_SELECTED (event->index) when the user
 * chooses another item. At most TAAJ_UI_ITEMS_MAX items. */
taaj_ui_widget *taaj_ui_combo_new(taaj_ui_app *app);
/* The new item's index; the first item is chosen when it comes. */
int taaj_ui_combo_append(taaj_ui_widget *combo, const char *text);
int taaj_ui_combo_count(taaj_ui_widget *combo);
/* The chosen item, or -1 (no items). */
int taaj_ui_combo_selected(taaj_ui_widget *combo);
/* Chooses it (its list closed). TAAJ_UI_ERANGE past the end. */
int taaj_ui_combo_select(taaj_ui_widget *combo, int index);
int taaj_ui_combo_get(taaj_ui_widget *combo, int index, char *buffer, size_t size);

/* Radio buttons: one group, one option chosen - one stop of the Tab
 * order; Up and Left choose the one before, Down and Right the next
 * (round at the ends), Home and End the first and last; a click chooses.
 * `vertical`: one under another, else side by side. SELECTED
 * (event->index) when the user chooses another. The first option added
 * is chosen. At most TAAJ_UI_ITEMS_MAX. taaj_ui_radio_select sends no
 * SELECTED. */
taaj_ui_widget *taaj_ui_radio_new(taaj_ui_app *app, int vertical);
int taaj_ui_radio_append(taaj_ui_widget *radio, const char *label); /* its index */
int taaj_ui_radio_selected(taaj_ui_widget *radio);                   /* -1: none */
int taaj_ui_radio_select(taaj_ui_widget *radio, int index);

/* Tabs: a bar of titles over pages, one shown. Each page is a widget
 * (often a box) the tabs own, as a container owns what is added to it
 * (if _append fails, the caller keeps it); every page is laid out under
 * the bar, only the shown one is drawn, clicked and in the Tab order, and
 * a widget on another cannot take the focus (taaj_ui_widget_grab_focus:
 * TAAJ_UI_EINVAL).
 * With the focus, Left and Right (Home, End) show the page before or
 * after; from anywhere inside, Ctrl+Tab and Ctrl+Page Down show the
 * next, Ctrl+Shift+Tab and Ctrl+Page Up the one before (the window's
 * first tabs when the focus is in none). A page hidden with the focus in
 * it gives the focus to its tabs. SELECTED (event->index) when the user
 * shows another page; taaj_ui_tabs_select, the program's own, sends
 * none. */
taaj_ui_widget *taaj_ui_tabs_new(taaj_ui_app *app);
int taaj_ui_tabs_append(taaj_ui_widget *tabs, const char *title, taaj_ui_widget *page); /* its index */
int taaj_ui_tabs_selected(taaj_ui_widget *tabs);                     /* -1: none */
int taaj_ui_tabs_select(taaj_ui_widget *tabs, int index);

/* A menu bar (1.4): menus' titles in a row, a box child like any
 * other (put it first in a vertical box). A press on a title, or F10,
 * opens its menu under it (F10: the window's first bar, its first menu;
 * F10 again closes it); Left and Right move to the menu beside, Up, Down
 * and Enter choose, Escape or a press elsewhere closes. While open it has
 * the keys and the pointer. ACTIVATE when an entry is chosen:
 * event->index is TAAJ_UI_MENU_ITEM(menu, item). At most TAAJ_UI_MENU_MAX
 * menus, and entries in each. */
#define TAAJ_UI_MENU_MAX 256
#define TAAJ_UI_MENU_ITEM(menu, item) (((menu) << 16) | (item))
#define TAAJ_UI_MENU_OF(index) ((index) >> 16)
#define TAAJ_UI_ITEM_OF(index) ((index) & 0xffff)
taaj_ui_widget *taaj_ui_menubar_new(taaj_ui_app *app);
int taaj_ui_menubar_add_menu(taaj_ui_widget *bar, const char *title);           /* its index */
int taaj_ui_menubar_add_item(taaj_ui_widget *bar, int menu, const char *label); /* its index in the menu */

/* A menu to open at a place (1.4) - under the pointer, a right click's
 * menu: in no window's tree until taaj_ui_menu_popup opens it over
 * `window` with its top-left corner at (x, y) of the window (kept
 * inside it). Then it has the keys and the pointer: Up, Down and Enter
 * or a click choose - ACTIVATE, event->index the entry - and Escape or a
 * press outside close it, choosing nothing. It can be opened again.
 * TAAJ_UI_EBUSY: a menu or dialog is open over the window (or this menu
 * over another) already; TAAJ_UI_ERANGE: it has no entries. Neither a
 * menu nor a dialog can be added to a container (TAAJ_UI_EKIND). */
taaj_ui_widget *taaj_ui_menu_new(taaj_ui_app *app);
int taaj_ui_menu_append(taaj_ui_widget *menu, const char *label); /* its index */
int taaj_ui_menu_popup(taaj_ui_widget *menu, taaj_ui_widget *window, int x, int y);

/* A dialog (1.4): a message and a row of at most 4 buttons, shown over
 * `window` by taaj_ui_dialog_show, in its middle. Until a button is
 * chosen it has the keys and the pointer (Tab moves among the buttons,
 * Enter or a click chooses, Escape chooses the last - the "no"): then it
 * closes, and ACTIVATE says which (event->index). Shown again, it asks
 * again. TAAJ_UI_EBUSY: a menu or dialog is open over the window (or this
 * one over another) already; TAAJ_UI_ERANGE: no buttons. A label's text
 * (at most 64 bytes: longer is TAAJ_UI_ERANGE) is kept until the program ends - the same text
 * once: at most 256 different labels. */
taaj_ui_widget *taaj_ui_dialog_new(taaj_ui_app *app, const char *message);
int taaj_ui_dialog_add_button(taaj_ui_widget *dialog, const char *label); /* its index */
int taaj_ui_dialog_show(taaj_ui_widget *dialog, taaj_ui_widget *window);

/* A split pane (1.4): two widgets, added by taaj_ui_split_add - the
 * first (left, or top), then the second (TAAJ_UI_ERANGE when both are
 * there; a side destroyed leaves its place to the next added) -
 * either side of a divider: side_by_side 1 puts them left and right, 0
 * one over the other. The divider starts in the middle; the user drags
 * it, or gives it the focus (Tab, a click) and moves it with the arrows
 * (8 pixels; Shift: 64), Home and End. Each side keeps at least 16
 * pixels. CHANGED when the user moved it. The position is the first
 * side's size in pixels where it is (before the first layout: the place
 * asked, or -1 for the middle); taaj_ui_split_set_position is kept within the room, and
 * sends nothing - a place the room cannot hold yet is kept for a larger
 * layout, until the user moves the divider. In the Tab order the divider
 * comes between its two sides' widgets. */
taaj_ui_widget *taaj_ui_split_new(taaj_ui_app *app, int side_by_side);
int taaj_ui_split_add(taaj_ui_widget *split, taaj_ui_widget *child);
int taaj_ui_split_get_position(taaj_ui_widget *split);
int taaj_ui_split_set_position(taaj_ui_widget *split, int position);

/* A progress bar (1.4): how much of a piece of work is done - `done` of
 * `total` (0 of 100 at first; a total of 0 is taken as 1, done past it
 * as all), drawn in the accent's shade with the per cent over it when it
 * is a line of text high - or, busy, that work goes on: a band that
 * moves one step at each taaj_ui_progress_pulse (call it every 50 ms or
 * so while busy). Under reduce motion and high contrast the band stands
 * still, striped, and pulse says 0. Never focused. _get: thousandths
 * done, or -1 while busy. A screen reader hears "progress bar, 40 %" or
 * "progress bar, busy". */
taaj_ui_widget *taaj_ui_progress_new(taaj_ui_app *app);
int taaj_ui_progress_set(taaj_ui_widget *bar, uint32_t done, uint32_t total);
int taaj_ui_progress_set_busy(taaj_ui_widget *bar, int busy);
int taaj_ui_progress_pulse(taaj_ui_widget *bar); /* 1 moved, 0 not */
int taaj_ui_progress_get(taaj_ui_widget *bar);

/* A slider (1.4): a value from min to max in steps (a max under min is
 * min; a step under 1 is 1; max is always reachable), dragged along its
 * track - across, or up and down with vertical 1 (up is more). Keys:
 * Left/Down a step less, Right/Up a step more, Page Down/Up a tenth of
 * the range, Home and End the ends; the wheel steps. CHANGED when the
 * user moved it; taaj_ui_slider_set (kept in the range, on a step) sends
 * nothing. _get puts the value in *value: 0, or TAAJ_UI_EINVAL for a NULL
 * value. */
taaj_ui_widget *taaj_ui_slider_new(taaj_ui_app *app, int min, int max, int step, int vertical);
int taaj_ui_slider_get(taaj_ui_widget *slider, int *value);
int taaj_ui_slider_set(taaj_ui_widget *slider, int value);

/* A spin box (1.4): a whole number from min to max, typed (digits, and
 * a minus first when min is below 0) or stepped: Up and Down, Page Up
 * and Page Down (ten steps), its two buttons, the wheel. What is typed is
 * taken at Enter, an arrow, a button, or the focus leaving (Tab, a press,
 * taaj_ui_widget_grab_focus, its page put away) - outside the range at
 * the nearest end, not a number the value as it was; kept in the range,
 * not put on a step (the steps are what the keys and buttons move by).
 * CHANGED when the value changed; _set sends nothing; _get as the
 * slider's. It starts at 0 if that is in the range, else at min. */
taaj_ui_widget *taaj_ui_spin_new(taaj_ui_app *app, int min, int max, int step);
int taaj_ui_spin_get(taaj_ui_widget *spin, int *value);
int taaj_ui_spin_set(taaj_ui_widget *spin, int value);

/* A toolbar (1.4): a row of flat buttons, one stop of the Tab order once
 * a button is drawn (an empty one, or one too narrow for its first
 * button, is none: grab_focus says TAAJ_UI_EKIND).
 * taaj_ui_toolbar_append answers the button's index, TAAJ_UI_ERANGE past
 * 32 buttons or a label over 64 bytes, TAAJ_UI_EINVAL for NULL. Left and Right (round), Home and
 * End move between its buttons, lit in the accent's focus shade; Enter
 * or space presses the lit one; a press is a click where it is let go.
 * CLICKED, with event->index the button's (taaj_ui_toolbar_append's answer).
 * Buttons past its right end are neither drawn nor reached: give it the
 * room (its natural width holds them all). A screen reader hears "Save,
 * toolbar button, 3 of 4". */
taaj_ui_widget *taaj_ui_toolbar_new(taaj_ui_app *app);
int taaj_ui_toolbar_append(taaj_ui_widget *toolbar, const char *label);

/* A status bar (1.4): a line of text under a line in the border colour,
 * for the program to say what happened or what is so ("Saved", "Line 3");
 * never focused, a screen reader hears "status: TEXT" when it is read
 * (taaj_ui_widget_get_spoken). Put it last in a column, not expanded. */
taaj_ui_widget *taaj_ui_statusbar_new(taaj_ui_app *app);
int taaj_ui_statusbar_set_text(taaj_ui_widget *statusbar, const char *text);

/* A date picker (1.4): a month's calendar, weeks from Monday, with one
 * day chosen - the month shown as 2027-01 between two arrows that turn
 * it, dates as ISO's 2027-01-31 in every language. Years 1 to 9999 of the
 * Gregorian calendar; a date given (_new, _set) is fitted - the year and
 * month into their ranges, the day into the month (2027-02-30 is
 * 2027-02-28). Keys: Left and Right a day, Up and Down a week, Page Up
 * and Page Down a month (with Shift a year), Home and End the month's
 * first and last day; a press on a day chooses it; the wheel turns the
 * month. CHANGED when the user chose another day; _set sends nothing.
 * _get puts the date in *year, *month (1 to 12), *day: 0, or
 * TAAJ_UI_EINVAL if any is NULL. A screen reader hears "2027-01-31,
 * Sunday, date picker". There is no time of day: put spin boxes beside
 * it. */
taaj_ui_widget *taaj_ui_datepicker_new(taaj_ui_app *app, int year, int month, int day);
int taaj_ui_datepicker_get(taaj_ui_widget *picker, int *year, int *month, int *day);
int taaj_ui_datepicker_set(taaj_ui_widget *picker, int year, int month, int day);

/* A colour picker (1.4): the accent palette Settings offers, eight
 * swatches (the chosen one ringed in the accent's focus shade), and under
 * them the colour as #rrggbb, to type any other, beside a patch of it.
 * Colours are 0xRRGGBB (higher bits dropped). Keys: Left and Right (Up
 * and Down) choose the swatch before or after, Home and End the first and
 * last; # or a hex digit starts typing, in place of the colour shown (a
 * click on the field starts editing at the cursor) - Left, Right, Home and
 * End then move in the field, Backspace and Delete edit. What is typed is
 * taken at Enter or the focus leaving (as a spin box's): six hex digits,
 * the # optional; anything else is dropped, as is what was typed when Up,
 * Down or _set choose a colour. CHANGED when the colour changed; _set
 * sends nothing; _get puts it in *rgb (TAAJ_UI_EINVAL for NULL). A screen
 * reader hears "#2b6cb0, blue, colour picker", and "#2b6c, editing,
 * colour picker" while typing. Give it its natural size: a swatch or the
 * field that does not fit is neither drawn nor pressed. */
taaj_ui_widget *taaj_ui_colorpicker_new(taaj_ui_app *app, uint32_t rgb);
int taaj_ui_colorpicker_get(taaj_ui_widget *picker, uint32_t *rgb);
int taaj_ui_colorpicker_set(taaj_ui_widget *picker, uint32_t rgb);

/* A tooltip for any widget (NULL or "": none): shown, in a popup of the
 * display's under the widget, when the pointer has rested on it for 600
 * ms, or the keys (Tab) moved the focus to it 600 ms ago; gone with a
 * press, a key, Escape (which it then takes), or the pointer moving off.
 * One line, at most 38 characters shown. Not for a window or a canvas
 * (TAAJ_UI_EKIND). A window with tooltips is told every move of the
 * pointer; one without, only those with a button held. */
int taaj_ui_widget_set_tooltip(taaj_ui_widget *widget, const char *text);

/* What a screen reader says of the widget - its text, what it is, its
 * state ("red, combo box, 1 of 3"; "OK, button") - snprintf's way. The
 * display's reader does not read libtaajui's windows yet: this is for a
 * program that says it itself, and for tests. TAAJ_UI_EKIND for a box, a
 * scroll area, a drawing area, a window. */
int taaj_ui_widget_get_spoken(taaj_ui_widget *widget, char *buffer, size_t size);

/* The size of text in the toolkit's font, in pixels (one line). */
int taaj_ui_text_size(const char *utf8, uint32_t *width, uint32_t *height);

#ifdef __cplusplus
}
#endif

#endif
