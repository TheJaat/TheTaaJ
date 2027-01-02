# Making a windowed application for TheTaaJ

## Quick start

```sh
tools/new-app.py myapp                 # a Rust application (--c: one in C on libtaajui)
make user64                            # a quick check that it compiles (the user programs; + taajui64 for C)
make run64                             # build everything and boot; in the terminal it opens with: myapp &
make app64-test APP=myapp              # its boot test: builds the system, boots a PC (minutes)
```

`tools/new-app.py` writes a small working application - a window with a label, a text field, a button, a list, a menu bar and an About dialog (in C: About and Quit buttons, and an About window) - registers it (its manifest, its menu entry, the Makefile), writes its boot test, and prints what it made and what to do next. Edit `user/src/bin/myapp.rs` (`taajui/c/myapp.c` with `--c`): every part has a comment marked "Change:". The `&` after the name gives the shell back while the window is open. The boot test's log is `build/app64-myapp.log`; on a machine others share, run it under the test lock as any boot test. `--title "My App"` gives what the menu shows; `--dry-run` only says what it would make. It never overwrites anything. More in "The template" below.

## The guide

This guide makes a small application step by step: `greet`, a window with a field for a name, a button and a greeting (`user/src/bin/greet.rs`). It is built only on the toolkit's **stable interface**, version 1 (`gui::toolkit::VERSION`). The boot test `edit64-test` starts it, types a name and checks the greeting, so the guide and the program cannot drift apart unnoticed.

## What you need

- A TheTaaJ tree that builds: `make run64` boots it and the panel's menu (top left) starts programs.
- Rust, as the rest of TheTaaJ uses it (`no_std`, with `alloc`). Applications live in `user/src/bin/` and are built with every other program by `make user64` (`make user-aarch64` for AArch64).

## The pieces

