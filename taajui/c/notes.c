/* notes - a list of notes and a text editor, in C, on libtaajui (TheTaaJ
   K275, k275-capi-1): the C interface's demo, and what gui-test.sh drives.

   The window: on the left the notes (a list), a field for a new note's
   title and the New and Delete buttons; on the right the note's text, a
   check box and a line saying how long it is, and a sketch of the note
   (a drawing area: a bar per line, as long as the line; a press marks
   the place pressed). Enter in the title field (or New) makes a note and
   moves to its text. Ctrl+S says every note's title; Escape or the close
   box ends it. A timer says, every two seconds, when the notes changed.

   Files (k275-chooser-1), through the system's file chooser only - its
   manifest gives it windows and nothing else: Ctrl+O opens a file the
   user picks as a new note (its name the title), Ctrl+E saves the
   selected note's text to a file the user picks (its title, ".txt",
   suggested). The chooser hands notes that one file, open.

   Copy and paste (k275-capi-2): in the title field and the text, the
   widgets' own (Shift with the arrows or Ctrl+A to select, then
   Ctrl+Shift+C, X or V). With the list's focus, Ctrl+Shift+C copies the
   selected note's text, Ctrl+Shift+X cuts the note (copies it and deletes
   it), and Ctrl+Shift+V makes a new note of what is pasted - through the
   window's COPY, CUT and PASTE handlers.

   The theme (k275-theme-1): the sketch's edge is the theme's EDGE role;
   notes says the theme it starts in, and each change of it (its window's
   THEME signal) - libtaajui draws the widgets, and asks the sketch to
   draw again, by itself.

   Everything it does is said as "[notes] ..." lines in the system log
   (syslog), which the boot tests read. */

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <syslog.h>
#include <taaj/ui.h>
#include <unistd.h>

#include "notes_name.h"

/* The header's struct as the library lays it out (its host tests check
   the same offsets). */
_Static_assert(sizeof(struct taaj_ui_event) == 56, "taaj_ui_event as gui::ui lays it out");
_Static_assert(offsetof(struct taaj_ui_event, key) == 24, "the key after the pointer's fields");
_Static_assert(offsetof(struct taaj_ui_event, canvas) == 48, "the canvas last, pointer-aligned");

#define NOTES_MAX 64
#define TITLE_MAX 32
#define WIDTH 520
#define HEIGHT 340
#define SKETCH_HEIGHT 80
/* The most of a file Ctrl+O reads into a note: a text view's. */
#define FILE_MAX TAAJ_UI_TEXT_MAX

struct note {
    char title[TITLE_MAX * 4 + 1]; /* UTF-8: up to 4 bytes a character */
    char *body;                    /* malloc'd, never NULL */
};

static struct note notes[NOTES_MAX];
static int count;
static int current = -1;
/* The notes changed since the timer last said so. */
static int changed;
/* Where the sketch was last pressed, or -1. */
static int mark_x = -1, mark_y = -1;
static int bars = 1;

static taaj_ui_app *app;
static taaj_ui_widget *window, *list, *title, *text, *sketch, *status;

/* A line for the system log, "[notes] ...": the kernel's debug log, where
   the boot test reads it on both machines. (Standard output would go to
   the terminal that started it - for a start from the panel menu, the
   first terminal's pane, which only the PC's log copies: aarch64-gui-test
   saw notes' window open and none of its lines.) */
#define say(...) syslog(LOG_INFO, __VA_ARGS__)

/* A call that must not fail: said, and the program ends. */
static void must(int result, const char *what) {
    if (result < 0) {
        syslog(LOG_ERR, "FAILED: %s: %s", what, taaj_ui_strerror(result));
        exit(1);
    }
}

static void *made(void *object, const char *what) {
    if (object == NULL) {
        syslog(LOG_ERR, "FAILED: %s: %s", what, taaj_ui_strerror(taaj_ui_last_error()));
        exit(1);
    }
    return object;
}

static char *copy(const char *s) {
    size_t length = strlen(s);
    char *c = malloc(length + 1);
    if (c == NULL) {
        syslog(LOG_ERR, "FAILED: out of memory");
        exit(1);
    }
    memcpy(c, s, length + 1);
    return c;
}

static void lines_and_chars(const char *body, int *lines, int *chars) {
    *lines = 1;
    *chars = 0;
    for (const unsigned char *p = (const unsigned char *)body; *p; p++) {
        if (*p == '\n')
            (*lines)++;
        else if ((*p & 0xC0) != 0x80) /* a character's first byte */
            (*chars)++;
    }
}

