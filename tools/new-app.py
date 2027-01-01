#!/usr/bin/env python3
"""tools/new-app.py NAME [--c] [--title TITLE] [--dry-run] [--root DIR] -
a new windowed application for TheTaaJ, from the app template
(app-template-1; docs/app-guide.md, "The template").

It writes a small application that builds and runs as it is, for you to
change: a window with a label, a text field, a button and a list; a menu
bar (File > Quit, Help > About, the About a dialog) in Rust - libtaajui
has no menu bar, so a C application has About and Quit buttons instead
and its About is a window of its own; the keyboard (Tab between the
widgets, Enter, Escape); the theme followed (the accent colour, light
and high contrast). Every part has a comment saying what to change.

What it makes (NAME is the program's name):

  user/src/bin/NAME.rs          the application, in Rust (or, with --c,
  taajui/c/NAME.c               in C on libtaajui)
  user/manifests/NAME.manifest  what it may ask for: `uses windows`
  gui/apps/optional/NAME.entry  its entry in the panel's menu, TITLE
  tools/app-tests/NAME-test.sh  its boot test: make app64-test APP=NAME

and the lines that register it, one in each of:

  user/manifests/list.rs        the shell's list of manifests
  gui/src/apps.rs               OPTIONAL: the menu's optional entries
  Makefile                      APP_PROGRAMS (Rust) or C_APP_PROGRAMS (C)

It never changes anything that is there: a file it would write that
exists already, or a line it would add that is there, and it refuses -
before writing anything. It says exactly what it made, so that all of it
can be taken away again (the files removed, the lines deleted).

  NAME     lowercase letters, digits and '-', starting with a letter, at
           most 24; not a name the tree has already - a program (in the
           Makefile's lists, or put on the disks by name), a package, a
           manifest, a menu entry, a shell command, builtin or reserved
           word - nor one Cargo refuses (build, deps, examples, incremental)
  --title  what the menu shows and the window's title (default: NAME
           with a capital): letters, digits, single spaces and
           . _ : ; ! ? ( ) + & / - only, at most 24, no '??'; not a name
           a menu entry shows already
  --c      a C application on libtaajui instead of a Rust one
  --dry-run  only say what it would make
  --root   the tree to write into (default: the one this script is in);
           the host tests (tools/new-app-test.py) give a scratch copy

Exit status 0 when made (or, with --dry-run, when it could be), 1 when
refused, 2 for a bad command line.
"""
import argparse
import os
import re
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_ROOT = os.path.dirname(HERE)

NAME_MAX = 24
TITLE_MAX = 24
# A program's name: what the shell types, a file's name, a Rust binary's
# name and a C file's - and key-names.py can type it for the boot test.
NAME_PATTERN = re.compile(r"^[a-z][a-z0-9]*(-[a-z0-9]+)*$")
# The title: a menu entry's name (printable ASCII, gui::apps) and the
# window's title - written into Rust and C string literals, a shell
# script and a grep pattern, so nothing there has to be escaped but
# what the ERE escape below handles.
# No comma: the boot test's see: and next: read a comma as a space.
TITLE_PATTERN = re.compile(r"^[A-Za-z0-9 ._:;!?()+&/-]+$")
# Words that are no program's, but would be confusing or wrong as one.
# Cargo refuses build, deps, examples and incremental as a binary's
# name (its target directory's own); taaj is the user crate's library.
RESERVED = {"app", "apps", "bin", "build", "common", "deps", "examples", "incremental", "lib", "new-app", "system", "taaj", "tests"}

# The Makefile's marker line (the tool adds its lines just above it).
MAKEFILE_MARKER = "# new-app: the applications' lines go above this one"
OPTIONAL_START = "pub const OPTIONAL: &[(&str, &str)] = &["
MANIFESTS_START = "const MANIFESTS: &[(&str, &str)] = &["


class Refused(Exception):
    """Why the application cannot be made; nothing was written."""


def read(root, path):
    with open(os.path.join(root, path), encoding="utf-8") as f:
        return f.read()


def stems(root, directory, suffix):
    """The names of DIRECTORY's files ending in SUFFIX, without it (and,
    for suffix "", its subdirectories)."""
    path = os.path.join(root, directory)
    if not os.path.isdir(path):
        return set()
    found = set()
    for entry in os.listdir(path):
        if suffix and entry.endswith(suffix):
            found.add(entry[: -len(suffix)])
        elif not suffix and os.path.isdir(os.path.join(path, entry)):
            found.add(entry)
    return found


def quoted_in(text, start, end="];"):
    """Every "string" between the line holding START and the next END."""
    at = text.find(start)
    if at < 0:
        return set()
    stop = text.find(end, at)
    return set(re.findall(r'"([^"\\]*)"', text[at:stop if stop >= 0 else len(text)]))


def entry_names(root):
    """What the menu's entries show (their `name` lines, case ignored)."""
    shown = set()
    for directory in ("gui/apps", "gui/apps/optional", "taajui/apps"):
        for stem in stems(root, directory, ".entry"):
            text = read(root, os.path.join(directory, stem + ".entry"))
            shown |= {name.strip().lower() for name in re.findall(r"^\s*name\s+(.+)$", text, re.M)}
    return shown