| Piece | What it is | Where |
|---|---|---|
| `taaj::app::App` | Your window: opened on the window server, its events turned into keys, pointer reports, Escape, the close box; the theme, the fonts and the screen reader | `user/src/app.rs` |
| `gui::widgets` | What a window is made of: `Form` (the widgets and the keyboard's focus), `TextField`, `List`, `Menu`, `MenuBar`, `Dialog`, `Tree`, labels; the layout helpers `column`, `row`, `inset` | `gui/src/widgets.rs` |
| `gui::toolkit` | `Button`, `Label` (and `draw_large`, 1.1), `Theme` (the colours, asked by `Role`; sizes by `Metric`, 3.1), text sizes | `gui/src/toolkit.rs` |
| `gui::text::Key` | A key: a character, Enter, the arrows, Ctrl with a letter | `gui/src/text.rs` |
| The window protocol | What `App` speaks with the window server; you need not speak it yourself | `idl/window.idl`, `docs/protocols/` |

## Step by step

The whole program is `user/src/bin/greet.rs`; its comments are numbered as the steps here.

1. **The program.** `#![no_std]`, `#![no_main]`, `extern crate alloc;` and `taaj::program!(main);`. `main` returns the exit code, an `i64`.
2. **The window's size**, in pixels of what you draw (the window server adds the frame and the title).
3. **The widgets' places in the form**: constants, so that an event's index says which widget it was.
4. **The window**: `App::open(b"greet", WIDTH, HEIGHT)`. It fails only when there is no window server (a serial terminal); say so on standard error and end.
5. **The layout**: `column(inset(app.bounds(), 16), &[Size::Fixed(28), Size::Fixed(32), Size::Fill(1)], 12)` cuts the window into three rows with a margin of 16 and gaps of 12; `Size::Fill` takes what is left. Put a `TextField`, a `Button` and a `Label` in them, make a `Form` of them, give the field the focus (`set_focus`), and `app.draw(&form)`.
6. **The events.** `app.next()` waits for the next one. Give keys and the pointer to the form (`form.key`, `form.pointer`): it moves the focus with Tab, types into the field, presses the button, and says what happened as a `FormEvent`. Then do the application's work:
   - `FormEvent::Submitted(NAME)` (Enter in the field) or `FormEvent::Clicked(GREET)`: read `form.field(NAME)`'s text, change the label's text, `app.say` it for the screen reader, `app.draw(&form)`.
   - `AppEvent::Escape` or `AppEvent::Close`: end. `AppEvent::Gone`: the window server is gone; end.
   - `AppEvent::Theme`: the user switched light, dark or high contrast and `app.theme` is the new one: draw everything again.
   - Anything else that the form says changed (`Redraw`, `Changed`): draw again.
7. **Keep the work apart from the window**: `greeting(name)` is a plain function. Anything worth testing belongs in such functions, or in a crate of its own that `cargo test` runs on the host (as `gui::calc` is for `calc`).

**More than a form (1.1).** A program that shows time passing waits with `app.next_until(tick)`, which gives the next event or None at the tick: draw again then. One that has more than a form can show - a month's days, a large clock - draws it with `app.draw_with(&form, |surface, theme, glyphs, format| ...)`: a `Grid` (`grid.draw(...)`, its `key` and `pointer` given what the form does not take), or `Label { rect }.draw_large(surface, text, scale, theme)`. `app.attention()` marks the window's task bar button; `app.notify(text)` shows a notification. `clock` and `calendar` use them all.

**Files, through the chooser (2.0).** A program need not have the files at all: `app.choose_open(title)` or `app.choose_save(title, suggested)` (a plain name, never a path) asks the file chooser, a service of its own, and the user picks in the chooser's window - nothing else can pick for them. The answer is `AppEvent::Chosen { status, name, file }`: `Picked` with the one file, open only to read (an open) or only to write (a save: an empty file beside the one chosen); `Cancelled`; `Refused` (one request at a time per window, or its session ended); `Failed` (the chooser could not serve it: no window, too many saves waiting, the chooser gone). After writing a save, `app.saved(true)` - the chooser then puts it in place of the old file in one step; `app.saved(false)`, or the program ending, leaves the old file as it was. `paint`, `edit`, `view`, `video` and `player` with no FILE work so (a FILE on the command line is still opened, and `edit FILE` saves over that one file). What the chooser reaches is its session's: a user's session has a chooser holding only their view, an administrator's one holding the whole disk (k279-chooser-1), each starting in its user's home; a program never says where it starts. In the chooser's window a link is shown as what it leads to (a folder can be entered), and a folder that cannot be listed or a file that cannot be opened or written is said there - the choice goes on, so a program is not answered `Failed` for it.

**Animation: drawing frame after frame (window-frames-1).** A program that draws continuously - a game, a 3-D view, a film - should draw a frame only when the last one has reached the screen: the display composes at most once a tick (10 ms), and a frame drawn sooner is drawn over before anyone sees it. It asks rather than guesses. Outside the toolkit, on `taaj::window::Window`: draw, then `window.present(rect)` (the damage, and a frame request: "tell me when this is shown"); wait for events with `while window.event_before_frame() { ... window.event(...) ... }` until the next frame is due (the answer, then the moment to start so it is presented just before the display's next composition) - every event read passes it to the window's pacer - then draw the next. `window.frame_stats()` says how many the display showed, threw away (drawn over) or throttled, and the time from present to screen. `gldemo` is the example. From C, `taaj/window.h` has the same: `taaj_window_present`, `taaj_window_until_frame` (milliseconds to wait, 0 to draw), `taaj_window_frame_stats`, and the answers as `TAAJ_WINDOW_SHOWN` events; Mesa's `glwindow` (`ports/mesa`) uses them. A minimised window, or any while the screen is off, is answered once a second, not shown - it goes on, slowly, rather than stop. A display that does not answer (older than the request) is met with the old pacing, one frame a tick. Applications on `App` that draw only on events need none of it.

**Sharp on a high-DPI monitor (desktop-k232-1).** A monitor may be doubled or tripled (a 4K panel, or `display scale 2` in the shell): your window then shows twice as big, each of its pixels a square of four. To be sharp, draw at the monitor's scale. Outside the toolkit, on `taaj::window::Window`: `window.scales()` once, after opening, says you can. The display then sends `Event::Scale(s)` - answer `window.scaled(s)` at once - and a `Resize` to `s` times your size: draw everything `s` times bigger in it (`window.scale()` says the scale). Moved to a monitor of another scale, you are told again; the window's size on the screen does not change. Every position the display gives you (the pointer, the wheel) is in your own pixels, and so is everything you send (damage, the caret). A program that never calls `scales` is drawn at 1 and enlarged, as before. `sharp` (`user/src/bin/sharp.rs`) is the example. Applications on `App` do not ask yet.

**Files dropped on your window (desktop-k232-1, K233).** `window.drops(true)` says your window takes dropped files. A file dragged from the file manager and let go over your window then comes as `Event::Dropped { writable, name }` with the file itself: `window.dropped()` gives its handle, and `taaj::files::File::from_handle` reads it - no `uses files` in your manifest is needed, and you get exactly that file, never a path. `writable` false (what the file manager gives) means it is open only to read: a write is refused. A window that does not call `drops` gets the file's path as text, as a paste, and no file. To drag a file yourself, while the user's press in your window is held: `window.drag(text)` and `window.drag_file(handle, writable, name)` - a handle you opened (open it read-only unless the user's action means writing) and its plain name.

**The theme: colours by role (3.1, `k275-theme-1`).** The user picks dark, light or high contrast in Settings, and may switch while your program runs. Draw anything of your own in the theme's colours, asked by what they are for - `app.theme.role(Role::Text)`, never `app.theme.text` - and draw again on `AppEvent::Theme`:

```rust
use gui::toolkit::{Metric, Role};

fn draw_chart(surface: &mut Surface, theme: &Theme, bars: &[u32]) {
    surface.fill(surface.bounds(), theme.role(Role::Window));
    let row = theme.metric(Metric::ListRow);
    for (n, &length) in bars.iter().enumerate() {
        let colour = if n == 0 { theme.role(Role::Accent) } else { theme.role(Role::Edge) };
        surface.fill(Rect::new(8, (n as u32 * row) as i32 + 4, length, row - 8), colour);
    }
}
// in the loop: AppEvent::Theme => app.draw_with(&form, |s, theme, _, _| draw_chart(s, theme, &bars)),
```

What you may rely on, within one major version:

- **The roles** (`gui::toolkit::Role`) and what each is for: `Window` (a window's background), `Text` (text on it), `Accent` (the system's colour: a cursor, a mark), `Button`, `ButtonPressed`, `ButtonText`, `Edge` (a field's or button's edge without the focus), `Focus` (the edge of what has the focus), `Selection` and `SelectionUnfocused` (a list's selected row, with and without the focus), `SelectionText` (text on either), `TextSelection` (behind selected text; the text on it stays `Text`), `Border` (a line between parts, a scroll bar's track), `Alert` (something wrong or dangerous). Each has a number (`Role::code`, `Role::from_code`) that never changes and is never reused: libtaajui's `TAAJ_UI_COLOR_*` are the same numbers.
- **Readable pairs**: in every theme `Text` on `Window` and on `TextSelection`, `ButtonText` on `Button` and `ButtonPressed`, and `SelectionText` on `Selection` and `SelectionUnfocused` are at least 4.5:1 (WCAG AA; a host test holds every theme to it).
- **The sizes** (`Theme::metric`): `TextHeight`, `CellWidth` (one character's advance), `LineHeight` (an editor's line), `ListRow`, `ScrollBar`. The same in every theme today; asked of the theme so that a theme with larger text can change them.
- **`Theme::of(format, looks)`**: the theme for given looks, to draw outside `App` (a picture saved to a file in the user's colours).

What you may **not** rely on: what colour a role is (it changes with the theme, and may change between versions: a palette was made more readable in 3.1), `Theme`'s fields (the window server's own names, e.g. `title_focused`), and its other constructors. New roles and sizes come at the end in a minor version: both enums are `#[non_exhaustive]`, so a `match` on a `Role` has a `_` arm.

Write to the kernel's log with a `[name]` prefix (`taaj::debug_write`), as greet's `log!` does: it is what the boot tests read, and what you read when something goes wrong.

## Putting it on the disk

1. **Its manifest**: `user/manifests/greet.manifest` says what the program may ask for, one `uses SERVICE` a line. A windowed application needs `uses windows`; one that reads or writes files `uses files` (and `tmp`, `mnt`, ... for those trees). A program without one gets an empty manifest (`pkgtool programs`): write one.
2. **The disk's list**: add a line `APP_PROGRAMS += NAME` in the `Makefile` (an application goes on the run disks, and on the test disks of the tests that use it - `make-test-disk`'s third argument - not on every test disk: each app carries the toolkit and the text shaper, ~0.5 MB). The disk builder then signs it into the system's package (`pkgtool programs ... --manifests user/manifests`), with the key in `SIGNING_KEY` (docs/signatures.md).
3. **Run it**: `make run64`, then `greet &` in the terminal.
4. **A package of its own**, for a program that is not part of the system: `tools/pkgtool` packs and signs it, and `pkg add FILE` on TheTaaJ puts it in use (entry 357). Put the program at `bin/NAME` in the package and give the package its manifest:

   ```sh
   pkgtool pack greet-1.0.0.pkg --key KEY.seed --name greet --version 1.0.0 \
       --manifest greet.manifest --dir bin --file bin/greet=greet
   ```

   It is then `/system/bin/greet`, and `greet` typed in a shell starts it (`j99-system-1`):
   - **Where a name is looked for:** `/`, then `/bin`, then `/system/bin`. The system's programs come first, so a package cannot replace `ls` or `pkg` by carrying a program of that name: pick a name the system does not have. Tab, `type NAME` and `command -v NAME` look in the same places.
   - **What it is given:** its package's manifest (`--manifest`), not one of `user/manifests`. One package has one manifest, for every program in it. The shell checks, at every start, that the bytes it read are the ones the package signed (the file's SHA-256 in the package's signed table, which `/system` gives as the attribute `taaj:grants` together with the manifest).
   - **What it may ask for:** what a user's own program may (`audio`, `dev`, `files`, `files.look`, `init`, `net`, `proc`, `tmp`, `tmp.look`, `windows`) and `packages`, for its own files in `/system`. Nothing that administers. A manifest that asks for anything else gives the program no names at all, and the shell says which name it asked for: `greet: not signed (the manifest of its package asks for "mnt", which no program from a package is given): started with no names`.
   - **What the log says:** `[shell] greet: /system/bin/greet, signed by its package`.
   - **Started from a C program** (`j99-system-2`): `posix_spawnp`, `execvp`, `system()`, `popen` and libc's `sh` look in the same places, in the same order (with no `PATH`; TheTaaJ sets none), and check the same signature. A package's program started so gets its package's manifest's names **that the program starting it has** - nothing can be handed on that the giver does not hold - and none of its starter's mounts: `/tmp` only if its manifest asks for `tmp` and the starter has it. If its bytes or its manifest do not check, it starts with no names and libc says why on standard error: `greet: not signed (...): started with no names`. So a program meant to start package programs that read files read-only should have `uses files.look` beside `uses files` (libc's `sh` does).
5. **In a repository, for the Software window** (K236, appstore-1): a directory of packages with a signed `index` (`pkgtool repo DIR --key KEY.seed --name NAME`) is what `pkg update` and `pkg fetch` read. For the **Software** window to offer a package it must also be **described**: a `details` file beside the index, signed by the index's own key and bound to that one index. `pkgtool` makes it - never by hand - from the packages themselves and a file of your words:

   ```sh
   # about: NAME category WORD, NAME description TEXT (a paragraph a line)
   greet category accessories
   greet description Says hello in a window.
   pkgtool repo DIR --key KEY.seed --name NAME --details about   # or: pkgtool details DIR --key KEY.seed --about about
   ```

   - **The summary** is the package's own (`pkgtool pack --summary`): a package without one cannot be described.
   - **What it may use**, shown on the program's page in plain words (`pkg::grants::WORDS`: "Can open windows", "Can use the network and the internet", ...), is read from the package's manifest; **what it carries** beyond its own programs - `lib/` ("libraries other programs load"), `firmware/`, `apps/` (a menu entry), anything else but `bin/` ("files other programs may read") - from its files. Neither is typed, and the machine's service (`softwared`) refuses a package whose manifest or files are other than described.
   - **Text** may not hide or reorder words: no control, bidirectional, zero-width or other invisible characters, at most 200 bytes of summary, 16 description lines of 1000 bytes, 8 KiB a package (`pkg::details::text_ok`).
   - Every `pkgtool repo` makes a new index, so the details must be made again with it (`--details` does both). An index with no details, or details of another index, can still be taken by `pkg` at the shell; the window then lists its packages but installs none of them.

## Its entry in the panel's menu

The panel's menu (top left, Super or Ctrl+Escape) is read from files (K275, `k275-menu-1`), so an application installed later is in it without the system being built again. An entry is a small text file, one `key value` a line, `#` for a comment:

```text
# greet: the app guide's example
name Greeter
program greet
icon app
category accessories
```

- `program` (needed, unless `open`): the program started - letters, digits and `-`, at most 32. It is all the menu sends: the terminal's shell starts it as it starts a typed name, with its manifest's grants and its signature checked as for any program. There are no arguments, no paths and no command line in an entry.
- `name`: what the menu shows and its search matches - printable ASCII, at most 32 characters (a row shows what fits). The program's name if left out.
- `icon` (ui-polish-1): one of the desktop's own icons, drawn by the display - `terminal`, `files`, `editor`, `calculator`, `settings`, `browser`, `document`, `pictures`, `spreadsheet`, `video`, `music`, `cube`, `clock`, `calendar`, `counter`, `notes`, `paint`, `search`, `mail`, `app` (and the power group's own `lock`, `sleep`, `restart`, `power`). Lowercase letters, digits and `-`, at most 24 (anything else, a path or a picture's name, is passed over and the entry kept); a name this display does not know is taken as left out, so an entry may name an icon a later display adds. Left out: the system's programs have theirs, any other `app`. A package cannot carry a picture of its own as its icon yet.
- `category`: the menu's group - `system`, `accessories`, `office`, `graphics`, `media`, `internet`, `games`, `development`; any other word, or none, is `other`. The menu shows the system's own entries first, then each group in that order, a line between groups (the screen reader says each group's name).
- `open` (desktop-basics-1), in place of `program`: a folder or file the entry opens, as a path Ctrl+clicked in the terminal is - a folder in Files, a picture in `view`, a sound in `player`, a film in `video`. An absolute path of at most 56 characters (what the terminal's message to its shell carries), printable ASCII with no blank, quote or backslash, and no empty, `.` or `..` part; `name` must be given. An entry with both `program` and `open` is refused. The system's optional **Samples** (`gui/apps/optional/samples.entry`, `open /Samples`) is one, shown where the disk has the folder.
- `terminal yes`: a console program (one that draws in a terminal, as WordGrinder does). The menu asks the shell to start it in a new terminal of its own, as `terminal --run NAME` typed would; that terminal's shell stays when the program ends. Any other value, or none, is a program that opens its own window.
- Any other key is passed over, so an entry written for a later display still shows in this one. A key given twice is refused.

Where entries come from:

- **A package**: the file `apps/NAME.entry` in it, which the packages service shows as `/system/apps/NAME.entry`. With `pkgtool`: `--dir apps --file apps/greet.entry=greet.entry`. A path has one owner among the packages in use, so name it after your program. The menu reads `/system/apps` each time it opens: `pkg add` and the next opening shows it, `pkg remove` and it is gone.
- **The system's own** (Terminal, Counter, Calculator, Files, Settings): `gui/apps/*.entry`, built into the display and listed in `gui::apps::BUILTIN` - a CD boot has no /system, and its menu must still start a terminal. A host test fails on a file there that the list does not name.
- **The system's optional ones** (Editor, Pictures, Paint, Clock, Calendar, Search, the music and video players, the web browser, the 3D demo, and in a terminal the word processor, Documents, the spreadsheet and Mail): `gui/apps/optional/*.entry`, listed in `gui::apps::OPTIONAL`, each shown only when its program is installed. The display has no file service: it sees `/system/bin` through the packages service, and for `/bin` the first shell, as it starts, writes the setting `desktop.installed` - the optional programs it would find when typed. The setting only makes entries show; starting one is still the shell's own lookup and signature check, so a forged setting gives nothing but an entry that does not start. `vplay` has no entry: it needs a file, and the video player (`video`) opens the file chooser itself.

The menu lists the system's entries first, in their order, then the rest by group and, in a group, by name - and at the foot of the rows it shows, the display's own power group (Lock, Sleep, Restart, Shut down; desktop-basics-1), which no entry file can name. An entry whose name (case ignored) or program is already listed is left out - a package cannot add a second `terminal` or take the system's place - and so is one that does not parse. Each is said once in the log: `[display] menu: an entry left out - /system/apps/NAME.entry: WHY`. The menu shows up to 24 rows (as many as the screen holds: 21 at 1024x768), the first nine chosen by digit, and its search reaches the rest (64 entries at most).

An entry's program may be one its own package carries in `bin/`: the shell finds it in `/system/bin` (above), after `/` and `/bin`. `gui64-test` starts one so: the package `pcounter`, with `bin/pcounter` and `apps/pcounter.entry`, from its row in the menu.

## Windows, and covering the screen (K125)

- **How many windows.** Each program started from a shell gets a door of its own to the display (k125-lock-1), and may have at most `desktop.window-limit` windows open through it - 16 unless set, 1 to 64; a user's session's door all of its programs together, four times that (at most 96). The setting is guarded: changed only in an administrator's session (`setting set desktop.window-limit N`). One more is refused: the program gets `Event::Refused` with the words "a program may have at most N windows open (desktop.window-limit)", and should say so rather than try again. A program that opens one window never meets the limit.
- **Opening a file with its program.** `Window::open_path("/docs/notes.txt")` asks the desk to open a file or folder as its icons are opened (files-launch-1): the terminal's shell starts the program for its kind (`gui::launcher::opener`: `view`, `edit`, `player`, ...) with that program's own manifest's rights, never yours. It is allowed only when your manifest has a line `opens` (alone, once), your window has the focus, and not more than four in a second; the path must be absolute, printable ASCII with no blank or quote, at most 56 bytes. Nothing answers; the display's log says why it refused one. Files uses it for Open.
- **Full screen.** `Window::fullscreen(true)` asks to cover the whole screen, the panel too. It is allowed only when the program's manifest has a line `fullscreen` (alone, once) and its window has the focus; otherwise the answer is `Event::Fullscreen(FULL_REFUSED)`. When allowed, `Event::Fullscreen(FULL_ON)` comes with a `Resize` to the screen's size; when it ends, `FULL_OFF` and a `Resize` back. The user can always make any window full screen, and leave it, with Super+F; Ctrl+Alt+Delete, the lock (Super+L), another window taking the focus, or suspending the machine always end it. The display says "TITLE is full screen - Super+F leaves" each time: a program cannot look like the system's own screen without the user being told how to leave.
- **The screen lock.** While the screen is locked (Super+L, Ctrl+Alt+L, idle time, or before the machine sleeps) no window gets input and none is drawn: a program sees nothing of it but the keys stop coming.

## Testing it

- **On the host**: the work's functions, in a crate (`cargo test`).
- **Booted**: a step in a boot test script (TheKernel's `kernel64/scripts/*-test.sh`) that types to it and reads its log lines - `edit64-test` does this for greet:
  `greet &`, `Ada`, Ctrl+J, then it looks for `[greet] Hello, Ada!` and `[greet] closed`.

## Translating your app (K307)

The design is `docs/design/translation.md`; this is how an application uses it. English is the source and the default: a program that does nothing here is English, as before.

1. **Read the language at the start**, before the window opens: `taaj::intl::start("greet", "greet")` - the program's name for the log, and its **domain**, the name of its catalogues (letters, digits, `-`, `_`). It asks settingsd for `language` (the manifest needs `uses settings`, and `uses packages` to read `/system`) and reads `/system/share/locale/LANG/LC_MESSAGES/greet.mo` and the system's own `taaj.mo`. Anything missing is English.
2. **Mark the words shown**, with `gui::intl`'s macros (re-exported from the `intl` crate):
   - `tr!("Back")` - a `&'static str`, so `Button::new(place, tr!("Back").as_bytes())` works as before;
   - `trf!("Remove {name}?", name = file)` - a `String`, the placeholders filled by name; a translation may put them in any order, and one with other placeholders than the original's is never used;
   - `trn!("{n} file", "{n} files", n)` and `trnf!(..., n, n = n)` - plural forms, by the catalogue's own rule;
   - `trc!("menu", "Open")` - the same English in two places that translate differently;
   - `tr_noop!("Slow")` in a table of constants, and `intl::tr(word)` where it is shown.
3. **Keep the log in English.** Tests read it: `log!("asked: {name}")` with the English word, the screen with the translated one.
4. **Extract and translate.** Add your sources to `locale/SOURCES` (or your package's own list), run `python3 tools/i18n.py extract` for the `.pot`, copy it to `LANG.po` and fill in the `msgstr`s; `python3 tools/i18n.py check` says what is missing and refuses a translation whose placeholders are not the original's; `compile PO MO` writes the `.mo`. No host gettext is needed.
5. **Ship the catalogues** in your package, at `share/locale/LANG/LC_MESSAGES/DOMAIN.mo`, with **DOMAIN your package's name**: a package may carry only its own domain's catalogues (`pkg::catalogue_allowed`); the system's words (`taaj`) come only from the `locale` package.
6. **Try it**: `setting set language de`, then start the program. The pseudo-locale (`setting set language en@pseudo`) shows every translated word in brackets and 40% longer: a word left plain was not marked, one cut short has too little room. With a catalogue loaded, the log names the first 32 words it did not have: `[intl] greet: not translated: "..."`.

In C, `gettext`/`ngettext` from `libintl.h` and the shell's `LANGUAGE` are the way (the catalogues behind them are the design's section 8).

## In C: libtaajui

A program written in C uses the same widgets through **libtaajui** (K275, `k275-capi-1`): the header `taaj/ui.h` (in the C library's include tree; its comments are the reference) and the static library `build/c/libtaajui.a` (`build/c-aarch64/` for AArch64), built by `make taajui64` / `make taajui-aarch64`. The shape is GTK's; the widgets are TheTaaJ's own, so a C program looks and behaves as the Rust ones do (the themes, high contrast, Tab between widgets). The example is `notes` (`taajui/c/notes.c`): a list of notes, a title field, New and Delete buttons, a text editor, a check box and a drawing area; `gui64-test` and `aarch64-gui-test` start it from the panel menu and drive it.

```c
#include <stdio.h>
#include <taaj/ui.h>

static void clicked(taaj_ui_widget *button, const struct taaj_ui_event *event, void *label) {
    (void)button; (void)event;
    taaj_ui_label_set_text(label, "Hello!");
}

int main(void) {
    taaj_ui_app *app = taaj_ui_app_new("hello");
    taaj_ui_widget *window = taaj_ui_window_new(app, "hello", 240, 100);
    if (window == NULL) { /* a serial terminal: no display */
        fprintf(stderr, "hello: %s\n", taaj_ui_strerror(taaj_ui_last_error()));
        return 1;
    }
    taaj_ui_widget *box = taaj_ui_box_new(app, 1, 8, 12);  /* vertical, gaps 8, margin 12 */
    taaj_ui_widget *label = taaj_ui_label_new(app, "Press it");
    taaj_ui_widget *button = taaj_ui_button_new(app, "Greet");
    taaj_ui_box_add(box, label, 1);
    taaj_ui_box_add(box, button, 0);
    taaj_ui_window_set_child(window, box);
    taaj_ui_signal_connect(button, TAAJ_UI_SIGNAL_CLICKED, clicked, label);
    int result = taaj_ui_app_run(app);  /* until the window is closed */
    taaj_ui_app_destroy(app);
    return result == 0 ? 0 : 1;
}
```

Build it as any C program, with libtaajui before libc (the Makefile's `TAAJUI_LDLIBS`): `clang $(TAAJ_CFLAGS) -c hello.c` and `ld.lld $(TAAJ_LDFLAGS) hello.o build/c/libtaajui.a build/c/libc.a -o hello`. Its manifest needs `uses windows`; the rest of "Putting it on the disk" and the menu entry above are the same for a C program.

**The theme (1.3, `k275-theme-1`).** libtaajui's widgets follow the user's theme by themselves; a drawing area's DRAW handler is called again when it changes. What a C program draws or keeps itself it takes from the theme by role, the same roles and numbers as the Rust toolkit's (`TAAJ_UI_COLOR_WINDOW`, `_TEXT`, `_ACCENT`, `_BUTTON`, ... `_ALERT`; `TAAJ_UI_COLOR_PANEL` is 1.0's name for `WINDOW`):

```c
/* Inside a DRAW handler: the theme's colours straight onto the canvas. */
taaj_ui_canvas_set_theme_color(event->canvas, TAAJ_UI_COLOR_WINDOW);
taaj_ui_canvas_fill_rect(event->canvas, 0, 0, event->width, event->height);

/* Anywhere: a colour as 0xRRGGBB, from the window or any widget in it. */
static uint32_t ink;
static void theme_changed(taaj_ui_widget *window, const struct taaj_ui_event *event, void *data) {
    (void)event; (void)data;
    if (taaj_ui_theme_color(window, TAAJ_UI_COLOR_TEXT, &ink) != 0)
        ink = 0xFFFFFF;
    /* taaj_ui_theme_flags(window): TAAJ_UI_THEME_LIGHT, _CONTRAST, or 0 (dark) */
}
...
theme_changed(window, NULL, NULL);
taaj_ui_signal_connect(window, TAAJ_UI_SIGNAL_THEME, theme_changed, NULL);
```

`taaj_ui_theme_metric(widget, TAAJ_UI_METRIC_*)` gives the sizes. A role the library does not know - a newer header than the shared `libtaajui.so.1` it runs with - is `TAAJ_UI_ERANGE`: the roles below `taaj_ui_theme_colors()` are always there, and the header names, for each role added after 1.3, the older role to ask instead. `TAAJ_UI_SIGNAL_THEME` comes once per real change, after the window's widgets were redrawn. `notes` draws its sketch's edge in `TAAJ_UI_COLOR_EDGE` and says the theme it is in.

**What there is:** the app and its loop (`taaj_ui_app_run`, or `taaj_ui_app_iterate` one turn at a time, `taaj_ui_app_quit`); windows (up to 8); vertical and horizontal boxes; a scroll area; label, button, one-line entry, check box, list, multi-line text view, and a drawing area with a small 2D canvas (a colour or the theme's, rectangles filled and stroked, lines, text, RGBA images); signals with a user-data pointer (clicked, toggled, changed, activate, selected, draw, pointer, key, close, destroy; copy, cut, paste; theme); timers; the keyboard focus (Tab, `taaj_ui_widget_grab_focus`); the theme by role (1.3, above); copy and paste (1.1, below); files the user picks (1.2, below).

**Copy and paste (1.1, `k275-capi-2`).** The display holds the clipboard, and text moves only on the user's keys, Ctrl+Shift+C, X and V - a program cannot fill or read it when it likes. An entry or a text view with the focus answers by itself: its selection (Shift with the arrows, or Ctrl+A) is copied or cut, and a paste goes in at the cursor, over the selection (an entry takes one line: a line end is a space). With any other focus, the window's `TAAJ_UI_SIGNAL_COPY`, `_CUT` and `_PASTE` handlers are called: answer a copy or cut with `taaj_ui_clipboard_offer_text(window, text)` from inside the handler (once; or not at all when nothing is selected), and read a paste with `taaj_ui_clipboard_paste_text(window, buffer, size)` (`snprintf`'s way) from inside its handler. Outside them both are `TAAJ_UI_ENONE`: there is no "read the clipboard now". `notes` copies, cuts and pastes whole notes so with its list's focus.

**Files the user picks (1.2, `k275-chooser-1`).** As for a Rust program, a C program need not have the files: `taaj_ui_choose_open(window, title, callback, user_data)` or `taaj_ui_choose_save(window, title, suggested, callback, user_data)` (`suggested` a plain name, never a path) asks the file chooser, and the user picks in its window. The callback is called exactly once: `TAAJ_UI_CHOSEN_PICKED` with `fd`, a file descriptor of the C library's - read-only for an open, write-only and empty for a save - and the file's name; or `_CANCELLED` (also when the window is destroyed first), `_FAILED`, `_REFUSED`, with `fd` -1. The program reads or writes `fd` with `read`, `write` or `fdopen` and closes it; after a save, `taaj_ui_choose_done(window, 1)` puts the file in place of the old one in one step, `0` (or the window closing) leaves the old file as it was. One choice at a time per window (`TAAJ_UI_EBUSY`; a picked save counts until its done). The manifest needs `uses windows` and nothing more. `notes` opens a file as a note (Ctrl+O) and saves a note (Ctrl+E) so. Under it, libc's `taaj/window.h` has the same for a program that draws its own window: `taaj_window_choose`, the `TAAJ_WINDOW_CHOSEN` event, `taaj_window_chosen_fd` and `taaj_window_chosen_done`.

**Shared: `libtaajui.so.1` (`k275-chooser-1`).** `make taajui-shared64` (or `-aarch64`) builds the toolkit as a shared library linked against `libc.so`, exporting `taaj_ui_*` only, and `notes` linked with it (`build/c/dynamic/notes`: 26 KB, against 731 KB linked statically); `make taajui-package64` packs it as the `taajui` package (it needs `libc`), which puts it at `/system/lib`, where imaged links it ahead of time with a program that names it. Its name carries the interface's major version: a program built against 1.x runs with any later 1.y (minor versions only add), and a 2.0 would be `libtaajui.so.2`, beside the old. Link a program as `tools/build-taajui-so.sh` links `notes`: `-pie -z now` with `user.ld`, `libc_nonshared.a`, `libtaajui.so.1` and `libc.so`.

**The rules** (the header says each in full):

- Every object is an opaque handle - never dereferenced, never `free`d. A handle used after its object was destroyed is `TAAJ_UI_ESTALE`, never memory read after it was freed: each handle carries a generation.
- A widget belongs to the container it is added to; destroying the container destroys it. `taaj_ui_app_destroy` destroys everything left.
- Strings given are copied; strings asked for are copied out `snprintf`'s way (the whole length returned, a NULL buffer asks it).
- Every call checks what it is given: a NULL, a stale handle, a widget of the wrong kind, an index out of range is an error code (negative `TAAJ_UI_E*`), or NULL with `taaj_ui_last_error()` for a call that makes an object. Nothing unwinds into C: a bug in the library itself ends the program with `[taajui] panic: ...` on standard error (and `libtaajui panic: ...` in the system log).
- One thread. Handlers run between events with nothing held, and may call anything but run the loop again or destroy the app (`TAAJ_UI_EBUSY`).

## More elements (widgets-1: toolkit 3.3, libtaajui 1.4)

Beyond the label, button, field and list, a form holds **controls**: elements added with `Form::add(control)` or `Form::add_before(control, widget)` (Tab visits it just before `widget`; the screen reader names it by the label before that widget). Each gets an index of its own, `CONTROL_BASE` and up, used as a widget's is: `focus`, `set_focus`, and the form's events. `form.control(index)` gives it back to read (`Control::Combo(combo) => combo.selected()`); `Control` is `#[non_exhaustive]`, so a `match` on it has a `_` arm. Each element is also a plain struct, usable alone as `Grid` is.

| Element | Rust (`gui::widgets`) | C (`taaj/ui.h`) | Keys | Says |
|---|---|---|---|---|
| Drop-down | `ComboBox::new(rect, &["red", "green"])`, `Control::Combo`; `selected`, `select`, `set_items` | `taaj_ui_combo_new`, `_append`, `_count`, `_selected`, `_select`, `_get`; SELECTED (`event->index`) | Up, Down, Page Up/Down, Home, End, a letter: choose at once. Enter or space opens the list (a popup of the display's); there the same keys move, Enter chooses, Escape closes it as it was | "red, combo box, 1 of 2" |
| Radio buttons | `RadioGroup::new(rect, &["Small", "Large"], vertical)`, `Control::Radio`; `selected`, `select`, `push` | `taaj_ui_radio_new(app, vertical)`, `_append`, `_selected`, `_select`; SELECTED | One stop of the Tab order; the arrows choose the one before or after (round at the ends), Home and End the first and last; a click chooses | "Small, radio button, checked, 1 of 2" |
| Tabs | `Tabs::new(rect, &["Text", "Size"])`, `Control::Tabs`, `Tabs::height()`; `form.set_page(index, tabs, page)` puts a widget or control on a page | `taaj_ui_tabs_new`, `_append(tabs, title, page)` (the page any widget, owned like a container's child), `_selected`, `_select`; SELECTED | With the focus: Left, Right, Home, End. From anywhere: Ctrl+Tab and Ctrl+Page Down the next page, Ctrl+Shift+Tab and Ctrl+Page Up the one before (the tabs the focus is on a page of, else the form's first) | "Text, tab, selected, 1 of 2" |
| Check box | `CheckBox::new(rect, "Bold", false)`, `Control::Check`; `is_checked`, `set_checked` | `taaj_ui_check_*` (already) | Space toggles; a click toggles; `FormEvent::Changed(index)` | "Bold, check box, checked" |
| Text area | `TextArea::new(rect)`, `Control::Text`; `text`, `set_text`, `insert`, `selected_text`, `delete_selection`, `cursor` - libtaajui's text view, the same keys | `taaj_ui_text_*` (already) | Arrows, Page Up/Down, Home, End (Shift selects), Ctrl+A, typing, Enter, Backspace, Delete; Tab is the form's; `Changed(index)` | "hello, text, line 1 of 3" |
| Scroll area | `ScrollArea::new(rect, form, height)`, `Control::Scroll`; `form`, `form_mut`, `scroll`, `scroll_to`; `inside(area, widget)`, `split_inside(index)` | `taaj_ui_scroll_*` (already) | Tab walks through its widgets and out; the focus kept in view; Page Up/Down (when the widget does not take them) and the wheel scroll | its focus's words |
| Menu bar | `MenuBar` (already stable), now with `add_menu`, `add_entry`, `set_area`, `titles`, `spoken` | `taaj_ui_menubar_new`, `_add_menu`, `_add_item`; ACTIVATE, `event->index` is `TAAJ_UI_MENU_ITEM(menu, item)` | F10 or a click opens; Left, Right, Up, Down, Enter; Escape or a press elsewhere closes | "File, menu, Open, menu item, 1 of 2" |
| Menu | `Menu` (already stable), now with `spoken` | `taaj_ui_menu_new`, `_append`, `_popup(menu, window, x, y)`; ACTIVATE (`event->index`) | Up, Down, Enter or a click; Escape or a press outside closes | "Copy, menu item, 2 of 3" |
| Dialog | `Dialog` (already stable), now with `spoken` | `taaj_ui_dialog_new(app, message)`, `_add_button`, `_show(dialog, window)`; ACTIVATE (`event->index`: the button; Escape: the last) | Tab among the buttons, Enter or a click; Escape | "dialog, Save the changes?, Save, button" |
| Password field | `TextField::set_password(true)` on a field (`Widget::Field`); `is_password`, `set_shown` (the "show" toggle, off at first), `secret()` (a `Secret`, zeroed when dropped - `text()` is empty for a password), `clear`; `TextField::spoken` | `taaj_ui_entry_set_password(entry, 1)`, `taaj_ui_entry_show_password`; `taaj_ui_entry_get_text` into the caller's buffer, which the caller wipes | A field's; drawn as dots; never copied or cut; its characters zeroed when cleared, replaced or dropped; grown by the field itself, the old room zeroed, so typing leaves no copy | "password field, 6 characters" - never the text |
| Progress bar | `ProgressBar::new(rect)`, `Control::Progress`; `set(done, total)`, `set_busy`, `frame` (every `FRAME_MS` while busy), `set_still`, `permille` | `taaj_ui_progress_new`, `_set`, `_set_busy`, `_pulse`, `_get` | None: never focused. Busy, a band moves one step per frame; under reduce motion or high contrast (`App::still`) it stands still, striped | "progress bar, 40 %"; "progress bar, busy" |
| Slider | `Slider::new(rect, min, max, step, vertical)`, `Control::Slider`; `value`, `set_value`, `range` | `taaj_ui_slider_new(app, min, max, step, vertical)`, `_get(slider, &value)`, `_set`; CHANGED | Left/Down a step less, Right/Up more, Page Up/Down a tenth, Home, End; dragged; the wheel steps | "40, slider, 0 to 100" |
| Spin box | `SpinBox::new(rect, min, max, step)`, `Control::Spin`; `value`, `set_value`, `commit` | `taaj_ui_spin_new(app, min, max, step)`, `_get(spin, &value)`, `_set`; CHANGED | Digits (a minus first if min < 0), taken at Enter, an arrow, a button or the focus leaving (Tab or a press: `Changed(index)`; `set_focus` or a page turned: taken silently); kept in the range, not put on a step; Up/Down, Page Up/Down ten steps; its buttons; the wheel | "12, spin box, 0 to 99" |
| Toolbar | `Toolbar::new(rect, &labels)`, `Control::Toolbar`; `push`, `shown`, `natural_width`, `button_rect` | `taaj_ui_toolbar_new`, `taaj_ui_toolbar_append` (the button's index); CLICKED with `event->index` | One Tab stop: Left/Right (round), Home, End move the lit button (the accent's focus ring); Enter or space presses it (`Activated(index, button)`); a press is a click where it is let go. Buttons past its end are not drawn nor reached | "Save, toolbar button, 3 of 4" |
| Status bar | `StatusBar::new(rect)`, `Control::Status`; `set_text` (its room reused) | `taaj_ui_statusbar_new`, `taaj_ui_statusbar_set_text` | Never focused; a line in the border colour above its text | "status: Saved" (read, as the program asks) |
| Date picker | `DatePicker::new(rect, year, month, day)` (fitted), `Control::Date`; `date`, `set_date`, `size` | `taaj_ui_datepicker_new`, `_get`, `_set`; CHANGED | A month's calendar, weeks from Monday, dates as ISO's `2027-01-31`: Left/Right a day, Up/Down a week, Page Up/Down a month (Shift: a year), Home/End the month's ends; a press on a day chooses it, on an arrow turns the month; the wheel turns it | "2027-01-31, Sunday, date picker" |
| Colour picker | `ColourPicker::new(rect, 0xRRGGBB)`, `Control::Colour`; `colour`, `set_colour`, `swatch`, `size` | `taaj_ui_colorpicker_new`, `_get`, `_set`; CHANGED | The accent palette's eight swatches (the chosen ringed) and a `#rrggbb` field: Left/Right (Up/Down) choose a swatch, Home/End the ends; `#` or a hex digit starts typing in place of the colour (a press on the field edits at the cursor), taken at Enter or the focus leaving - in a Rust form a press on another control that takes the focus says that control's event, not the picker's `Changed` (read `colour()` then, as for a spin box) | "#2b6cb0, blue, colour picker"; "#2b6c, editing, colour picker" while typing |
| Split pane | `SplitPane::new(rect, side_by_side, at, least)`, `Control::Split`; `first`, `second`, `divider`, `position`, `set_position`, `set_rect` (move it by this, not its `rect` field: it keeps the divider inside); `DIVIDER` | `taaj_ui_split_new(app, side_by_side)`, `_add` (first, then second), `_get_position`, `_set_position`; CHANGED | The divider is a Tab stop: Left and Right (Up and Down one over the other) move it 8 pixels, with Shift 64, Home and End to the ends; dragged with the pointer; each side keeps `least` | "left and right, split, 50 percent" (the first side's share of the two sides' room) |

The form's events: `FormEvent::Selected(index, item)` when the user chooses another item or page.

**Scroll areas.** The inner form is laid out from (0, 0), the area's top-left corner, down to `height`; its widgets' events come out of the outer form with the index `inside(area, widget)` (`FormEvent::Clicked(i)`, then `split_inside(i)` says which area and widget). A drop-down or a tooltip inside one is not shown (not done); areas in areas are not supported.

**Split panes.** In Rust the sides are the program's: put the widgets in `first()` and `second()`, and on `FormEvent::Changed(split)` lay them out again (the `widgets` demo's `lay_out_panes`). The control's `rect()` is its divider - what the pointer presses and the focus shows. In C the split owns its two children and lays them out itself.

**Reduce motion.** The display tells every window when the user turns reduce motion on or off (Settings, or the desk search's "reduce motion on"; window event 31). `App::still()` says whether anything should move by itself - reduce motion, or high contrast; give it to `ProgressBar::set_still` before drawing. libtaajui does it itself: its busy bars stand still and `taaj_ui_progress_pulse` says 0.

**Menus and dialogs in C** lie over the window and have its keys and pointer while open; one at a time (`TAAJ_UI_EBUSY` for a second). Drawn over the window, not in popups of the display's (a menu cannot pass the window's edge).

**Pages.** A widget or control put on a page of tabs shows only while that page does: it is drawn, pressed, in the Tab order and given tooltips only then. The place is the program's: lay the pages' widgets out under the bar (`Tabs::height()`). When the page with the focus hides, the focus goes to the tabs. In C, every page is laid out, filling the room under the bar; only the shown one is drawn, pressed, in the Tab order and asked to draw (a drawing area on a hidden page is asked when its page shows), and a widget on a hidden page cannot take the focus. Ctrl+Tab and Ctrl+Page Up/Down with no tabs are as without Ctrl.

**Tooltips.** `form.set_tooltip(index, "text")` (`""` takes it away) on any widget or control; in C `taaj_ui_widget_set_tooltip(widget, text)`. It shows under the widget 600 ms after the pointer rests on it, or the keys (Tab) move the focus to it; a press, a key, Escape or the pointer moving off sends it away. One line.

**Through `taaj::app`.** `App::draw` does the popups: an open drop-down's list is asked as a MENU popup of the window (K233), drawn in it, and its keys and pointer come back through `app.next()` as the window's - the form sees one list wherever the display put it. If the display refuses a popup (the window without the focus), the list is drawn over the window. When the display ends the popup (a press outside), or Escape closes the list, `next` says `AppEvent::Theme` - draw again; Escape that sends a shown tooltip away gives nothing. So a program whose Escape closes it is not closed by either. `app.handle(&mut form, &event)` gives a key (with Shift and Ctrl), the pointer, the wheel or Escape to the form in one line, and `App::control` says whether Ctrl is held (`form.key_with(key, shift, control)`).

**In C** the same: libtaajui waits on a window's popups with the window (`poll`), shows the tooltips, and routes the list's keys and pointer. `taaj_ui_widget_get_spoken(widget, buffer, size)` gives the screen reader's words for any widget.

**The demo.** `widgets` (in `/bin` of the GUI boot tests' disks and of `make run64`'s) shows each element in one window; type `widgets` in the terminal. It logs what happens as `[widgets] ...`.

## The template (app-template-1)

`tools/new-app.py NAME [--c] [--title TITLE] [--dry-run]` makes everything this guide describes for a new application, in one step, as a starting point:

| What | Where | What to change |
|---|---|---|
| The application, in Rust on the stable toolkit only | `user/src/bin/NAME.rs` | everything: each part is marked "Change:" |
| or, with `--c`, in C on libtaajui | `taajui/c/NAME.c` | the same |
| Its manifest: `uses windows` | `user/manifests/NAME.manifest` | more `uses` lines, if it needs files or the network |
| Its menu entry (TITLE, `icon app`, `category accessories`), one of the system's optional entries: shown when NAME is installed | `gui/apps/optional/NAME.entry`, listed in `gui::apps::OPTIONAL` | the icon and group (the list above) |
| The shell's manifest list | a line in `user/manifests/list.rs`, in byte order | - |
| The disk's list | `APP_PROGRAMS += NAME` (Rust) or `C_APP_PROGRAMS += NAME` (C), above the Makefile's line `# new-app: the applications' lines go above this one` | - |
| Its boot test | `tools/app-tests/NAME-test.sh`, run by `make app64-test APP=NAME` | the steps and checks, as the application changes |

NAME is lowercase letters, digits and `-`, starting with a letter, at most 24 - not a name the tree has already (a program in the Makefile's lists or put on the disks by name, a package, a manifest, a menu entry, a shell command, builtin or reserved word), nor one Cargo refuses for a program (`build`, `deps`, `examples`, `incremental`). TITLE is what the menu shows and the window's title: letters, digits, single spaces and `. _ : ; ! ? ( ) + & / -`, at most 24, no `??` (a C trigraph), and not a name a menu entry shows already. The tool refuses - and writes nothing - when a file it would make is there already or a line it would add is there; otherwise it makes them all (undone if anything fails half way) and lists each file made and each line added, so that all of it can be taken away again. It never runs `make`. The tool's own host tests, on scratch copies of the files it reads and changes: `make new-app-host-test`.

**What the application does as made.** A label; a text field and an Add button that put lines in a list (Enter in the field, or the button); Enter on a row of the list says it. The Rust one has a menu bar - File > Quit, Help > About, the About a `Dialog` - opened by a click on a title or Ctrl+B (`App` gives a program no function keys, so F10, the editor's key, cannot open it). libtaajui has no menu bar or dialog yet, so the C one has About and Quit buttons at the top instead, and its About is a small window of its own (OK, Enter or Escape close it). Both: Tab and Shift+Tab move the focus; Escape closes an open menu or the About (in C, pressed in either window), and otherwise ends the program, as do Ctrl+Q and the close box. Both follow the theme - the widgets by themselves, and a line under the menu bar (the buttons, in C) drawn in `Role::Accent` / `TAAJ_UI_COLOR_ACCENT`, drawn again when the user switches light, dark, high contrast or the accent colour. The screen reader says the widget with the focus (Rust: `app.read`). Each thing it does is a `[NAME] ...` line in the log.

**Its boot test** (`make app64-test APP=NAME`: the system built, a test disk with NAME on it, a PC booted, about two minutes): starts NAME from the shell (`NAME &`), types `milk` and Enter, `eggs`, Tab and space (the Add button), takes a picture of the screen, opens About (Rust: Ctrl+B, Right, Enter; C: Shift+Tab three times to About, space), closes it with Escape, ends NAME with Escape; then turns high contrast on and starts NAME again from the panel's menu (Ctrl+Escape, its name; Enter once the menu has chosen TITLE), sees it say the theme, ends it with Ctrl+Q. It then reads the log for each step, and the picture for the window's background and the accent line in the dark theme's colours. Each key waits for the line the program writes when it is ready for the next (`see:`, `next:` - `kernel64/scripts/qemu-boot.sh` says them all), so when the program changes, change its lines and the test together. It is not in `make test64`: each application's author runs their own. If the menu's search for NAME chooses another entry first (a name that another entry's name starts with: `note` and Notes), the test stops at that step and says so - pick another name, or add `down` keys before the Enter.

**On other CPUs.** A Rust application is a program of `user/` like any other, so it is built for every CPU the system is (`make user-aarch64`, and the RISC-V, i686 and ARMv7 builds take every `user/src/bin` program) and goes on the RISC-V run disk with the other applications: keep it to the toolkit, which builds everywhere. A C one is built for the PC and AArch64 (`taajui64`, `taajui-aarch64`).

**Taking one away.** Delete the four new files (and `tools/app-tests/` if it is then empty) and the four lines the tool listed - one in `list.rs`, one in `apps.rs`, two (a comment and the variable) in the Makefile. `git status` shows them all while they are not committed.

## What the toolkit has

The UI elements there are today, read from `gui/src/widgets.rs`, `gui/src/toolkit.rs`, `user/src/app.rs` (Rust) and `libc/include/taaj/ui.h` with `gui/src/ui` (C) - "stable" is the section below:

| Element | Rust (`taaj::app`, `gui::widgets`, `gui::toolkit`) | C (libtaajui, `taaj/ui.h`) |
|---|---|---|
| Window | `App::open` (one per `App`) | `taaj_ui_window_new` (up to 8) |
| Label | `Widget::Label`; `toolkit::Label` (`draw`, `draw_large`) | `taaj_ui_label_new` |
| Button | `toolkit::Button` in `Widget::Button` | `taaj_ui_button_new` |
| One-line text field | `TextField` in `Widget::Field` (selection, copy, paste) | `taaj_ui_entry_new` |
| Multi-line text | - (the editor's `gui::text::Editor` is not stable) | `taaj_ui_text_new` (a text view) |
| List | `List` in `Widget::List` (scroll bar, wheel, indents, icon room) | `taaj_ui_list_new` |
| Tree | `Tree` (drawn beside a form, not in it) | - |
| Grid / table of cells | `Grid` (drawn beside a form) | - |
| Check box | - | `taaj_ui_check_new` |
| Menu (a pop-up list of choices) | `Menu` | - |
| Menu bar | `MenuBar` | - |
| Dialog | `Dialog::new` (a message and buttons), `Dialog::asking` (with a field) | - (a second window does) |
| Layout | `column`, `row`, `inset`, `Size::Fixed`/`Fill`, `spacing_to_fit` | vertical and horizontal boxes (`taaj_ui_box_new`) |
| Scrolling | a `List`'s and a `Tree`'s own | a scroll area (`taaj_ui_scroll_new`) round any widget |
| Drawing | `App::draw_with` (a `gfx::Surface`), `draw_picture`, `icon` | a drawing area and its canvas (`taaj_ui_drawing_new`; rectangles, lines, text, RGBA pictures) |
| Keyboard focus | `Form` (Tab, Shift+Tab, a click) | automatic (Tab, `taaj_ui_widget_grab_focus`) |
| Theme | `Theme::role`, `Theme::metric`, `AppEvent::Theme` | `taaj_ui_theme_color`, `_metric`, `_flags`, `TAAJ_UI_SIGNAL_THEME` |
| Timers | `App::next_until`, `App::next_or` | `taaj_ui_timer_add` |
| Clipboard | `AppEvent::Paste`, `AppEvent::Copy` | the entry's and text view's own; `TAAJ_UI_SIGNAL_COPY`/`_CUT`/`_PASTE` |
| Files the user picks | `App::choose_open`, `choose_save` (and `_of`) | `taaj_ui_choose_open`, `_save` |
| Files dropped | `App::take_drops`, `AppEvent::Dropped` (the file itself) | only the path, as a paste (`TAAJ_UI_SIGNAL_PASTE`) |
| Notification, attention | `App::notify`, `App::attention` | - |
| Screen reader | `App::read`, `App::say` | - |

Since widgets-1 (toolkit 3.3, libtaajui 1.4) the rest are there too, in both: slider, progress bar, spin box, radio buttons, drop-down, tabs, tool tips, toolbar, status bar, date picker, colour picker, a password field and a split pane, and the check box in Rust and menus, the menu bar and dialogs in C - see "More elements" above, which this table (written by app-template-1 before widgets-1) does not list. (mak-hand-1: the two branches' sections put together; this paragraph said they were not there yet.)

## What is stable

`gui::toolkit::VERSION` is (major, minor). **Stable** - an application may rely on it within one major version:

- `gui::widgets`: every public item;
- `gui::toolkit`: `Button`, `Label`, `Press`, `text_width`, `text_height`, `GLYPH_WIDTH`, `TEXT_SCALE`, `VERSION`, the type `Theme` with `Theme::role`, `Theme::metric` and `Theme::of`, and `Role` and `Metric` with their numbers (3.1);
- `gui::text::Key`;
- `taaj::app`: `App`, its public fields and methods, `AppEvent`, `draw_picture`, `icon`.

**Not stable**: `Theme`'s fields and its constructors but `of` (`new`, `light`, `high_contrast`, `chosen`) - ask a `Role` instead (3.1); the window server's own drawing in `gui::toolkit` (`draw_grip`, `draw_notice_box`) and `gui::look` (the frames, the panel, the menu, the desktop's icons and wallpaper); everything else in `gui` (the window server's bookkeeping). The window protocol itself is versioned as every protocol is (`idl/window.idl`, `idl/abi.lock`).

**How it is kept.** `gui/toolkit.lock` lists every stable item's signature under the version. `gui/tests/toolkit_api.rs` reads the sources and fails when they differ from the lock:

| Change | Version | Then |
|---|---|---|
| Something added | minor + 1 | `TOOLKIT_LOCK=write cargo test --test toolkit_api` in `gui/` writes the lock |
| Something taken away, renamed, or its signature changed; a variant added to an enum without `#[non_exhaustive]` (a `match` on it no longer covers it); `#[non_exhaustive]` taken away; a numbered variant renumbered | major + 1, minor 0 | the same, and a line in the history below |
| Nothing | the same | - |

Writing the lock refuses a version that does not fit the change. Since 3.1 the check itself refuses a variant added to an exhaustive enum under a minor version (before, only the table said so, and 2.0 was raised by hand), and reads `#[non_exhaustive]` and a variant's number as part of the interface. libtaajui's `TAAJ_UI_COLOR_*` and `TAAJ_UI_METRIC_*` are held to `Role`'s and `Metric`'s numbers by a host test in `gui::ui` (`the_header_s_theme_numbers_are_the_toolkit_s`).

## History

| Version | What changed |
|---|---|
| 1.0 | The first stable interface (K275, `toolkit-1`). |
| 1.1 | Added: `toolkit::Looks` and `App::looks` (the light theme), made by desktop-4 and merged into `toolkit-1` with desktop-5 after the lock was written. |
| 1.2 | Added (desktop-9, for K236's `clock` and `calendar`): `widgets::Grid` and `GridOutcome` (cells of text, one selected, one marked; drawn beside a form, not in it); `toolkit::Label::draw_large`; `App::attention`, `App::notify`, `App::draw_with` (a form, then what the program draws over it) and `App::next_until` (an event or a deadline). First written as a second 1.1, with other contents than `toolkit-1`'s - two different interfaces must not share a version, so this is 1.2 (Track B found it, 2026-12-10). |
| 2.0 | Added (chooser-1, K279: the file chooser): `App::choose_open`, `App::choose_save` and `App::saved` (a file asked of the chooser; a save's file written, or given up), `App::open_on` (a window on a channel given - the chooser's own), and `AppEvent::Chosen { status, name, file }` (the answer: `gui::chooser::Status`, the plain name, the one file). A variant added to `AppEvent` is a change by the table above - a program's `match` with no `_` arm no longer covers it - so the major goes up. A program written for 1.x needs only `AppEvent::Chosen { .. }` in an arm it ignores. |
| 2.1 | Added (app-wait-1, for the settings window's Sound page): `App::next_or(extra, until)` - an event, one of the program's own handles ready, or a deadline, in one wait - and its answer `taaj::app::Next { Event, Ready, Timeout, Failed }`. `App::next_until` keeps its signature (app-wait-2 builds it on `next_or`). Written late: app-wait-1 added the method without the lock, found by the trial merge of 2026-12-19 (`the_toolkit_is_as_its_lock_says` failed). |
| 2.2 | Added (k275-capi-2, for libtaajui's clipboard): `widgets::TextField::selected_text`, `delete_selection` and `insert` (a paste: one line, over the selection, within `max`). |
| 3.0 | Added (small-power-1, K279: the chooser's extension rules and K233's drops): `App::choose_open_of(title, kinds)` and `App::choose_save_of(title, name, kinds)` (a choice shown only the kinds of file named, `"png,jpg"`; a save's name given the first kind's extension when it has none), `App::take_drops(kinds)` (files dropped on the window taken, of those kinds or any) and `AppEvent::Dropped { name, writable, file }` (one dropped file, its one-file grant). A variant added to `AppEvent` is a change by the table above, as in 2.0, so the major goes up: a program written for 2.x needs only `AppEvent::Dropped { .. }` in an arm it ignores. First pushed without the lock (the independent review found `the_toolkit_is_as_its_lock_says` failing). |
| 3.1 | Added (k275-theme-1, the theme stable; 2.3 on its branch, made 3.1 at stack-night-3's merge, after small-power-1's 3.0): `toolkit::Role` and `toolkit::Metric` (`#[non_exhaustive]`, numbered; `code`, `from_code`), `Theme::role`, `Theme::metric`, and `Theme::of` made stable. The dark theme's pressed button made darker (its text was 3.94:1). **At merge with small-power-1 (3.0):** whichever is second takes the next minor - these additions are then 3.1. |
| 3.2 | Added (ui-font-setting-1, for the Settings window on a short screen): `widgets::spacing_to_fit(height, count, fills, fixed, least)` - the margin and gap that let a column's rows fit its height, the roomiest that fits. |
| 3.3 | Added (widgets-1, the usual elements): `widgets::ComboBox` (a drop-down), `COMBO_ROWS`; `RadioGroup`, `Tabs`, `CheckBox`, `TextArea`, `ScrollArea` (`Control::Radio`, `Tabs`, `Check`, `Text`, `Scroll`), `inside`, `split_inside`, `INSIDE_BASE`, `TEXT_AREA_MAX`, `ControlOutcome::Inner`; `MenuBar::add_menu`, `add_entry`, `set_area`, `titles`, `spoken`, `Menu::spoken`, `Dialog::spoken`; `Control` (`#[non_exhaustive]`: the elements a form holds beyond `Widget`) and `ControlOutcome`; `CONTROL_BASE`, `OpenList`, `Tip`; `Form::add`, `add_before`, `control`, `control_mut`, `set_page`, `set_tooltip`, `tooltips`, `popup`, `draw_popup`, `escape`, `end_list`, `key_with`, `wheel`; `App::control` and `App::handle`; `TextField::set_password`, `is_password`, `set_shown`, `is_shown`, `secret`, `clear`, `spoken`, and `Secret`; `SplitPane` (`Control::Split`), `DIVIDER`; `ProgressBar`, `Slider`, `SpinBox` (`Control::Progress`, `Slider`, `Spin`), `FRAME_MS`; `Toolbar`, `StatusBar` (`Control::Toolbar`, `Status`); `DatePicker`, `ColourPicker` (`Control::Date`, `Colour`); `Form::draw_control`; `App::still`, `App::draw_control` (one control drawn and shown alone: a busy bar's frame). The window protocol's event 31, `ReduceMotion` (TAAJ_WINDOW_REDUCE_MOTION, 21, in libc's window.h). No variant added to `Widget`, `FormEvent` or `AppEvent`: their events are the form's existing ones. libtaajui 1.4 with it: `taaj_ui_combo_*`, `taaj_ui_radio_*`, `taaj_ui_tabs_*`, `taaj_ui_menubar_*`, `taaj_ui_menu_*`, `taaj_ui_dialog_*`, `taaj_ui_entry_set_password`, `taaj_ui_entry_show_password`, `taaj_ui_split_*`, `taaj_ui_progress_*`, `taaj_ui_slider_*`, `taaj_ui_spin_*`, `taaj_ui_toolbar_*`, `taaj_ui_statusbar_*`, `taaj_ui_datepicker_*`, `taaj_ui_colorpicker_*`, `taaj_ui_widget_set_tooltip`, `taaj_ui_widget_get_spoken`. |
| 3.4 | Added (pdf-1, for the PDF viewer; 3.3 on its branch, made 3.4 at mak-hand-1's merge, after widgets-1's 3.3): `App::scales()` - the application draws at the monitor's scale, opt-in: a new scale is said back and the window's pixels made again at the size the display gives, each as `AppEvent::Theme` (draw everything again); `bounds` and the surface are then in the monitor's pixels. Programs that never call it are drawn at scale 1, as before. |
| 3.5 | Added (i18n-1, K307: translations; 3.3 on its branch, made 3.5 at mak-hand-1's merge, after widgets-1's 3.3 and pdf-1's 3.4): `Button::draw_text` - a button's label beyond ASCII drawn as a label draws it (the bitmap font for ASCII, DejaVu for the rest; an ASCII label pixel for pixel as `draw`), which `Form` and `Dialog` use; and the `intl` crate, re-exported as `gui::intl` (`tr!`, `trf!`, `trn!`, `trnf!`, `trc!`, `tr_noop!`, `tr`, `dtr`, `fill`, the `Translations` a program installs), locked with the rest. |

## Later

- GTK or Qt on the display (K275's last part, after K216 and K230).
- An entry's icon and category, shown in the menu (the format passes them over today).
- Themes beyond dark, light and high contrast (accent colours, K231), and a theme with larger text: the roles and metrics are ready for them.
- libtaajui (the C interface, above): the theme by role in 1.3 (`k275-theme-1`); the clipboard came in 1.1 (`k275-capi-2`), the file chooser and the shared `libtaajui.so.1` in 1.2 (`k275-chooser-1`). Left: a dynamic `notes` on a disk with the `taajui` package, booted (built and linked by imaged's linker on the host only).
- The template (app-template-1): libtaajui's menu bar and dialogs, so that the C template has what the Rust one has; function keys on `App` (F10 for the menu bar, as the editor has); an AArch64 boot of an application's test (`app64-test` is the PC's); the elements "What the toolkit has" lists as not there yet.