/* The line under the text: how long the note is (short: the line
   beside the check box holds about 19 characters). */
static void show_status(void) {
    char line[96];
    if (current < 0) {
        snprintf(line, sizeof line, "No note");
    } else {
        int lines, chars;
        lines_and_chars(notes[current].body, &lines, &chars);
        snprintf(line, sizeof line, "%d lines, %d chars", lines, chars);
    }
    must(taaj_ui_label_set_text(status, line), "the status");
}

/* Note `n` in the editor (or none). */
static void show(int n) {
    current = n;
    must(taaj_ui_text_set_text(text, n >= 0 ? notes[n].body : ""), "the text");
    mark_x = mark_y = -1;
    show_status();
    must(taaj_ui_drawing_queue_draw(sketch), "the sketch");
}

static int add(const char *name, const char *body) {
    if (count == NOTES_MAX)
        return -1;
    struct note *note = &notes[count];
    snprintf(note->title, sizeof note->title, "%s", name);
    note->body = copy(body);
    int row = taaj_ui_list_append(list, note->title);
    must(row, "a row");
    count++;
    changed = 1;
    return row;
}

/* ---- the handlers ---------------------------------------------------- */

static void on_selected(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)data;
    if (event->index >= 0 && event->index < count) {
        show(event->index);
        say("note %d: %s", event->index + 1, notes[event->index].title);
    }
}

/* New, or Enter in the title field. */
static void on_new(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    char name[TITLE_MAX * 4 + 1];
    int length = taaj_ui_entry_get_text(title, name, sizeof name);
    must(length, "the title");
    if (length == 0)
        snprintf(name, sizeof name, "Note %d", count + 1);
    int row = add(name, "");
    if (row < 0) {
        say("no room for another note");
        return;
    }
    must(taaj_ui_list_select(list, row), "the new row");
    show(row);
    must(taaj_ui_entry_set_text(title, ""), "the title emptied");
    must(taaj_ui_widget_grab_focus(text), "the focus");
    say("new note %d: %s", row + 1, notes[row].title);
}

static void on_delete(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    if (current < 0)
        return;
    say("deleted note %d: %s", current + 1, notes[current].title);
    free(notes[current].body);
    memmove(&notes[current], &notes[current + 1], (size_t)(count - current - 1) * sizeof notes[0]);
    count--;
    must(taaj_ui_list_remove(list, current), "the row");
    changed = 1;
    show(taaj_ui_list_selected(list));
}

static void on_text(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)event;
    (void)data;
    if (current < 0)
        return;
    int length = taaj_ui_text_get_text(widget, NULL, 0);
    must(length, "the text's length");
    char *body = malloc((size_t)length + 1);
    if (body == NULL) {
        syslog(LOG_ERR, "FAILED: out of memory");
        exit(1);
    }
    must(taaj_ui_text_get_text(widget, body, (size_t)length + 1), "the text");
    free(notes[current].body);
    notes[current].body = body;
    changed = 1;
    int lines, chars;
    lines_and_chars(body, &lines, &chars);
    say("note %d has %d lines and %d chars", current + 1, lines, chars);
    show_status();
    must(taaj_ui_drawing_queue_draw(sketch), "the sketch");
}

static void on_bars(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)data;
    bars = event->checked;
    say("bars %s", bars ? "on" : "off");
    must(taaj_ui_drawing_queue_draw(sketch), "the sketch");
}

/* The sketch: a bar per line of the note, as long as the line; the place
   last pressed marked magenta. */
static void on_draw(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)data;
    taaj_ui_canvas *c = event->canvas;
    must(taaj_ui_canvas_set_color(c, 0x16324F), "a colour");
    must(taaj_ui_canvas_fill_rect(c, 0, 0, event->width, event->height), "the paper");
    must(taaj_ui_canvas_set_theme_color(c, TAAJ_UI_COLOR_EDGE), "the edge's colour");
    must(taaj_ui_canvas_stroke_rect(c, 0, 0, event->width, event->height, 2), "the edge");
    if (current >= 0 && bars) {
        must(taaj_ui_canvas_set_color(c, 0x4CAF50), "a colour");
        int y = 8, length = 0;
        for (const char *p = notes[current].body;; p++) {
            if (*p == '\n' || *p == 0) {
                if (y + 6 <= (int)event->height - 4)
                    must(taaj_ui_canvas_fill_rect(c, 8, y, (uint32_t)(length * 8 < (int)event->width - 16 ? length * 8 : (int)event->width - 16), 6), "a bar");
                y += 10;
                length = 0;
                if (*p == 0)
                    break;
            } else {
                length++;
            }
        }
    }
    if (mark_x >= 0) {
        must(taaj_ui_canvas_set_color(c, 0xFF00FF), "a colour");
        must(taaj_ui_canvas_fill_rect(c, mark_x - 4, mark_y - 4, 9, 9), "the mark");
        must(taaj_ui_canvas_set_color(c, 0xFFFFFF), "a colour");
        must(taaj_ui_canvas_line(c, mark_x - 8, mark_y, mark_x + 8, mark_y), "a line");
    }
}

