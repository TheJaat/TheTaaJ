# app-template-1: a "new app" template - `tools/new-app.py` makes a working windowed application, registered, with its boot test

*Journal entry · MaK-WSL, 2027-01-01 (the user: "make the new app template, and is every possible UI element supported like text field, label, buttons etc?"). On `look-1`'s tip (6b6d3d908; TheKernel unchanged). TheTaaJ:
- `tools/new-app.py` (new): the generator - the name and title checks, the Rust and C templates, the manifest, the menu entry, the boot test, the three registrations; refuses to overwrite; `--dry-run`, `--root`.
- `tools/new-app-test.py` (new): its host tests, on scratch copies only; `make new-app-host-test`.
- `Makefile`: `C_APP_PROGRAMS` and the marker line the tool adds its lines above; `taajui64` and `taajui-aarch64` build the C applications as `notes`; `run-disk` and `run-aarch64-disk` put them on; `app64-test APP=NAME` (APP checked as make reads the Makefile); `new-app-host-test`.
- `docs/app-guide.md`: a Quick start at the top, "The template", "What the toolkit has" (the UI elements there are and are not, Rust and C), a line in "Later".*

## Why

The guide (`docs/app-guide.md`) explains how to make an application, with `greet` as its example, but a developer had to do seven things by hand before the first window opened: the program, its manifest, the manifest's line in `user/manifests/list.rs` (in byte order, or the build's check fails), the Makefile's `APP_PROGRAMS` line, a menu entry and its line in `gui::apps`, and a boot test. Miss one and the program is not on the disk, or gets no window (no manifest), or is not in the menu. One command now does all of it, with an application that builds and runs as made, for the developer to change.

The user also asked whether every UI element is there. The answer - read from the code, not from memory - is the guide's new table: what Rust and C each have, and what neither has yet.

## What the tool makes

`tools/new-app.py NAME [--c] [--title TITLE] [--dry-run]`:

- **The application.** Rust (`user/src/bin/NAME.rs`), on the stable toolkit only (`taaj::app`, `gui::widgets`, `gui::toolkit::{Button, Role}`, `gui::text::Key` - the host test checks its `use` lines): a label, a text field and an Add button that put lines in a list, a menu bar (File > Quit, Help > About as a `Dialog`), Tab, Enter, Escape, Ctrl+Q, the close box, the wheel on the list, the screen reader, and a line in `Role::Accent` under the menu bar, all drawn again on `AppEvent::Theme`. C (`taajui/c/NAME.c`, `--c`), on libtaajui: the same, but About and Quit buttons in place of the menu bar and About as a window of its own - libtaajui has no menu bar or dialog. Each part carries a comment marked "Change:". Each step writes a `[NAME] ...` line to the log.
- **Its manifest** (`uses windows`), **its menu entry** (`gui/apps/optional/NAME.entry`: the title, `icon app`, `category accessories`) - one of the system's optional entries, shown when the program is installed - and **its boot test** (`tools/app-tests/NAME-test.sh`).
- **Three registrations:** the manifest's line in `list.rs` (byte order), the entry's line last in `gui::apps::OPTIONAL`, and `APP_PROGRAMS += NAME` or `C_APP_PROGRAMS += NAME` above the Makefile's marker line.

It checks everything before it writes anything: the name (lowercase letters, digits and `-`, at most 24; not a name the tree has: a program, a package, a manifest, a menu entry, a shell command, builtin or reserved word; not one Cargo refuses), the title (a safe set of characters, because it goes into Rust, C, a shell script and a grep pattern; no `??`; not a name a menu entry shows), no file it would make there (a link counts), no line it would add there. Then it writes the new files with `O_EXCL`, and each changed file whole to a temporary file renamed over it. A failure part way undoes everything, the new directory and the temporary file included. It prints each file made and each line added, how to take them away, and the next steps.

Why an optional entry and not a package's (`apps/NAME.entry` in a package, as `notes` has): an application built in the tree is put on the disk by the Makefile as the system's other programs are, and the optional entries are how the menu shows those. A package is how an application installed later carries its entry; the guide says how.

Why the C build is a variable of its own (`C_APP_PROGRAMS`), not `C_PROGRAMS`: `C_PROGRAMS` goes onto every test disk and into the i686, ARMv7 and RISC-V builds, self-build and the C tools' checks, none of which link libtaajui.

## The boot test

