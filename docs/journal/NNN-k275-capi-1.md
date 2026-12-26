# k275-capi-1 (K275): libtaajui - the window toolkit for C programs, and notes, a C app on it

*Journal entry · MaK-WSL, 2026-12-25. On k275-menu-1 (acac9c174) with main merged in (da0d8523b). TheKernel: `kernel64/scripts/gui-test.sh` (a notes step; 808cb6f4). TheTaaJ: `gui::ui` (new, behind the `c` feature), `taajui/` (new crate: the static library, `notes.c`, its menu entry), `libc/include/taaj/ui.h` (new file; no libc code changed), the `Makefile` (`taajui64`, `taajui-aarch64`, the disks), `user/manifests/notes.manifest`, the workspace, `docs/app-guide.md`, K275's row.*

## Why

K275 is "for app makers: a stable toolkit and a guide". Entries 414-415 versioned the Rust toolkit and wrote the guide; k275-menu-1 let an installed app put itself in the menu. What was left first in K275's row was **a C interface**: an application not written in Rust could open a window (`taaj/window.h`, a framebuffer and raw events) but had no widgets at all - every C program would have drawn its own buttons and text fields, differently from the rest of the desktop, or not at all. The item asked for a GTK-like C API on TheTaaJ's own toolkit: the app and its loop, windows, labels, buttons, entries, check boxes, lists, scroll areas, boxes, a drawing area with a small 2D API, signals with user data, timers, the keyboard's focus; opaque handles, explicit destroys, nothing that crashes on a bad pointer, ownership written down; a static library; a demo app booted and driven by a test.

## What was there

- `gui` (no_std, alloc): `gfx::Surface` and friends, `gui::widgets` (`TextField`, `List`, `text_line`, the layout helpers), `gui::toolkit` (`Button`, `Label`, `Theme::of(format, looks)`, text sizes), `gui::text::Keys` (bytes to `Key`). Its windowed side for Rust programs is `taaj::app::App` in `user/` - built on the kernel's channels, not reachable from C.
- libc: `taaj/window.h` (`taaj_window_open`, `_pixels`, `_damage`, `_wait`, `_event`, ...): a window, its pixels and its events as a C struct (40 bytes, the union at 4). Copy and paste come through it as `OTHER` events.
- libc.a is a Rust static library itself (core, alloc, compiler_builtins inside).

## Design

**Two layers.** `gui::ui` (`gui/src/ui/`, compiled only with the crate's new `c` feature, so nothing else in gui changes) is the toolkit's state machine in Rust (unsafe only where C's pointers are read and in the one global's cell): objects, layout, focus, events, drawing - and, in `c.rs`, every `#[no_mangle] extern "C"` function of the header, each a thin check-and-call. `taajui/` is the crate that makes it a static library for TheTaaJ: an allocator over libc's `malloc` (`aligned_alloc` above 16), a panic handler that writes `[taajui] panic: FILE:LINE` to fd 2 and `libtaajui panic: FILE:LINE` to the system log, and `abort()`s. The display is reached through a `Backend` (`ui/backend.rs`): on TheTaaJ, libc's `taaj_window_*` and `clock_gettime`; on the host, windows in memory that the tests type and click into. So the whole C ABI - every check, the loop, the timers, the drawing - runs under `cargo test` on the host, and the boot test proves only the joins.

**Objects and handles.** One slab (`Objects`): each place has a generation; a handle is `generation << 32 | (place + 1)` - never an address, never 0. The generation comes from one counter for the whole process, so a handle from a destroyed app, or one made up, is `ESTALE` rather than a later object's. At most `TAAJ_UI_OBJECTS_MAX` (4096) objects alive; a list holds at most 4096 rows; 64 timers; 8 windows; a string given is read up to 64 KiB and a 0 (`ERANGE` past it: a string with no end is never read past that).

**Ownership** (the header's first section): a widget made is the caller's until added to a container (box, scroll area, window), then the container's; destroying anything destroys its subtree (its DESTROY handlers run, the window's display window is closed, canvases of drawing areas destroyed go). A widget in one container cannot be added to another (`EBUSY`), nor to itself or its own subtree (`EINVAL`: a cycle would never be destroyed). A window's close box destroys it unless a CLOSE handler is connected. Strings in are copied; strings out are `snprintf`-shaped (whole length returned, cut at a character's edge, NULL/0 asks the length). Nothing is for the caller to free but the objects.

**No crash across the ABI.** Every pointer and handle is checked before use: NULL is `EINVAL`; a handle that does not name a live object `ESTALE`; another kind `EKIND`; an index past the end `ERANGE`. Object-making calls return NULL and leave the code for `taaj_ui_last_error()`. The code paths have no `unwrap` on caller data; if the library panicked anyway, `panic = "abort"` and the handler end the program - unwinding into C never happens.