static void on_pointer(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)data;
    if ((event->buttons & TAAJ_UI_BUTTON_LEFT) && (event->x != mark_x || event->y != mark_y)) {
        mark_x = event->x;
        mark_y = event->y;
        say("sketch pressed at x %d y %d", mark_x, mark_y);
        must(taaj_ui_drawing_queue_draw(sketch), "the sketch");
    }
}

/* ---- files, through the chooser (k275-chooser-1) --------------------- */

static const char *chosen_words(int status) {
    switch (status) {
    case TAAJ_UI_CHOSEN_CANCELLED: return "cancelled";
    case TAAJ_UI_CHOSEN_FAILED: return "failed";
    case TAAJ_UI_CHOSEN_REFUSED: return "refused";
    default: return "picked";
    }
}

/* Ctrl+O's answer: the file's text (its first FILE_MAX bytes) as a new
   note, its name the title. */
static void on_opened(taaj_ui_widget *widget, int status, int fd, const char *name, void *data) {
    (void)widget;
    (void)data;
    if (status != TAAJ_UI_CHOSEN_PICKED) {
        say("open: the chooser: %s", chosen_words(status));
        return;
    }
    char *body = malloc(FILE_MAX + 1);
    if (body == NULL) {
        syslog(LOG_ERR, "FAILED: out of memory");
        exit(1);
    }
    size_t length = 0;
    for (;;) {
        ssize_t n = read(fd, body + length, FILE_MAX - length);
        if (n <= 0 || (length += (size_t)n) == FILE_MAX)
            break;
    }
    close(fd);
    /* A 0 byte would end the note there: the text view's text is a
       string. */
    body[length] = 0;
    int row = add(name, body);
    free(body);
    if (row < 0) {
        say("no room for %s", name);
        return;
    }
    must(taaj_ui_list_select(list, row), "the opened row");
    show(row);
    say("opened %s: %zu bytes as note %d", name, length, row + 1);
}

/* What Ctrl+E saves: the note's number and its text as it was when
   asked (the note may change, or go, while the chooser is open). Freed by
   the callback, which is called once whatever happens. */
struct saving {
    int n;
    char *body;
};

/* Ctrl+E's answer: the note's text written to the file, then the save
   said done - kept only if every byte was written. */
static void on_saved(taaj_ui_widget *widget, int status, int fd, const char *name, void *data) {
    struct saving *saving = data;
    int n = saving->n;
    char *body = saving->body;
    free(saving);
    if (status != TAAJ_UI_CHOSEN_PICKED) {
        say("save: the chooser: %s", chosen_words(status));
        free(body);
        return;
    }
    size_t length = strlen(body), at = 0;
    while (at < length) {
        ssize_t wrote = write(fd, body + at, length - at);
        if (wrote <= 0)
            break;
        at += (size_t)wrote;
    }
    int kept = at == length && close(fd) == 0;
    if (at != length)
        close(fd);
    free(body);
    must(taaj_ui_choose_done(widget, kept), "the save done");
    if (kept)
        say("saved note %d as %s: %zu bytes", n + 1, name, length);
    else
        say("could not save note %d as %s: %zu of %zu bytes", n + 1, name, at, length);
}