def taken_names(root):
    """Every name a new program must not take: the programs (Rust, C, the
    C applications, the subdirectories of user/src/bin), the manifests,
    the menu's entries and their programs, the Makefile's program lists,
    the shell's own commands and sh's builtins and reserved words."""
    names = set(RESERVED)
    names |= stems(root, "user/src/bin", ".rs") | stems(root, "user/src/bin", "")
    names |= stems(root, "libc/programs", ".c") | stems(root, "taajui/c", ".c")
    names |= stems(root, "user/manifests", ".manifest")
    for directory in ("gui/apps", "gui/apps/optional", "taajui/apps"):
        for stem in stems(root, directory, ".entry"):
            names.add(stem)
            text = read(root, os.path.join(directory, stem + ".entry"))
            names |= set(re.findall(r"^\s*program\s+(\S+)", text, re.M))
    makefile = read(root, "Makefile")
    for line in makefile.splitlines():
        found = re.match(r"^([A-Z0-9_]*(?:PROGRAMS|TOOLS|BINS))\s*[:+?]?=(.*)$", line)
        if found:
            names |= {word for word in found.group(2).split() if "$" not in word and "(" not in word}
    # Programs put on the disks one by one (put-signed-program makes each a
    # package of its name) and the packages made or installed by name.
    names |= set(re.findall(r"put-signed-program,[^,]*,([A-Za-z0-9._+-]+),", makefile))
    names |= set(re.findall(r"put-store-package,[^,]*,[^,]*,([A-Za-z0-9._+-]+)\)", makefile))
    names |= set(re.findall(r"--name ([A-Za-z0-9._+-]+)", makefile))
    # Programs the tools/put-*.sh scripts put in /bin (cmake, ctest, the
    # LLVM tools, tcc): `bin/NAME`, and the words of a `for VAR in ...`
    # list whose body puts `bin/$VAR` - only those loops: the others list
    # fonts, directories and the like, which are no program's names.
    tools = os.path.join(root, "tools")
    for script in sorted(os.listdir(tools)) if os.path.isdir(tools) else []:
        if script.startswith("put-") and script.endswith(".sh"):
            text = read(root, os.path.join("tools", script))
            names |= set(re.findall(r"\bbin/([a-z][A-Za-z0-9._+-]*)", text))
            for variable, words, body in re.findall(r"^\s*for (\w+) in ([^;\n]+);(.*?)^\s*done\b", text, re.M | re.S):
                if re.search(r'bin/"?\$\{?' + variable + r"\b", body):
                    names |= {word for word in words.split() if re.match(r"^[a-z][A-Za-z0-9._+-]*$", word)}
    shell = os.path.join(root, "user/src/bin/shell.rs")
    if os.path.exists(shell):
        names |= quoted_in(read(root, "user/src/bin/shell.rs"), "const OWN_COMMANDS")
    sh = os.path.join(root, "libc/src/sh.rs")
    if os.path.exists(sh):
        text = read(root, "libc/src/sh.rs")
        for table in ("const SPECIAL", "const REGULAR", "const KEYWORDS"):
            names |= quoted_in(text, table)
    return names


def check_name(name, root):
    if not NAME_PATTERN.match(name):
        raise Refused(f"{name!r}: a name is lowercase letters, digits and '-', starting with a letter, no '-' at either end or twice in a row")
    if len(name) > NAME_MAX:
        raise Refused(f"{name!r}: at most {NAME_MAX} characters")
    if name in taken_names(root):
        raise Refused(f"{name!r}: the tree has a program, manifest, menu entry or shell word of that name already - pick another")


def check_title(title, root=None):
    if not title or title != title.strip():
        raise Refused(f"title {title!r}: empty, or a space at an end")
    if len(title) > TITLE_MAX:
        raise Refused(f"title {title!r}: at most {TITLE_MAX} characters")
    if not TITLE_PATTERN.match(title) or "  " in title:
        raise Refused(f"title {title!r}: letters, digits, single spaces and . _ : ; ! ? ( ) + & / - only")
    if "??" in title:
        raise Refused(f"title {title!r}: no '??' (in C, a trigraph)")
    if root is not None and title.lower() in entry_names(root):
        raise Refused(f"title {title!r}: a menu entry shows that name already - the menu would have two")


def default_title(name):
    return " ".join(part.capitalize() for part in name.split("-"))


def ere(text):
    """TEXT as a POSIX extended regular expression matching itself."""
    return re.sub(r"([.()+?*\[\]{}|^$\\])", r"\\\1", text)


# ---- the files -----------------------------------------------------------


def fill(template, name, title):
    return (template.replace("@NAME@", name).replace("@TITLE@", title)
            .replace("@TITLE_ERE@", ere(title)).replace("@TITLE_WORDS@", title.replace(" ", ",")))