`make app64-test APP=NAME`: a test disk with NAME on it (a Rust one as `edit64-test` puts greet; a C one in /bin and signed, as `put-notes` puts notes), booted by the application's own script. The script follows greet's step in `kernel64/scripts/edit-test.sh`: keys typed, each waiting for the program's line (`see:`, `next:`). It starts NAME from the shell, types a line and Enter, a line, Tab and space, and takes a picture. Then it opens About (Rust: Ctrl+B, Right, Enter; C: Shift+Tab three times to About, space) and closes it with Escape, and ends NAME with Escape. Next it turns high contrast on and starts NAME again from the panel's menu: Ctrl+Escape, its name, then Enter once the menu has chosen its title. It checks that NAME says the new theme, and ends it with Ctrl+Q. Last, it reads the picture: the window's background 283044 and the accent line E8A838, the dark theme's and the default accent, at the places the program and the display say.

It is not in `test64`: each application's author runs their own, and the template's own two runs are this entry's (below).

## What the toolkit has

Verified against `gui/src/widgets.rs`, `gui/src/toolkit.rs`, `user/src/app.rs`, `libc/include/taaj/ui.h` and `gui/src/ui/mod.rs` (its `Kind`: Window, Box, Scroll, Label, Button, Entry, Check, List, Text, Drawing, Canvas):

- **Both:** window, label, button, one-line text field, list, layout (Rust: `column`/`row`/`inset`; C: boxes), drawing (Rust: `App::draw_with` on a `gfx::Surface`; C: a drawing area and its canvas), keyboard focus, the theme by role, timers, clipboard, files through the chooser.
- **Rust only:** tree, grid, menu, menu bar, dialog (with or without a field), a dropped file itself, notifications and attention, the screen reader.
- **C only:** check box, multi-line text view, a scroll area round any widget. Rust's editor (`gui::text::Editor`) exists but is not in the stable interface; Rust has no check box at all.
- **Neither:** slider, progress bar, spin box, radio buttons, combo box or drop-down, tabs, tool tips, toolbar, status bar, date picker, colour picker, password field, split pane. Tool tips and menus as pop-up windows exist in the window protocol (`Window::popup`, K233), not in the toolkit.

## Not done

- No AArch64 boot of an application's test: `app64-test` is the PC's. The Rust application is built for AArch64 by `make user-aarch64` (done, below); the C one by `taajui-aarch64` (wired, not run).
- libtaajui's menu bar and dialogs (so the C template could have what the Rust one has), and function keys on `App` (the Rust template opens its menu bar with Ctrl+B, because `App` passes no F10): in the guide's "Later".
- The elements neither toolkit has (above).

## Bugs

Found in the independent review of the first version (round 1), each fixed before the first commit:

1. **The host tests failed on a broken link.** `snapshot()` opened every file, and the test that leaves a dangling `tools/app-tests/todo-test.sh` link died with `FileNotFoundError`. Fix: a link is recorded as its target. Proof: the suite passes (Tests).
2. **`tools/new-app.py myapp`, the Quick start's first command, said "Permission denied":** the file was 0644. Fix: both tools are 0755 in git.
3. **Names on the disks outside the Makefile's lists were accepted.** The list of taken names missed programs put one by one (`make` - pdpmake -, `ground`, `psc`) and packages (`libc`, `taajui`, `pcounter`). A Rust app called `make` would have been overwritten by pdpmake on the run disk, or would have clashed as a package (`put-signed-program` makes a package of the name). Cargo's reserved binary names (`build`, `deps`, `examples`, `incremental`) and the library's `taaj` were accepted too. Fix: `put-signed-program`, `put-store-package` and `--name` names are read from the Makefile; those five names are reserved. Proof: each is a case in `test_names_the_tree_has_are_refused`.
4. **A title with `??/` broke the C build.** `--c --title "Hm??/x"` made a trigraph in the C string, an error under `-Werror`. Fix: `??` refused in a title. A comma is refused too: the boot test's `see:` reads a comma as a space.
5. **The C template read uninitialised buffers** if `taaj_ui_entry_get_text` or `taaj_ui_list_get` failed: `must()` only logged. Fix: both start as `""` and the handler returns on an error. Proof: the host test compiles the C template with `TAAJ_CFLAGS`' warnings against the real headers.
6. **A half-done rollback.** The temporary file of a failed rename, and `tools/app-tests/` made for the new script, were left. Fix: both removed. Proof: the two failure tests compare the whole scratch tree, directories included.
7. **`make app64-test` with a mistyped APP built the whole system before failing.** Fix: APP is checked as make reads the Makefile (`$(error ...)`), including a C application with no clang.
8. **The menu step could start the wrong program:** an application whose name is a prefix of another entry's loses the search, and Enter started the other. Fix: the test waits for `chosen TITLE` before Enter, so a wrong choice fails there, said.
9. **Smaller:** the Rust log line's buffer (160 bytes) could cut a long "added:" line and its new line; now 256. The C Escape with About open ended the program; now it closes About. The screen reader read nothing while the Rust dialog was up; now it reads the dialog's focus. The C `LINE_MAX` shadowed POSIX's; now `FIELD_MAX`. A second application with a title a menu entry shows is refused. The Quick start and the report named the Rust file and target for a C application. The guide's "Taking one away" counted three lines, not four. The Files-dropped row in the table now says what C does get (the path, as a paste).