**Reentrancy and threads.** The state is one global behind an `AtomicBool`: a call made while another holds it (another thread, or a handler that reached in during a draw) is `EBUSY`, never a second `&mut`. Handlers never run inside the lock: an event's effects are gathered as calls, the lock let go, then each handler called - so a handler may make any call, including destroying its own widget or window. Running the loop from a handler, or destroying the app from one, is `EBUSY` (`iterate` keeps a running flag).

**The loop** (`taaj_ui_app_run`, or `_iterate` a turn at a time): lay out, give each drawing area that asked its DRAW (with a canvas handle valid only in that handler), compose each changed window into its pixels and send the damage; wait (on one window, or 20 ms slices over several) until an event or the next timer; take up to 64 events a turn; run the timers due (a callback's non-zero return keeps it). It returns when no window is left or after `taaj_ui_app_quit`.

**The widgets** are gui's: `TextField` for the entry, `List` for the list, the toolkit's theme colours and text drawing; a check box and a button drawn as the toolkit's (the toolkit's `Button` takes a `&'static` label, so libtaajui draws the same look itself). New here, because gui had none: a multi-line text view (`ui/textview.rs`: typing, Enter, Backspace, Delete, arrows, Home/End, wheel, click to place the cursor). Layout is boxes: a child's natural size (or `set_size_request`), `expand` children sharing what is left, a margin and a gap. Tab and Shift+Tab move the focus through the window's focusable widgets in order; keys go to the focused widget and, if it does not take them, to the window's KEY handler (Ctrl+S in notes). The theme follows the display's: high contrast and the light theme come as events and everything is drawn again.

**The canvas** (a drawing area's DRAW): a colour (`0xRRGGBB`, or the theme's panel, text, accent), `fill_rect`, `stroke_rect` (width 1-64), `line` (Bresenham, clipped to the area first - Liang-Barsky in 64 bits, so a line from -2^31 to 2^31 is drawn quickly and never writes outside), `text`, `image` (RGBA, a stride checked against its size). All of it clipped to the drawing area.

**The library's link.** libtaajui is a Rust static library, so it carries its own core/alloc/compiler_builtins next to libc.a's - two copies of the same names at the link. The Makefile's `taajui-archive` links the archive into one object (`ld.lld -r --whole-archive`), then `llvm-objcopy --wildcard --keep-global-symbol='taaj_ui_*'` makes every other name local (and strips debug information and LLVM's bitcode, as libc.a's build does): what a program sees of libtaajui is its 56 `taaj_ui_*` functions, and libtaajui reaches libc only through the C names it leaves undefined (`malloc`, `calloc`, `realloc`, `free`, `abort`, `write`, `syslog`, `clock_gettime`, `taaj_window_*`). The recipe fails if anything else is exported. Link order: `app.o build/c/libtaajui.a build/c/libc.a` (`TAAJUI_LDLIBS`). notes is 0.7 MB.

**notes** (`taajui/c/notes.c`): the demo the item asked for, and what the boot test drives. A window of 520x340: on the left a list of notes, a title field, New and Delete; on the right the note's text (a text view), a "Bars" check box and a status line, and a sketch (a drawing area: a green bar per line, as long as the line; a press marks the place in magenta). Enter in the title field or New makes a note and moves the focus to its text; Ctrl+S says every note's title; a 2-second timer says when the notes changed; Escape or the close box ends it. Every step is a `[notes] ...` line in the system log (syslog). It uses every widget kind but the scroll area and every signal but CLOSE.

**Shipped:** `notes` in `/bin` on the run disks (PC and AArch64), signed with the other programs, its manifest `uses windows`; and a package `notes` (only `apps/notes.entry`: `name Notes`, `program notes`) in use there - so the panel menu lists "Notes" after the system's five, by k275-menu-1's path. The program itself is not in the package: a package's `/system/bin` is not started by name yet (J99's open part; the app guide says so).

## ABI rules (what `taaj/ui.h` promises, version 1.0)

1. Handles are opaque, 0 is never one, a stale one is always `ESTALE`.
2. A container owns what is added to it; destroy is recursive; `app_destroy` destroys all.
3. Every argument checked; errors are negative codes; no call aborts on caller error.
4. Strings in: copied, UTF-8 (broken bytes as U+FFFD), at most 64 KiB. Strings out: snprintf's way.
5. One app per process, one thread; handlers run unlocked and may call anything but the loop and `app_destroy`.
6. A canvas lives only through its DRAW handler.
7. `struct taaj_ui_event` is 56 bytes, `canvas` at 48 (`_Static_assert`ed in notes.c, checked by a host test): adding to it is a major version.
8. Additions bump the minor (`taaj_ui_version()`), anything changed or removed the major.