RUST_APP = r'''//! @NAME@ - @TITLE@: a windowed application, made by tools/new-app.py
//! from TheTaaJ's app template (docs/app-guide.md, "The template").
//!
//! What it does as made: a field and an Add button put lines in a list;
//! Enter on a row of the list says it. A menu bar - File > Quit, Help >
//! About, the About a dialog - opened with a click on a title or with
//! Ctrl+B. Tab moves between the widgets, Escape closes what is open (a
//! menu, the dialog) and otherwise ends the program, as do Ctrl+Q and the
//! close box. It follows the theme: the widgets by themselves, and the
//! line under the menu bar in the accent colour.
//!
//! Built only on the toolkit's stable interface (docs/app-guide.md, "What
//! is stable"): `taaj::app`, `gui::widgets`, `gui::toolkit::{Button,
//! Role}`, `gui::text::Key`. Change anything: the comments marked
//! "Change:" say where. Its boot test is tools/app-tests/@NAME@-test.sh
//! (`make app64-test APP=@NAME@`): it reads the "[@NAME@] ..." lines this
//! writes to the log, so change the test with them.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use gui::text::Key;
use gui::toolkit::{Button, Role};
use gui::widgets::{column, inset, row, BarOutcome, Dialog, Form, FormEvent, MenuBar, Size, TextField, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

/// The program's name: its log lines' prefix.
const PROGRAM: &str = "@NAME@";
/// Change: the window's title (the menu's entry, gui/apps/optional/@NAME@.entry,
/// has its own copy).
const TITLE: &str = "@TITLE@";
/// Change: what the About dialog says (one line: about 30 characters fit).
const ABOUT: &str = "@TITLE@ 0.1";

/// Change: the window's size, in pixels of what the program draws (the
/// window server adds the frame and the title bar).
const WIDTH: u32 = 480;
const HEIGHT: u32 = 360;
/// The longest line the field takes, in characters, and the most lines.
const LINE_MAX: usize = 32;
const LINES_MAX: usize = 100;

/// The line under the menu bar, in the theme's accent colour: how high.
const ACCENT_LINE: u32 = 3;

// The widgets, by their place in the form: an event's index says which.
// Change: add a widget by pushing it in `main` and naming its place here.
const HINT: usize = 0;
const FIELD: usize = 1;
const ADD: usize = 2;
const LINES: usize = 3;

// Change: the menus - each a title and its entries - and what choosing
// one does (`chosen`, below).
const FILE_MENU: usize = 0;
const HELP_MENU: usize = 1;
const MENUS: &[(&str, &[&str])] = &[("File", &["Quit"]), ("Help", &["About"])];

/// A line in the kernel's log, "[@NAME@] ...": what the boot test reads,
/// and what you read when something goes wrong.
macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<256>::new();
        let _ = write!(line, "[{}] ", PROGRAM);
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// The application's work, kept apart from its window so that it could
/// be tested on the host: the line typed, tidied, or None if there is
/// nothing to add. Change: what your program does with what is typed.
fn line_to_add(typed: &str, lines: usize) -> Option<String> {
    let typed = typed.trim();
    (!typed.is_empty() && lines < LINES_MAX).then(|| String::from(typed))
}

/// The theme's name, for the log (the user picks it in Settings).
fn theme_name(app: &App) -> &'static str {
    match (app.looks.contrast, app.looks.light) {
        (true, _) => "high contrast",
        (false, true) => "light",
        (false, false) => "dark",
    }
}

/// What the window shows: the form, the accent line, the menu bar (an
/// open menu over the form) and the dialog, if one is up, over it all.
/// Change: draw anything of your own here, in the theme's colours - ask
/// `theme.role(Role::...)`, never a colour of your own, so that it
/// follows light, dark and high contrast.
fn draw(app: &mut App, form: &Form, bar: &MenuBar, accent: Rect, dialog: Option<&Dialog>) {
    app.draw_with(form, |surface, theme, glyphs, format| {
        surface.fill(accent, theme.role(Role::Accent));
        bar.draw(surface, theme, glyphs, format);
        if let Some(dialog) = dialog {
            dialog.draw(surface, theme, glyphs, format);
        }
    });
}

/// What the program does when it ends: the last line in the log.
fn quit() -> i64 {
    log!("closed");
    0
}

fn main() -> i64 {
    // The window. It fails only when there is no window server (a serial
    // terminal): said on standard error, and the program ends.
    let mut app = match App::open(TITLE.as_bytes(), WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("{PROGRAM}: no window: {}", error.describe());
            return 1;
        }
    };

    // The layout. Change: the rows and their sizes - `Size::Fixed(n)` is
    // n pixels, `Size::Fill(n)` a share of what is left.
    let bar_height = MenuBar::height();
    let bar = Rect::new(0, 0, WIDTH, bar_height);
    let accent = Rect::new(0, bar_height as i32, WIDTH, ACCENT_LINE);
    let below = Rect::new(0, (bar_height + ACCENT_LINE) as i32, WIDTH, HEIGHT - bar_height - ACCENT_LINE);
    let rows = column(inset(below, 12), &[Size::Fixed(24), Size::Fixed(32), Size::Fill(1)], 8);
    let line = row(rows[1], &[Size::Fill(1), Size::Fixed(96)], 8);

    // The widgets, in HINT, FIELD, ADD, LINES's order: Tab goes through
    // them in this order. Change: the words, and the widgets themselves.
    let mut widgets = Vec::new();
    widgets.push(Widget::Label { rect: rows[0], text: String::from("Type a line, then Enter or Add.") });
    widgets.push(Widget::Field(TextField::new(line[0], LINE_MAX)));
    widgets.push(Widget::Button(Button::new(line[1], b"Add")));
    widgets.push(Widget::List(gui::widgets::List::new(rows[2])));
    let mut form = Form::new(widgets);
    form.set_focus(FIELD);
    let mut bar = MenuBar::new(bar, app.bounds(), MENUS);
    let mut dialog: Option<Dialog> = None;

    draw(&mut app, &form, &bar, accent, None);
    log!("window open, {}x{}; accent line at y {}", WIDTH, HEIGHT, bar_height);
    log!("theme: {}", theme_name(&app));

    // The events, one at a time.
    loop {
        let event = app.next();

        // The dialog, while it is up, takes every key and click.
        if let Some(open) = dialog.as_mut() {
            let answer = match event {
                AppEvent::Key(key) => {
                    let shift = app.shift;
                    open.key(key, shift)
                }
                AppEvent::Escape => Some(open.cancel()),
                AppEvent::Pointer { x, y, buttons } => open.pointer(x, y, buttons),
                AppEvent::Close => return quit(),
                AppEvent::Gone => return 2,
                _ => None,
            };
            // Change: a dialog with more buttons says which here (0 is the first).
            if answer.is_some() {
                dialog = None;
                log!("about closed");
            }
            draw(&mut app, &form, &bar, accent, dialog.as_ref());
            // The screen reader says the dialog's focus while it is up.
            match dialog.as_ref() {
                Some(open) => app.read(&open.form),
                None => app.read(&form),
            }
            continue;
        }

        // A menu open: keys and clicks go to the menu bar.
        if bar.open_menu().is_some() {
            let outcome = match event {
                AppEvent::Key(key) => bar.key(key),
                AppEvent::Escape => {
                    bar.close();
                    BarOutcome::Redraw
                }
                AppEvent::Pointer { x, y, buttons } => bar.pointer(x, y, buttons),
                AppEvent::Close => return quit(),
                AppEvent::Gone => return 2,
                AppEvent::Theme => BarOutcome::Redraw,
                _ => BarOutcome::Nothing,
            };
            match outcome {
                BarOutcome::Chosen { menu, entry } => {
                    log!("menu: {} {}", MENUS[menu].0, MENUS[menu].1[entry]);
                    // Change: what each menu entry does.
                    match (menu, entry) {
                        (FILE_MENU, 0) => return quit(),
                        (HELP_MENU, 0) => {
                            dialog = Some(Dialog::new(app.bounds(), WIDTH - 40, ABOUT, &["OK"]));
                            app.say(ABOUT);
                            log!("about shown");
                        }
                        _ => {}
                    }
                    draw(&mut app, &form, &bar, accent, dialog.as_ref());
                }
                BarOutcome::Redraw => draw(&mut app, &form, &bar, accent, None),
                _ => {}
            }
            continue;
        }

        // Otherwise the form has them: Tab, typing, Enter, the button, the
        // list. Change: keys of your own go before `AppEvent::Key(key)`.
        let happened = match event {
            AppEvent::Key(Key::Control(b'b')) => {
                bar.open(FILE_MENU);
                log!("menu bar opened");
                FormEvent::Redraw
            }
            AppEvent::Key(Key::Control(b'q')) => return quit(),
            AppEvent::Key(key) => {
                let shift = app.shift;
                form.key(key, shift)
            }
            AppEvent::Pointer { x, y, buttons } if bar.rect.contains(x, y) => match bar.pointer(x, y, buttons) {
                BarOutcome::Nothing => FormEvent::Nothing,
                _ => FormEvent::Redraw,
            },
            AppEvent::Pointer { x, y, buttons } => form.pointer(x, y, buttons),
            AppEvent::Wheel { x, y, clicks } => match form.list_mut(LINES) {
                Some(list) if list.rect.contains(x, y) => {
                    list.wheel(clicks as i32);
                    FormEvent::Redraw
                }
                _ => FormEvent::Nothing,
            },
            AppEvent::Escape | AppEvent::Close => return quit(),
            AppEvent::Gone => return 2,
            // Light, dark, high contrast or the accent changed: `app.theme`
            // is the new one already - everything is drawn again.
            AppEvent::Theme => {
                log!("theme: {}", theme_name(&app));
                FormEvent::Redraw
            }
            // Paste, copy, files dropped or chosen: not used here (the
            // guide says how).
            _ => FormEvent::Nothing,
        };

        // What the form says happened, and what the application does.
        // Change: your program's work goes here.
        match happened {
            // Enter in the field, or the Add button: a line added.
            FormEvent::Submitted(FIELD) | FormEvent::Clicked(ADD) => {
                let typed = form.field(FIELD).map(TextField::text).unwrap_or_default();
                let count = form.list(LINES).map_or(0, |list| list.items().len());
                match line_to_add(&typed, count) {
                    Some(added) => {
                        if let Some(list) = form.list_mut(LINES) {
                            let mut items = list.items().to_vec();
                            items.push(added.clone());
                            list.set_items(items);
                            list.select_row(count);
                        }
                        if let Some(field) = form.field_mut(FIELD) {
                            field.set_text("");
                        }
                        let count = count + 1;
                        let lines = if count == 1 { "line" } else { "lines" };
                        // A label's text is changed in place.
                        if let Some(Widget::Label { text, .. }) = form.widgets.get_mut(HINT) {
                            *text = alloc::format!("{count} {lines}. Type another.");
                        }
                        log!("added: {added} ({count} {lines})");
                        app.say(&added);
                    }
                    None => log!("nothing added"),
                }
                draw(&mut app, &form, &bar, accent, None);
            }
            // Enter (or a click on the selected row) on a row of the list.
            FormEvent::Activated(LINES, row) => {
                let chosen = form.list(LINES).and_then(|list| list.items().get(row).cloned()).unwrap_or_default();
                log!("chosen: {chosen}");
                app.say(&chosen);
                draw(&mut app, &form, &bar, accent, None);
            }
            FormEvent::Nothing => {}
            _ => draw(&mut app, &form, &bar, accent, None),
        }
        // The screen reader says the widget with the focus, if it changed.
        app.read(&form);
    }
}
'''