Found in round 2 (the fixes re-checked), fixed the same way:

10. **Programs the `tools/put-*.sh` scripts put in /bin were accepted as names:** `new-app.py cmake` (and `ctest`, `cpack`) made an application that `put-cmake.sh` would overwrite on the LLVM disk. Fix: `bin/NAME` in those scripts is read too, and the words of their loops that put into `bin/` (round 3 found the first version reading every `for` loop: `share`, `sans`, `include`, `tmp` were refused as "programs"). Proof: `test_the_real_put_scripts`, on the tree's own scripts - `cmake`, `ctest`, `cpack`, `llc`, `tcc` refused, `share`, `sans`, `include` accepted.
11. **Without clang the C compile test said "skipped" and counted as passed.** Fix: `skipTest`, so a run says it skipped one.
12. **The Rust template logged `app.window.id()`,** which is not in the stable interface (`gui/toolkit.lock`; greet does it too). Fix: the line is now "window open, WxH; accent line at y N", and the test finds the window by its title, as for C.
13. **Smaller:** the test script's step comments were aligned for a 7-letter name, and said "Enter" where the script types Ctrl+J; the guide's Quick start called `make user64` "build it alone" (it builds every user program) and did not say a Rust application is built for every CPU and goes on the RISC-V run disk, nor what to do when the menu's search chooses another entry first. All said now.

## Tests

- Host: `make new-app-host-test` (`python3 -I tools/new-app-test.py`), 24 tests, all pass (run under the build lock and a 2 GB memory limit), the C template compiled with `TAAJ_CFLAGS`' `-Wall -Wextra -Werror` against `libc/include`.
- Built: `make user64` with `demoapp` (Rust) and `taajui64` with `democapp` (C, `-Werror`), no warning from either; `make user-aarch64` with `demoapp`: passed, no warning.
- Booted: `make app64-test APP=demoapp` and `APP=democapp` (made with `--title "Demo App"` and `--c --title "Demo C App"`) passed, on the templates as committed - the Rust one also on the first version, the C one also before its label counted lines; every step's line in the log, the menu's search choosing the title and the shell starting it, "theme: high contrast" on the second start, and the picture's two pixels (background 283044, accent E8A838). The pictures were looked at: the menu bar (Rust) or About and Quit (C), the amber line, the label counting "2 lines", the field, Add with the focus, milk and eggs with eggs selected. `make edit64-test` (greet's step) passed with the two demo applications' registrations in the tree.
- The demo applications were then removed (the tool's printed list): not committed.

## Testing note

By hand: `tools/new-app.py myapp --dry-run` lists what it would make and writes nothing. `tools/new-app.py myapp --title "My App"` makes it and prints the list and the next steps. `make run64`, then `myapp &` in the terminal: a window with a menu bar, a field, Add and a list. Type a line and press Enter, then Tab to Add and press space: the lines appear and the label counts them. Ctrl+B opens File; Right and Enter show About; Escape closes it; Escape again ends the program. Ctrl+Escape and `myapp` find "My App" in the panel's menu. `display contrast on` redraws it in high contrast, and `display accent blue` turns the line under the menu bar blue. `tools/new-app.py myapp` again is refused, and so is `tools/new-app.py make`. `tools/new-app.py myc --c` does the same in C (`make user64 taajui64`). `make app64-test APP=myapp` boots its test. To take them away, delete the files and lines the tool listed.