/* Keys nothing in the window took. */
static void on_key(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)data;
    if ((event->modifiers & TAAJ_UI_MOD_CONTROL) && event->key == 's') {
        char line[256] = "";
        size_t at = 0;
        for (int n = 0; n < count && at < sizeof line - 1; n++)
            at += (size_t)snprintf(line + at, sizeof line - at, "%s%s", n ? " / " : "", notes[n].title);
        say("%d notes: %s", count, line);
    } else if ((event->modifiers & TAAJ_UI_MOD_CONTROL) && event->key == 'o') {
        int asked = taaj_ui_choose_open(widget, "Open a file as a note", on_opened, NULL);
        if (asked < 0)
            say("open: %s", taaj_ui_strerror(asked));
        else
            say("asked for a file to open");
    } else if ((event->modifiers & TAAJ_UI_MOD_CONTROL) && event->key == 'e') {
        if (current < 0) {
            say("save: no note selected");
            return;
        }
        char name[65];
        file_name(notes[current].title, name, sizeof name);
        struct saving *saving = malloc(sizeof *saving);
        if (saving == NULL) {
            syslog(LOG_ERR, "FAILED: out of memory");
            exit(1);
        }
        saving->n = current;
        saving->body = copy(notes[current].body);
        int asked = taaj_ui_choose_save(widget, "Save the note", name, on_saved, saving);
        if (asked < 0) {
            say("save: %s", taaj_ui_strerror(asked));
            free(saving->body);
            free(saving);
        } else
            say("asked where to save note %d, as %s", current + 1, name);
    } else if (event->key == TAAJ_UI_KEY_ESCAPE) {
        say("closing");
        must(taaj_ui_widget_destroy(widget), "the window");
    }
}

/* Ctrl+Shift+C or X with the list's focus (the entry and the text answer
   by themselves): the selected note's text, to the display. A cut then
   deletes the note - only once the display has the text. */
static void on_copy(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)data;
    if (current < 0)
        return; /* nothing selected: no answer */
    int cut = event->signal == TAAJ_UI_SIGNAL_CUT;
    int offered = taaj_ui_clipboard_offer_text(widget, notes[current].body);
    if (offered < 0) {
        say("could not copy note %d: %s", current + 1, taaj_ui_strerror(offered));
        return;
    }
    say("%s note %d: %d bytes", cut ? "cut" : "copied", current + 1, offered);
    if (cut)
        on_delete(widget, event, NULL);
}

/* Ctrl+Shift+V with the list's focus: a new note of the text. */
static void on_paste(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)event;
    (void)data;
    int length = taaj_ui_clipboard_paste_text(widget, NULL, 0);
    must(length, "the paste's length");
    char *body = malloc((size_t)length + 1);
    if (body == NULL) {
        syslog(LOG_ERR, "FAILED: out of memory");
        exit(1);
    }
    must(taaj_ui_clipboard_paste_text(widget, body, (size_t)length + 1), "the paste");
    char name[TITLE_MAX + 1];
    snprintf(name, sizeof name, "Pasted %d", count + 1);
    int row = add(name, body);
    free(body);
    if (row < 0) {
        say("no room for the paste");
        return;
    }
    must(taaj_ui_list_select(list, row), "the pasted row");
    show(row);
    say("pasted %d bytes as note %d", length, row + 1);
}

static int on_timer(void *data) {
    (void)data;
    if (changed) {
        changed = 0;
        say("kept %d notes", count);
    }
    return 1;
}

static void on_window_gone(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    say("window closed");
}

/* ---- the theme (k275-theme-1) --------------------------------------------- */

/* The theme the window is in, said: its name, how many roles the library
   knows, and two of them. */
static void say_theme(const char *when) {
    int flags = taaj_ui_theme_flags(window);
    must(flags, "the theme");
    uint32_t ink = 0, paper = 0;
    must(taaj_ui_theme_color(window, TAAJ_UI_COLOR_TEXT, &ink), "the text's colour");
    must(taaj_ui_theme_color(window, TAAJ_UI_COLOR_WINDOW, &paper), "the window's colour");
    const char *name = (flags & TAAJ_UI_THEME_CONTRAST) ? "high contrast" : (flags & TAAJ_UI_THEME_LIGHT) ? "light" : "dark";
    say("theme%s: %s, %d colour roles; text %06X on %06X", when, name, taaj_ui_theme_colors(), (unsigned)ink, (unsigned)paper);
}

static void on_theme(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    say_theme(" changed");
}

/* ---- the window ----------------------------------------------------------- */

static taaj_ui_widget *button(const char *label, taaj_ui_callback clicked) {
    taaj_ui_widget *b = made(taaj_ui_button_new(app, label), label);
    must(taaj_ui_signal_connect(b, TAAJ_UI_SIGNAL_CLICKED, clicked, NULL), label);
    return b;
}