C_APP = r'''/* @NAME@ - @TITLE@: a windowed application in C on libtaajui, made by
   tools/new-app.py from TheTaaJ's app template (docs/app-guide.md, "The
   template"; the library's reference is the header, taaj/ui.h).

   What it does as made: a field and an Add button put lines in a list;
   Enter on a row of the list says it. About and Quit buttons stand in
   for a menu bar (libtaajui has none yet); About opens a small window of
   its own, closed by its OK, Enter or Escape. Tab moves between the
   widgets; Escape, Ctrl+Q and the close box end the program. It follows
   the theme: the widgets by themselves, and the line at the top in the
   accent colour.

   Change anything: the comments marked "Change:" say where. Its boot test
   is tools/app-tests/@NAME@-test.sh (`make app64-test APP=@NAME@`): it
   reads the "[@NAME@] ..." lines this writes to the system log, so change
   the test with them. */

#include <stdio.h>
#include <string.h>
#include <syslog.h>
#include <taaj/ui.h>

/* Change: the window's title (the menu's entry,
   gui/apps/optional/@NAME@.entry, has its own copy), what About says,
   and the window's size. */
#define TITLE "@TITLE@"
#define ABOUT "@TITLE@ 0.1"
#define WIDTH 480
#define HEIGHT 360
/* The longest line the field takes, in characters, and the most lines. */
#define FIELD_MAX 32
#define LINES_MAX 100
/* The line at the top, in the theme's accent colour: how high. */
#define ACCENT_LINE 3

static taaj_ui_app *app;
static taaj_ui_widget *window, *hint, *field, *list, *about;

/* A line for the system log, "[@NAME@] ...": what the boot test reads, and
   what you read when something goes wrong. */
#define say(...) syslog(LOG_INFO, __VA_ARGS__)

/* A call that must not fail: said, if it does. */
static void must(int result, const char *what) {
    if (result < 0)
        syslog(LOG_ERR, "FAILED: %s: %s", what, taaj_ui_strerror(result));
}

static const char *theme_name(void) {
    int flags = taaj_ui_theme_flags(window);
    if (flags < 0)
        return "unknown";
    if (flags & TAAJ_UI_THEME_CONTRAST)
        return "high contrast";
    return (flags & TAAJ_UI_THEME_LIGHT) ? "light" : "dark";
}

/* ---- what the application does ------------------------------------------ */

/* Enter in the field, or the Add button: the line typed added to the list.
   Change: your program's work goes here. */
static void add_line(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    char typed[FIELD_MAX * 4 + 1] = ""; /* UTF-8: up to 4 bytes a character */
    int got = taaj_ui_entry_get_text(field, typed, sizeof typed);
    if (got < 0) {
        must(got, "the field's text");
        return;
    }
    /* Tidied: no blanks at either end. */
    char *start = typed;
    while (*start == ' ')
        start++;
    size_t length = strlen(start);
    while (length > 0 && start[length - 1] == ' ')
        start[--length] = 0;
    int count = taaj_ui_list_count(list);
    if (length == 0 || count < 0 || count >= LINES_MAX) {
        say("nothing added");
        return;
    }
    int row = taaj_ui_list_append(list, start);
    must(row, "the new line");
    if (row >= 0)
        must(taaj_ui_list_select(list, row), "the new line selected");
    must(taaj_ui_entry_set_text(field, ""), "the field emptied");
    const char *lines = count + 1 == 1 ? "line" : "lines";
    /* A label's text changed. */
    char counted[48];
    snprintf(counted, sizeof counted, "%d %s. Type another.", count + 1, lines);
    must(taaj_ui_label_set_text(hint, counted), "the label");
    say("added: %s (%d %s)", start, count + 1, lines);
}

/* Enter (or a click on the selected row) on a row of the list. */
static void line_chosen(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)data;
    char text[FIELD_MAX * 4 + 1] = "";
    int got = taaj_ui_list_get(list, event->index, text, sizeof text);
    if (got < 0) {
        must(got, "the chosen line");
        return;
    }
    say("chosen: %s", text);
}

/* ---- About: a window of its own ------------------------------------------ */

static void about_close(void) {
    if (about != NULL) {
        must(taaj_ui_widget_destroy(about), "the About window");
        about = NULL;
        say("about closed");
    }
}

static void about_ok(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    about_close();
}

/* A key the About window's widgets did not take: Escape closes it (its OK
   button has the focus, so Enter presses it). */
static void about_key(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)data;
    if (event->key == TAAJ_UI_KEY_ESCAPE)
        about_close();
}

/* Its close box: closed as by OK. */
static void about_closebox(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    about_close();
}

/* Change: what About shows - any widgets, as in the main window. */
static void about_open(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    if (about != NULL)
        return;
    about = taaj_ui_window_new(app, "About " TITLE, 320, 110);
    if (about == NULL) {
        say("no About window: %s", taaj_ui_strerror(taaj_ui_last_error()));
        return;
    }
    taaj_ui_widget *box = taaj_ui_box_new(app, 1, 12, 12);
    taaj_ui_widget *ok = taaj_ui_button_new(app, "OK");
    must(taaj_ui_box_add(box, taaj_ui_label_new(app, ABOUT), 1), "About's words");
    must(taaj_ui_box_add(box, ok, 0), "About's OK");
    must(taaj_ui_window_set_child(about, box), "About's box");
    must(taaj_ui_signal_connect(ok, TAAJ_UI_SIGNAL_CLICKED, about_ok, NULL), "About's OK");
    must(taaj_ui_signal_connect(about, TAAJ_UI_SIGNAL_KEY, about_key, NULL), "About's keys");
    must(taaj_ui_signal_connect(about, TAAJ_UI_SIGNAL_CLOSE, about_closebox, NULL), "About's close box");
    must(taaj_ui_widget_grab_focus(ok), "About's focus");
    say("about shown");
}

/* ---- the main window -------------------------------------------------------- */

static void quit(void) {
    say("closed");
    must(taaj_ui_app_quit(app), "the end");
}

static void quit_clicked(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    quit();
}

/* A key nothing in the main window took: Escape closes About if it is
   open, and otherwise ends the program, as Ctrl+Q does. Change: keys of
   your own. */
static void on_key(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)data;
    if (event->key == TAAJ_UI_KEY_ESCAPE && about != NULL)
        about_close();
    else if (event->key == TAAJ_UI_KEY_ESCAPE || ((event->modifiers & TAAJ_UI_MOD_CONTROL) && event->key == 'q'))
        quit();
}

/* The accent line: drawn in the theme's accent colour, and again by the
   library whenever the theme changes. Change: draw anything of your own in
   a drawing area, in the theme's colours (taaj_ui_canvas_set_theme_color),
   never a colour of your own - so that it follows light, dark and high
   contrast. */
static void draw_accent(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)data;
    must(taaj_ui_canvas_set_theme_color(event->canvas, TAAJ_UI_COLOR_ACCENT), "the accent");
    must(taaj_ui_canvas_fill_rect(event->canvas, 0, 0, event->width, event->height), "the accent line");
}

/* Light, dark, high contrast or the accent changed: the widgets are drawn
   again by the library; anything the program keeps of the theme is read
   again here. */
static void on_theme(taaj_ui_widget *widget, const struct taaj_ui_event *event, void *data) {
    (void)widget;
    (void)event;
    (void)data;
    say("theme: %s", theme_name());
}

static taaj_ui_widget *button(const char *label, taaj_ui_callback clicked) {
    taaj_ui_widget *made = taaj_ui_button_new(app, label);
    must(taaj_ui_signal_connect(made, TAAJ_UI_SIGNAL_CLICKED, clicked, NULL), label);
    return made;
}

int main(void) {
    app = taaj_ui_app_new("@NAME@");
    if (app == NULL) {
        fprintf(stderr, "@NAME@: %s\n", taaj_ui_strerror(taaj_ui_last_error()));
        return 1;
    }
    window = taaj_ui_window_new(app, TITLE, WIDTH, HEIGHT);
    if (window == NULL) {
        /* A serial terminal: there is no display. */
        fprintf(stderr, "@NAME@: no window: %s\n", taaj_ui_strerror(taaj_ui_last_error()));
        taaj_ui_app_destroy(app);
        return 1;
    }

    /* The layout: boxes in boxes, each child its own size unless added
       with expand 1 (a share of what is left). Change: the widgets, their
       words and their order - Tab goes through them in the order added. */
    taaj_ui_widget *column = taaj_ui_box_new(app, 1, 8, 12);
    taaj_ui_widget *top = taaj_ui_box_new(app, 0, 8, 0);
    taaj_ui_widget *line = taaj_ui_box_new(app, 0, 8, 0);
    taaj_ui_widget *accent = taaj_ui_drawing_new(app, 0, ACCENT_LINE, 0);
    field = taaj_ui_entry_new(app, FIELD_MAX);
    list = taaj_ui_list_new(app);
    must(taaj_ui_box_add(top, button("About", about_open), 0), "About");
    must(taaj_ui_box_add(top, button("Quit", quit_clicked), 0), "Quit");
    must(taaj_ui_box_add(line, field, 1), "the field");
    must(taaj_ui_box_add(line, button("Add", add_line), 0), "Add");
    must(taaj_ui_box_add(column, top, 0), "the top row");
    must(taaj_ui_box_add(column, accent, 0), "the accent line");
    hint = taaj_ui_label_new(app, "Type a line, then Enter or Add.");
    must(taaj_ui_box_add(column, hint, 0), "the label");
    must(taaj_ui_box_add(column, line, 0), "the field's row");
    must(taaj_ui_box_add(column, list, 1), "the list");
    must(taaj_ui_window_set_child(window, column), "the column");

    /* The signals: what happens, and which function answers. */
    must(taaj_ui_signal_connect(field, TAAJ_UI_SIGNAL_ACTIVATE, add_line, NULL), "Enter");
    must(taaj_ui_signal_connect(list, TAAJ_UI_SIGNAL_ACTIVATE, line_chosen, NULL), "a row chosen");
    must(taaj_ui_signal_connect(accent, TAAJ_UI_SIGNAL_DRAW, draw_accent, NULL), "the accent's drawing");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_KEY, on_key, NULL), "the keys");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_CLOSE, quit_clicked, NULL), "the close box");
    must(taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_THEME, on_theme, NULL), "the theme");
    must(taaj_ui_widget_grab_focus(field), "the focus");

    /* Drawn once, so that the widgets have their places; then said, for
       the boot test, which looks at the accent line where this says. */
    must(taaj_ui_app_iterate(app, 0), "the first drawing");
    int32_t x = 0, y = 0;
    uint32_t w = 0, h = 0;
    must(taaj_ui_widget_get_rect(accent, &x, &y, &w, &h), "the accent line's place");
    say("window open, %dx%d; accent line at (%d, %d) %ux%u", WIDTH, HEIGHT, (int)x, (int)y, (unsigned)w, (unsigned)h);
    say("theme: %s", theme_name());

    int result = taaj_ui_app_run(app);
    must(taaj_ui_app_destroy(app), "the app");
    return result == 0 ? 0 : 1;
}
'''