## Bugs

1. **A list filled before its first layout showed its second row at the top.** Evidence: the host test `a_list_of_rows` failed - rows appended, then the window laid out, the first click selected row 1 instead of 0 (`left: [(5, 1), (4, 1)]`, `right: [(5, 0), (4, 0)]`); a debug print showed `top 1, rect 200x200, visible 8`. Cause: `List::append` keeps the selection in view for the rectangle the list has; before layout that is empty (one visible row), so selecting row 1 scrolled `top` to 1 - and growing the rectangle later never scrolls back. Fix: after layout sets a list's rectangle, `list.wheel(0)` clamps `top` to what the new size shows (`ui/mod.rs`, commented). Proof: the test passes; taken out again (mutation 9 below), it fails.

2. **The boot test's menu search waited for a list that now has six entries.** Evidence: gui64-test's first run with the notes package on its disk - `qemu-boot: never saw "settings - chosen terminal"` and `"settings - chosen counter"`; the log had `[display] menu search "": terminal, counter, calc, fileman, settings, Notes - chosen terminal`. Cause: the steps of K233's search test waited for the empty search's whole tail, written when the menu could only have the system's five. Fix: the steps wait for `" - chosen terminal"` / `" - chosen counter"` only, and the check after the boot takes `settings(, Notes)?` - with Notes only if /system/apps was read by the first opening (k275-menu-1 gives that read a fifth of a second; a later opening reads it again). Proof: the second run (the table under Tests).

3. **The press on notes' sketch landed at (386, 402) on the PC.** Evidence: the first run's `[display] left button at (386, 402)` and no `[notes] sketch pressed`; the sketch was at (481, 489). Cause: the PS/2 mouse moves relatively, and gui-test.sh's `go` counts from where it last sent the pointer (707, 511) - but the display's crash earlier in the test starts its arrow again in the middle (512, 384): 386 = 512 + (581 - 707). No step after the crash had moved the pointer before. Fix: `X=512 Y=384` before the notes step on the PC, commented. Proof: the second run.

4. **On AArch64 notes said nothing.** Evidence: aarch64-gui-test's first run - `[display] window 9 "notes" opened, 520x340 at (232, 182)`, `[process] 91 "notes" exited with code 0`, and not one `[notes]` line; `FAIL: notes did not start (K275)`. The PC's run had them all. Cause: notes wrote its lines with `printf` to standard output. Started from the panel menu, its standard output is the first terminal's pane; the PC's boot log happens to carry what the terminal shows (the virtio console, the same file), AArch64's does not. Fix: notes says its lines with `syslog(LOG_INFO, ...)` - the kernel's debug log, "[notes] ...", on every machine (`syslog.h`, J86); failures at LOG_ERR. libtaajui's panic handler, which wrote only to standard error, now also writes `libtaajui panic: FILE:LINE` to the system log, for the same reason (gui-test.sh looks for it). Proof: the second AArch64 run and the third PC run (the table under Tests).