int main(void) {
    say("libtaajui %u.%u", (unsigned)(taaj_ui_version() >> 16), (unsigned)(taaj_ui_version() & 0xFFFF));
    app = taaj_ui_app_new("notes");
    if (app == NULL) {
        say("no app: %s", taaj_ui_strerror(taaj_ui_last_error()));
        return 1;
    }
    window = taaj_ui_window_new(app, "notes", WIDTH, HEIGHT);
    if (window == NULL) {
        /* A serial terminal: no display. */
        fprintf(stderr, "notes: no window: %s\n", taaj_ui_strerror(taaj_ui_last_error()));
        taaj_ui_app_destroy(app);
        return 1;
    }

    taaj_ui_widget *row = made(taaj_ui_box_new(app, 0, 8, 8), "the row");
    taaj_ui_widget *left = made(taaj_ui_box_new(app, 1, 6, 0), "the left");
    taaj_ui_widget *right = made(taaj_ui_box_new(app, 1, 6, 0), "the right");
    list = made(taaj_ui_list_new(app), "the list");
    title = made(taaj_ui_entry_new(app, TITLE_MAX), "the title");
    taaj_ui_widget *buttons = made(taaj_ui_box_new(app, 0, 6, 0), "the buttons");
    text = made(taaj_ui_text_new(app), "the text");
    taaj_ui_widget *under = made(taaj_ui_box_new(app, 0, 8, 0), "the line under");
    taaj_ui_widget *check = made(taaj_ui_check_new(app, "Bars", 1), "the check box");
    status = made(taaj_ui_label_new(app, ""), "the status");
    sketch = made(taaj_ui_drawing_new(app, 0, SKETCH_HEIGHT, 0), "the sketch");

    must(taaj_ui_box_add(buttons, button("New", on_new), 1), "New");
    must(taaj_ui_box_add(buttons, button("Delete", on_delete), 1), "Delete");
    must(taaj_ui_box_add(left, list, 1), "the list");
    must(taaj_ui_box_add(left, title, 0), "the title");
    must(taaj_ui_box_add(left, buttons, 0), "the buttons");
    must(taaj_ui_box_add(under, check, 0), "the check box");
    must(taaj_ui_box_add(under, status, 1), "the status");
    must(taaj_ui_box_add(right, text, 1), "the text");
    must(taaj_ui_box_add(right, under, 0), "the line under");
    must(taaj_ui_box_add(right, sketch, 0), "the sketch");
    must(taaj_ui_box_add(row, left, 0), "the left");
    must(taaj_ui_box_add(row, right, 1), "the right");
    must(taaj_ui_window_set_child(window, row), "the row");

    must(taaj_ui_signal_connect(list, TAAJ_UI_SIGNAL_SELECTED, on_selected, NULL), "selected");
    must(taaj_ui_signal_connect(title, TAAJ_UI_SIGNAL_ACTIVATE, on_new, NULL), "Enter");
    must(taaj_ui_signal_connect(text, TAAJ_UI_SIGNAL_CHANGED, on_text, NULL), "changed");
    must(taaj_ui_signal_connect(check, TAAJ_UI_SIGNAL_TOGGLED, on_bars, NULL), "toggled");
    must(taaj_ui_signal_connect(sketch, TAAJ_UI_SIGNAL_DRAW, on_draw, NULL), "draw");
    must(taaj_ui_signal_connect(sketch, TAAJ_UI_SIGNAL_POINTER, on_pointer, NULL), "pointer");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_KEY, on_key, NULL), "key");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_DESTROY, on_window_gone, NULL), "destroy");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_COPY, on_copy, NULL), "copy");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_CUT, on_copy, NULL), "cut");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_PASTE, on_paste, NULL), "paste");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_THEME, on_theme, NULL), "theme");
    must(taaj_ui_timer_add(app, 2000, on_timer, NULL), "the timer");

    add("Welcome", "Notes, in C on libtaajui.\nType here.");
    add("Ideas", "a list\nbuttons\na sketch");
    must(taaj_ui_list_select(list, 0), "the first note");
    show(0);
    changed = 0;

    /* Drawn once, so that the widgets have their places: said for the
       boot test, which presses the sketch where this says it is. */
    must(taaj_ui_app_iterate(app, 0), "the first drawing");
    int32_t x, y;
    uint32_t w, h;
    must(taaj_ui_widget_get_rect(sketch, &x, &y, &w, &h), "the sketch's place");
    say("window open, %dx%d; sketch at (%d, %d) %ux%u", WIDTH, HEIGHT, (int)x, (int)y, (unsigned)w, (unsigned)h);
    say_theme("");

    int result = taaj_ui_app_run(app);
    must(taaj_ui_app_destroy(app), "the app");
    for (int n = 0; n < count; n++)
        free(notes[n].body);
    say("closed (%s)", result == 0 ? "ok" : taaj_ui_strerror(result));
    return result == 0 ? 0 : 1;
}