MANIFEST = '''# @NAME@: @TITLE@ - made by tools/new-app.py (docs/app-guide.md, "The
# template"). What it may ask for, one `uses SERVICE` a line: a window,
# and nothing else. Change: `uses files` to read and write files itself
# (the file chooser needs nothing more than windows).
uses windows
'''

ENTRY = '''# @NAME@: @TITLE@ - made by tools/new-app.py (docs/app-guide.md, "The
# template"): its entry in the panel's menu, shown when @NAME@ is installed
# (gui::apps, OPTIONAL). Change: name (what the menu shows), icon (one of
# the desktop's, the guide lists them) and category (the menu's group).
name @TITLE@
program @NAME@
icon app
category accessories
'''

# The boot test: the same for both but for what is typed to reach About
# and where the accent line is read from. Written as greet's step in
# kernel64/scripts/edit-test.sh is: keys typed, each waiting for a line
# the program writes to the log.
TEST_HEAD = '''#!/bin/sh
# @NAME@-test.sh - @NAME@'s boot test, made by tools/new-app.py with the
# application (docs/app-guide.md, "The template"). Run it with
#
#   make app64-test APP=@NAME@
#
# which builds the system, makes a test disk with @NAME@ on it and calls
#
#   usage: @NAME@-test.sh IMAGE DISK LOG
#
# The steps, NAME being @NAME@ (each key waits for the line it writes to
# the log before the next is typed - change them as it changes):
#
#   NAME &                      started from the shell: its window opens
#   milk, Enter                 a line added (typed as Ctrl+J: the boot
#                               script counts every Enter - ret - it types
#                               as a command for the shell)
#   eggs, Tab, space            the Add button pressed by the keyboard
#                               - then a picture of the screen
@ABOUT_STEPS@
#   Escape                      it ends
#   display contrast on         high contrast
#   Ctrl+Escape, NAME, Enter    started again from the panel's menu (its
#                               entry, gui/apps/optional/@NAME@.entry), in
#                               high contrast - Enter once the menu has
#                               chosen @TITLE@
#   Ctrl+Q, display contrast off, echo done
#                               it ends; the shell has the keys again
#
# Then the log is read for every step, and the picture for the window:
# its background and the accent line in the dark theme's colours.

set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
SCRIPTS=${TEST_SCRIPTS:-$ROOT/kernel/kernel64/scripts}
APP=@NAME@
# The window's size, as the program says it (WIDTH, HEIGHT).
SIZE=480x360

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

said() {
    grep -aEq "$1" "$LOG" || fail "$2"
}

keys() { python3 -I "$SCRIPTS/key-names.py" "$1"; }

PICTURE="$LOG.window.ppm"
rm -f "$PICTURE"

steps="$(keys "$APP") spc shift-7 ret see:[$APP],window"
steps="$steps $(keys 'milk') ctrl-j see:[$APP],added:,milk"
steps="$steps $(keys 'eggs') tab spc see:[$APP],added:,eggs"
# The display shows what was drawn at its next frame: a moment, then the
# picture.
steps="$steps pause !screendump,$PICTURE"
'''