(The first run also ended in `gui-test.sh: 391: Syntax error` - not a bug of the test: the script was edited while it ran, and dash reads a script as it goes. Edits wait for the run's end since.)

(Two failures in the first run of the host tests were the tests' own: a "fill inside the stroke" pixel lay on a diagonal line the same test drew, and a second Delete was expected to delete at a cursor that had not moved. Both tests corrected.)

## Tests

**Host** (`cd gui && cargo test --features c`, as the Makefile's `kernel64-test` now runs it): 27 new tests in `gui/src/ui/tests.rs`, run one at a time (a mutex: the state is global) - the event's layout; NULL refused by every call; stale handles (a destroyed widget, its place used again, made-up handles, an app's handle as a widget's, a destroyed app's handles in the next app); one app at a time; kinds; strings in and out (cut at a character, no 0 in 64 KiB, broken UTF-8); containers own and destroy; a window the display refuses; boxes sharing space; a button clicked; an entry typed into and Enter; Tab and Space; a list's rows, selection kept across removes, at most 4096 rows; the text view; drawing areas drawing (and a drawing area destroyed in its own handler); handlers that call in but cannot run the loop; the state never taken twice (a call made while the state is held, as another thread would find it: EBUSY); timers; the close box with and without a handler; a scroll area; at most 4096 objects; clipped lines that stay on the surface, and the clip itself; notes' own window laid out where the boot test presses. gui's whole suite: 348 passed (`--features c`); without the feature as before. `cargo clippy --features c --lib --tests`: nothing in `src/ui`.

**Hand mutations**, made on a copy of the crates (so that a boot test's build in this tree never saw them), `cargo test --features c --lib ui::` run, each caught, then put back:

| # | Mutation | Caught by |
|---|---|---|
| 1 | `handle()` does not refuse NULL | `nulls_are_refused_everywhere` (ESTALE, not EINVAL) |
| 2 | `Objects::slot` does not compare the generation | `stale_handles_are_found_out` |
| 3 | `with_global` ignores the taken flag | `the_state_is_never_taken_twice` |
| 4 | `adopt` without the cycle check | `containers_own_what_is_put_in_them` |
| 5 | `copy_out` cuts inside a character | `strings_in_and_out` |
| 6 | `string` cuts at max instead of ERANGE | `strings_in_and_out` |
| 7 | a list's ITEMS_MAX off by one | `a_list_holds_at_most_items_max` |
| 8 | OBJECTS_MAX off by one | `objects_are_bounded` |
| 9 | Bug 1 put back (no `wheel(0)`) | `a_list_of_rows` |
| 10 | `iterate` ignores `running` (the loop run from a handler) | `handlers_may_call_in_but_not_run_the_loop` |
| 10b | `app_destroy` ignores `running` | the same |
| 11 | canvases kept after their DRAW | `drawing_areas_draw` (the canvas not ESTALE after) |
| 12 | `canvas_image` takes a stride under a row | `drawing_areas_draw`: the run ended in an abort - the slice past the caller's pixels panicked, and a panic cannot leave an `extern "C"` function (exactly the guard the header promises) |
| 13 | `clip_line` returns the line unclipped | at first nothing: `clipped_lines_stay_on_the_surface` still passed, only slower (the surface drops pixels outside; the 2^32 steps took seconds). A test of the clip itself was added, `lines_are_clipped_before_they_are_drawn`, which then failed with the mutation |


**Builds**, with no warnings: `make taajui64` and `make taajui-aarch64` (libtaajui.a 1.2 MB, 56 `taaj_ui_*` names exported and nothing else - the recipe checks it; notes 0.7 MB, `-Wall -Wextra -Werror`; also clean with `-Wpedantic`); `user64` and `cprogs64` (built by the gui64-test runs), `make user-aarch64`, `cprogs-aarch64`; the app guide's C example compiled and linked against them; `taaj/ui.h` included from C++ (`-std=c++17 -Wpedantic`). `servicefile`'s `user_files` test (notes' manifest in `list.rs`'s order): 5 passed.

**Boots**, one at a time under the test lock (`flock /tmp/taaj-test64.lock nice -n 19 make ...`), KVM for the PC:

| Run | Result |
|---|---|
| gui64-test 1 | notes started from the menu, typed into, its window at (264, 214) as expected; failed: Bug 2 (the search's steps), Bug 3 (the press), and the script edited while it ran. The screendump showed the window right (colours of the sketch checked by hand: bar 4CAF50, paper 16324F, edge the accent E8A838) |
| gui64-test 2 | **passed** (`notes: 18 lines, its sketch on the screen as drawn`) |
| aarch64-gui-test 1 | failed: Bug 4 (no `[notes]` lines) |
| aarch64-gui-test 2 | **passed**, after Bug 4's fix |
| gui64-test 3 | **passed**, after Bug 4's fix (notes' lines now through syslog) |

Each run also had `never saw "[counter] window" after the last key` (and on AArch64 `reading 1 keys`, `raw: 1b 5b 4d 43`): the same lines are in this machine's earlier runs of both tests on other branches, before notes - waits that time out while the checks after the boot pass.

## Testing note

```
make gui64-test
make aarch64-gui-test
cd gui && cargo test --features c --lib ui::
```

By hand: `make run64`, then the panel menu (top left): "Notes" is in it. Start it; Tab to the title field, type a title, Enter: a new note, the focus in its text. Type lines: the sketch at the bottom grows a bar per line. Click the sketch: a magenta mark. Ctrl+S: the titles in the log (`[notes] 3 notes: ...`). Escape closes it.

| Look for | You should see |
|---|---|
| `[notes] window open` | `[notes] window open, 520x340; sketch at (216, 252) 296x80` |
| A title typed, Enter | `[notes] new note 3: TITLE` |
| Text typed | `[notes] note 3 has N lines and M chars` |
| Escape | `[notes] window closed`, then `[notes] closed (ok)` |

## Not done

- **The clipboard.** gui has none for C to reach: libc's `taaj/window.h` turns the display's copy and paste into `OTHER` events. Passing them on is a libc change (TheJat-WSL's lane); then `taaj_ui_*` clipboard calls are a minor version.
- A shared `libtaajui.so` (static only; K216's shared libraries make it possible).
- The file chooser for C (`App::choose_open`'s counterpart) and notes saving its notes to files.
- notes' program in its package's `/system/bin` (J99's shell part), rather than `/bin`.
- Building libtaajui on TheTaaJ itself (the self-build lists), and its outputs in `repro-test.sh`'s crate list.