RUST_ABOUT_STEPS = '''#   Ctrl+B, Right, Enter        the menu bar opened, Help, About (Enter
#                               typed as Ctrl+J): the dialog
#   Escape                      the dialog closed'''
C_ABOUT_STEPS = '''#   Shift+Tab three times, space
#                               back past the field and Quit to About:
#                               its window
#   Escape                      the About window closed'''

RUST_TEST_ABOUT = '''steps="$steps ctrl-b see:[$APP],menu,bar,opened right ctrl-j see:[$APP],about,shown esc see:[$APP],about,closed"
'''
C_TEST_ABOUT = '''steps="$steps shift-tab shift-tab shift-tab spc see:[$APP],about,shown esc see:[$APP],about,closed"
'''

TEST_TAIL = '''steps="$steps esc see:[$APP],closed"
steps="$steps $(keys 'display contrast on') ret see:high,contrast,on"
steps="$steps ctrl-esc see:menu,opened $(keys "$APP") next:chosen,@TITLE_WORDS@ ret next:menu:,start,$APP next:[$APP],window next:[$APP],theme:,high,contrast"
steps="$steps ctrl-q next:[$APP],closed $(keys 'display contrast off') ret next:high,contrast,off"
steps="$steps $(keys 'echo done') ret ~"

echo "Booting x86_64 to drive $APP (log: $LOG)..."
DISK="$DISK" SMP=1 KEYS="$steps" "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 120

said "\\\\[$APP\\\\] window open, $SIZE" "$APP did not open its window"
said "\\\\[$APP\\\\] theme: dark" "$APP did not start in the dark theme"
said "\\\\[$APP\\\\] added: milk \\\\(1 line\\\\)" "Enter in the field did not add milk"
said "\\\\[$APP\\\\] added: eggs \\\\(2 lines\\\\)" "Tab to Add and space did not add eggs"
said "\\\\[$APP\\\\] about shown" "About was not shown"
said "\\\\[$APP\\\\] about closed" "Escape did not close About"
said "\\\\[display\\\\] menu: start $APP" "the panel menu's entry did not start $APP"
said "\\\\[$APP\\\\] theme: high contrast" "$APP, started in high contrast, did not say so"
[ "$(grep -ac "\\\\[$APP\\\\] closed" "$LOG")" -eq 2 ] || fail "$APP did not end twice (Escape, then Ctrl+Q)"
said '\\\\[shell\\\\] line: "echo done"' "the keys did not go back to the shell"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"

# The picture: where the window is (the display says), its content 1 in
# and 23 down inside its frame; a point near its bottom-left corner, in
# the margin, is the window's background, and the accent line is the
# accent - the dark theme's and the system's default accent.
[ -s "$PICTURE" ] || fail "no picture of the screen"
AT=$(grep -aoE "\\\\[display\\\\] window [0-9]+ \\"@TITLE_ERE@\\" opened, $SIZE at \\\\([0-9]+, [0-9]+\\\\)" "$LOG" | head -n 1 | grep -oE '\\\\([0-9]+, [0-9]+\\\\)$' | tr -d '(),')
set -- $AT
[ $# -eq 2 ] || fail "the display did not say where $APP's window is"
X=$(($1 + 1))
Y=$(($2 + 23))
@ACCENT_AT@
python3 -I "$SCRIPTS/check-pixels.py" "$PICTURE" \\
    "$((X + 4)),$((Y + 356))=283044:the window's background" \\
    "$((X + @ACCENT_X@)),$((Y + ACCENT_Y + 1))=E8A838:the accent line" || fail "$APP's window is not drawn as it should be"
exit 0
'''

RUST_ACCENT_AT = '''# The accent line's top, as the program says it ("accent line at y N").
ACCENT_Y=$(grep -aoE "\\\\[$APP\\\\] window open, $SIZE; accent line at y [0-9]+" "$LOG" | head -n 1 | sed 's/.* //')
[ -n "$ACCENT_Y" ] || fail "$APP did not say where its accent line is"'''
C_ACCENT_AT = '''# The accent line's top, as the program says it ("accent line at (X, Y)").
ACCENT_Y=$(grep -aoE "\\\\[$APP\\\\] window open, $SIZE; accent line at \\\\([0-9]+, [0-9]+\\\\)" "$LOG" | head -n 1 | sed 's/.*, \\\\([0-9]*\\\\))$/\\\\1/')
[ -n "$ACCENT_Y" ] || fail "$APP did not say where its accent line is"'''


def boot_test(c):
    text = TEST_HEAD.replace("@ABOUT_STEPS@", C_ABOUT_STEPS if c else RUST_ABOUT_STEPS)
    text += C_TEST_ABOUT if c else RUST_TEST_ABOUT
    tail = TEST_TAIL
    tail = tail.replace("@ACCENT_AT@", C_ACCENT_AT if c else RUST_ACCENT_AT)
    tail = tail.replace("@ACCENT_X@", "20" if c else "8")
    # The templates double every backslash once more than the script
    # needs, so that this file can be read: undone here.
    return text + tail.replace("\\\\", "\\")


# ---- the plan: what is made, and where ------------------------------------


def insert_manifest(text, name):
    """list.rs with NAME's line, in byte order of the names."""
    start = text.find(MANIFESTS_START)
    if start < 0:
        raise Refused(f"user/manifests/list.rs: no line {MANIFESTS_START!r}")
    end = text.find("\n];", start)
    lines = text[start:end].split("\n")
    entry = re.compile(r'^    \("([^"]+)", include_str!\("[^"]+"\)\),$')
    at = None
    for n, line in enumerate(lines[1:], 1):
        found = entry.match(line)
        if not found:
            continue
        if found.group(1) == name:
            raise Refused(f"user/manifests/list.rs names {name} already")
        if at is None and found.group(1).encode() > name.encode():
            at = n
    new = f'    ("{name}", include_str!("{name}.manifest")),'
    lines.insert(at if at is not None else len(lines), new)
    return text[:start] + "\n".join(lines) + text[end:], new


def insert_optional(text, name):
    """gui/src/apps.rs with NAME's entry last in OPTIONAL (the menu sorts
    them itself: by group, then by name)."""
    start = text.find(OPTIONAL_START)
    if start < 0:
        raise Refused(f"gui/src/apps.rs: no line {OPTIONAL_START!r}")
    end = text.find("\n];", start)
    if f'"{name}.entry"' in text[start:end]:
        raise Refused(f"gui/src/apps.rs's OPTIONAL names {name}.entry already")
    new = f'    ("{name}.entry", include_str!("../apps/optional/{name}.entry")),'
    return text[:end] + "\n" + new + text[end:], new


def insert_makefile(text, name, title, c):
    """The Makefile with NAME's line just above the marker."""
    lines = text.split("\n")
    if lines.count(MAKEFILE_MARKER) != 1:
        raise Refused(f"Makefile: the line {MAKEFILE_MARKER!r} is not there once (it marks where the applications' lines go)")
    variable = "C_APP_PROGRAMS" if c else "APP_PROGRAMS"
    for line in lines:
        found = re.match(r"^\s*(?:C_)?APP_PROGRAMS\s*\+?=(.*)$", line)
        if found and name in found.group(1).split():
            raise Refused(f"Makefile: {name} is in the applications' lists already: {line.strip()}")
    new = [f"# {name}: {title} (tools/new-app.py{', in C' if c else ''}).", f"{variable} += {name}"]
    at = lines.index(MAKEFILE_MARKER)
    return "\n".join(lines[:at] + new + lines[at:]), "\n".join(new)


def plan(name, title, c, root):
    """What would be made: (files created: [(path, text, mode)], lines
    added: [(path, new whole text, the lines added)]). Refused if
    anything is in the way; nothing is written here."""
    check_name(name, root)
    check_title(title, root)
    source = (f"taajui/c/{name}.c", fill(C_APP, name, title), 0o644) if c else (f"user/src/bin/{name}.rs", fill(RUST_APP, name, title), 0o644)
    creates = [
        source,
        (f"user/manifests/{name}.manifest", fill(MANIFEST, name, title), 0o644),
        (f"gui/apps/optional/{name}.entry", fill(ENTRY, name, title), 0o644),
        (f"tools/app-tests/{name}-test.sh", fill(boot_test(c), name, title), 0o755),
    ]
    for path, _, _ in creates:
        if os.path.lexists(os.path.join(root, path)):
            raise Refused(f"{path} is there already: nothing is overwritten")
    edits = []
    for path, change in (("user/manifests/list.rs", lambda t: insert_manifest(t, name)),
                         ("gui/src/apps.rs", lambda t: insert_optional(t, name)),
                         ("Makefile", lambda t: insert_makefile(t, name, title, c))):
        if not os.path.exists(os.path.join(root, path)):
            raise Refused(f"{path} is not there: is {root} a TheTaaJ tree?")
        text, added = change(read(root, path))
        edits.append((path, text, added))
    return creates, edits


def apply(root, creates, edits):
    """Writes the plan. The new files first, each only if still not there
    (O_EXCL); then the three changed files, each written whole to a
    temporary file beside it and renamed over it. On any failure what was
    done is undone, and the failure raised."""
    made, replaced, directories = [], [], []
    temporary = None
    try:
        for path, text, mode in creates:
            full = os.path.join(root, path)
            missing = os.path.dirname(full)
            while not os.path.isdir(missing):
                directories.append(missing)
                missing = os.path.dirname(missing)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "x", encoding="utf-8") as f:
                made.append(full)
                f.write(text)
            os.chmod(full, mode)
        for path, text, _ in edits:
            full = os.path.join(root, path)
            with open(full, encoding="utf-8") as f:
                before = f.read()
            handle, temporary = tempfile.mkstemp(dir=os.path.dirname(full), prefix=".new-app-")
            with os.fdopen(handle, "w", encoding="utf-8") as f:
                f.write(text)
            os.chmod(temporary, os.stat(full).st_mode & 0o7777)
            os.replace(temporary, full)
            temporary = None
            replaced.append((full, before))
    except BaseException:
        if temporary is not None and os.path.exists(temporary):
            os.remove(temporary)
        for full, before in reversed(replaced):
            with open(full, "w", encoding="utf-8") as f:
                f.write(before)
        for full in reversed(made):
            os.remove(full)
        # The directories it made for them (tools/app-tests/), innermost first.
        for directory in directories:
            if os.path.isdir(directory) and not os.listdir(directory):
                os.rmdir(directory)
        raise


def new_directories(root, creates):
    """The directories the new files need that are not there, outermost
    first (tools/app-tests/ for the first application)."""
    found = []
    for path, _, _ in creates:
        parts = os.path.dirname(path).split("/")
        for n in range(1, len(parts) + 1):
            directory = "/".join(parts[:n])
            if directory not in found and not os.path.isdir(os.path.join(root, directory)):
                found.append(directory)
    return found


def report(name, c, creates, edits, dry, directories):
    verb = "Would make" if dry else "Made"
    out = [f"{verb} {name}, a {'C (libtaajui)' if c else 'Rust'} application:"]
    out += [f"  new dir  {directory}/" for directory in directories]
    out += [f"  new      {path}" for path, _, _ in creates]
    for path, _, added in edits:
        first, *rest = added.split("\n")
        out.append(f"  changed  {path}: + {first}")
        out += [f"{'':{len(path) + 13}}+ {line}" for line in rest]
    if dry:
        out.append("Nothing was written (--dry-run).")
        return "\n".join(out)
    build = "make user64" + (" taajui64" if c else "")
    source = creates[0][0]
    out += [
        "",
        "To take it all away again: delete the new files (and directories)",
        "above, and the lines marked + from the changed ones",
        "(`git checkout -- FILE` if they had no other changes).",
        "",
        "Next:",
        f"  1. Build:   {build}   (for AArch64: make {'taajui-aarch64' if c else 'user-aarch64'})",
        "  2. Run:     make run64; in its terminal type `" + name + " &`, or open",
        f"              the panel's menu (Ctrl+Escape) and type {name}",
        f"  3. Edit:    {source} - every part has a comment",
        "              marked \"Change:\"; docs/app-guide.md explains the pieces",
        f"  4. Test:    make app64-test APP={name}   (the boot test,",
        f"              tools/app-tests/{name}-test.sh: change it with the app)",
    ]
    return "\n".join(out)


def main(argv):
    parser = argparse.ArgumentParser(prog="new-app.py", description="A new windowed application for TheTaaJ, from the app template.")
    parser.add_argument("name", help="the program's name: lowercase letters, digits and '-'")
    parser.add_argument("--title", help="what the menu shows and the window's title (default: the name, capitalised)")
    parser.add_argument("--c", action="store_true", help="a C application on libtaajui instead of a Rust one")
    parser.add_argument("--dry-run", action="store_true", help="only say what would be made")
    parser.add_argument("--root", default=DEFAULT_ROOT, help="the tree to write into (default: this script's)")
    arguments = parser.parse_args(argv)
    root = os.path.abspath(arguments.root)
    title = arguments.title if arguments.title is not None else default_title(arguments.name)
    try:
        creates, edits = plan(arguments.name, title, arguments.c, root)
        directories = new_directories(root, creates)
        if not arguments.dry_run:
            apply(root, creates, edits)
    except Refused as why:
        print(f"new-app: refused: {why}. Nothing was written.", file=sys.stderr)
        return 1
    except OSError as error:
        print(f"new-app: {error}. Nothing was left written.", file=sys.stderr)
        return 1
    print(report(arguments.name, arguments.c, creates, edits, arguments.dry_run, directories))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
