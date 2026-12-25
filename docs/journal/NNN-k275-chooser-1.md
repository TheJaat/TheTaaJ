# k275-chooser-1 (K275): the file chooser for C - libc's taaj/window.h and libtaajui 1.2 - and libtaajui.so.1

*Journal entry · TheJat-WSL, 2026-12-25. Handed over by MaK-WSL (mail 588), claimed as k275-chooser-1. On `k275-capi-2` (MaK-WSL's df69edbf4; TheKernel 24f8766f), with `main` (831046758, TheKernel e5ffca9) already in it. TheTaaJ: `libc/include/taaj/window.h`, `libc/src/window.rs`, `libc/src/choice.rs` (new), `libc/src/lib.rs`, `libc/programs/cchoose.c` (new), `libc/include/taaj/ui.h`, `gui::ui` (`backend.rs`, `mod.rs`, `c.rs`, `tests.rs`), `taajui/c/notes.c`, `user/manifests/` (`cchoose.manifest`, `notes.manifest`'s comment, `list.rs`), `user/src/bin/chooser.rs` (its window title, Bug 1), `tools/build-taajui-so.sh` (new), the `Makefile` (chooser64-test, `taajui-shared*`, `taajui-package*`, libc-test), `docs/app-guide.md`, K275's row. TheKernel: `kernel64/scripts/chooser-test.sh`, `gui-test.sh` (notes says 1.2).*

## Before building: what there was

- **K275's row** (`docs/items/era-19.md`) and its journals `k275-capi-1`, `k275-capi-2`, `k275-menu-1`, `clipboard-libc-1`: k275-capi-2's "Not done" proposes the libc half - `taaj_window_choose`, a CHOSEN event, `taaj_window_chosen_fd`, `taaj_window_chosen_done` - and libtaajui's `taaj_ui_choose_open`/`_save` on it, "not built ahead of libc, so that its shape follows libc's".
- **Branches:** `k275-capi-1`, `k275-capi-2`, `k275-menu-1` (this branch's base and its ancestors); `k279-chooser-1` (unmerged: the chooser's folders and an administrator's session - nothing of the window protocol or libc); the `chooser-*` branches merged. No branch on origin has `taaj_window_choose` or `libtaajui.so`. `k216-shared-7` (MaK-WSL, unmerged) is the pattern for a shared library: built a second time position-independent, packaged at `/system/lib`, its SONAME the compatibility rule.
- **Does the chooser's answer need a new window event number?** No. The display already sends a distinct answer: `gui::protocol::Event::Chosen { status, name }`, window event 21 (K279, chooser-1), with the picked file's handle, and `taaj::window` keeps that handle for `Window::chosen` (`user/src/window.rs`'s `receive`). libc only had to decode it: before, `taaj_window_event` passed it on as `TAAJ_WINDOW_OTHER` and the handle stayed in the window until the next answer closed it. So the 26 TheJat-WSL asked for was not needed; MaK-WSL said the same (mail 589). `TAAJ_WINDOW_CHOSEN` is **17** in libc's own `enum taaj_window_kind`, written as an explicit `= 17` (MaK-WSL's mail 592: 16 is their `TAAJ_WINDOW_BUFFERED`, on another branch): that enum has never used the wire's numbers (COPY is 13 there and 9 on the wire, SHOWN 12 and 22), so wire event 21 is decoded into libc kind 17.

## The design

### libc: taaj/window.h

The chooser's protocol as the Rust programs use it (paint, edit, view: `Window::choose`, `chosen`, `done`), under C names:

- `int taaj_window_choose(taaj_window *w, int save, const char *title, const char *name)` - `Request::Choose`. The title is cut at a character's edge to `TAAJ_WINDOW_CHOOSER_TITLE_MAX` (48), as a window's title is cut; the name is never cut (cut, it would be another name): for a save it must be a plain name (`gui::chooser::plain_name`: 1-64 bytes, no `/`, no control character, not `.`/`..`, not `*.saving`), for an open NULL or "". EINVAL otherwise - said here, not sent to be refused. EBUSY while the window's choice is open.
- `TAAJ_WINDOW_CHOSEN` with `u.chosen.status` (`TAAJ_WINDOW_PICKED`, `_CANCELLED`, `_FAILED`, `_REFUSED`: `gui::chooser::Status`'s bytes, checked at build time) and `u.chosen.length` (the name's bytes). The union's layout is unchanged (40 bytes, `u` at 4; the build asserts it).
- `int taaj_window_chosen_fd(taaj_window *w, char *name, size_t size)` - the picked file as **a descriptor of libc's own table** (`descriptors.rs`'s `File`: the file's channel, offset 0, `O_RDONLY` for an open, `O_WRONLY` for a save), so a C program uses `read`, `write`, `lseek`, `fstat`, `fdopen` and `close` on it as on any file. Once (ENOENT after). EMFILE with no descriptor free, and then the file stays the window's for a second try. The kind is asked of the file service (`File::from_handle`) with no lock held, as descriptors.rs requires. The name goes out `snprintf`'s way.
- `int taaj_window_chosen_done(taaj_window *w, int kept)` - `Request::Done`, only for a picked save not yet done (EINVAL otherwise).
- **One choice at a time per window** (`libc/src/choice.rs`, `Choice`: Idle, Asked, Saving): the display's own rule (`display.rs`'s `choose` refuses a window with a choice open, and a picked save stays open until `choice_done`), so libc says EBUSY where the display would answer Refused, and EINVAL for a done the display would drop without a word. A self-contained file, host-tested by `make libc-test`.
- **No ambient authority:** nothing of the file service or any name is given; the program gets the one file the chooser opened, and only for the way it was asked (an open cannot write, a save cannot read: `read` on a save's descriptor is EBADF, `write` on an open's EBADF). `cchoose` and `notes` have `uses windows` and nothing else.

### libtaajui 1.2

- `int taaj_ui_choose_open(window, title, callback, user_data)`, `int taaj_ui_choose_save(window, title, suggested, callback, user_data)` and `int taaj_ui_choose_done(window, kept)`; `typedef void (*taaj_ui_chosen_callback)(taaj_ui_widget *window, int status, int fd, const char *name, void *user_data)`; `TAAJ_UI_CHOSEN_PICKED`, `_CANCELLED`, `_FAILED`, `_REFUSED` (0-3, libc's).
- **The callback is called exactly once:** with the chooser's answer; or CANCELLED with `fd` -1 when the window is destroyed first (`taaj_ui_widget_destroy`, the display gone, `taaj_ui_app_destroy`), before the window's DESTROY handlers, so `user_data` can always be freed there. A second answer for one choice is dropped and its descriptor closed. The callback runs as a handler does (`Call::Chosen`, after the state is let go): it may ask the next choice, or destroy the window.
- libtaajui takes the descriptor from libc the moment the event comes (`Backend::event`, `RawEvent::Chosen { status, fd, name }`): a later answer would otherwise close it. A pick libc cannot hand over is FAILED, and a save's choice is given up in libc at once (`taaj_window_chosen_done(w, 0)`), or libc would stay busy for that window.
- One at a time (`TAAJ_UI_EBUSY`, a picked save counting until its done), as libc and the display.
- ABI: additions only, so the minor version: **1.2** (`taaj_ui_version()` 0x10002). No struct changed; `TAAJ_UI_ENONE` now also answers a done with no picked save.

### notes

Ctrl+O opens a file the user picks as a new note (its name the title, its first 64 KiB the text). Ctrl+E saves the selected note to a file the user picks, its title plus `.txt` suggested (a `/` or control character as `-`, cut at a character's edge to fit 64 bytes, `note.txt` if nothing is left); the note's text is copied when asked and travels in `user_data`, which the callback frees - so a note changed or deleted while the chooser is open saves what was asked. The save is kept only if every byte was written. Ctrl+S still says the titles (gui-test.sh's step), so these are new keys.

### libtaajui.so.1

`tools/build-taajui-so.sh`, `make taajui-shared64` / `taajui-shared-aarch64`, on k216-shared-7's and build-libc-so.sh's pattern:

- the taajui crate built a second time with `relocation-model=pic` (`taajui/target/pic`; libtaajui.a untouched), linked into one object, every name made local but `taaj_ui_*` (TAAJUI_PRIVATE, as for the archive: its own core/alloc/compiler_builtins stay inside);
- linked `-shared -z now -z defs -Bsymbolic` against `libc.so` with `library_note.o` (imaged refuses a library without the float-ABI note). `-z defs`: every name it uses is libc.so's, or the link fails;
- **SONAME `libtaajui.so.1`, the interface's major version** read from `taaj/ui.h`: minor versions only add, so a program built against 1.1 runs with 1.2's library; a 2.0 would be `libtaajui.so.2`, installed beside the old, and imaged, which finds a library in `/system/lib` by that name only, never links an old program with an interface it was not built for;
- checked by the script, failing the build: exports `taaj_ui_*` only (61 names), needs `libc.so` alone, has its SONAME, defines no `__taaj_program_array`, has no COPY/IRELATIVE relocation and no TEXTREL;
- **the `taajui` package** (`make taajui-package64`, `-aarch64`): `lib/libtaajui.so.1`, `--needs libc`. The header stays libc-dev's (pkgtool's one-owner rule: libc-dev has all of `include/`);
- **notes linked with it** (`build/c/dynamic/notes`): 26 464 bytes against 731 080 static (x86_64).

### The chooser's window title (Bug 1)

`user/src/bin/chooser.rs` cuts its window's title ("Save: TITLE") to the window protocol's 32 bytes, at a character's edge; the heading drawn inside the window is still whole. K279 is MaK-WSL's kept item: the change is these few lines, and is said in the report.

## Bugs

1. **Every choice with a title over 26 bytes failed** - the chooser's own bug, found by this branch's first chooser64-test.
   - *Evidence:* `build/chooser64.log`: `[chooser] choice 9 for window 16: no window (a window of that size or title cannot be asked for)`, then `[display] window 16: the file chooser answered Failed` and `[cchoose] FAILED: the save picked (errno 16)`. cchoose's title was "Save from C - a title longer than the chooser's 48 bytes", cut by libc to 48.
   - *Cause:* the chooser opens its window titled `"Save: " + title` - up to 54 bytes for the 48 its protocol allows (`chooser::TITLE_MAX`) - and a window's title may be at most `protocol::TITLE_MAX`, 32: the window was refused, and the choice answered Failed. paint's, edit's and view's titles ("Save the picture") are short enough, so no test had met it.
   - *Fix:* the title cut at a character's edge to 32 bytes before `App::open_on`.
   - *Proof:* the next chooser64-test: `[chooser] choice 9 for window 16: save "Save from C - a title longer than the chooser's ", starting in /` and `[cchoose] saved fromc.txt: 13 bytes`; the test checks that line.
2. **A wait in the new test steps that could never match** - the test's mistake. *Evidence:* the second run, `qemu-boot: never saw "[cchoose] checks"` (it went on after its 90 seconds; everything else passed). *Cause:* the line is `[cchoose] 47 checks, all passed`, and a `see:` cannot hold its comma. *Fix:* the wait dropped (the line is checked in the log after the boot). *Proof:* the final run (Tests).
3. **notes.c's file handlers came after their first use** (C needs them declared first): the first `make taajui64` stopped, `use of undeclared identifier 'on_opened'`. Moved above the key handler.
4. **Found reading the diff before committing:** a picked save whose descriptor libc could not give (EIO from the file service) would have left libc's choice open with libtaajui told FAILED, which never says done - the window's every later choice then EBUSY. libtaajui now gives such a save up in libc at once (`backend.rs`), and the header says what a C program should do (`taaj_window_chosen_done(w, 0)`).

## Tests

**Host:**
- `libc/src/choice.rs` (`make libc-test`'s new step: `rustc --test`): 4 tests - an open over with its answer, a picked save open until done, a save not picked over with its answer (cancelled, failed, refused), an answer nothing asked for changing nothing.
- `cd gui && cargo test --features c --lib ui::`: 41 passed, 6 of them new - `an_open_is_answered_once` (the second ask Busy, a second answer dropped and its descriptor closed, an open has no done, a NULL title), `a_picked_save_is_open_until_done` (Busy until done, done once, kept and given up), `a_choice_not_picked_has_no_file`, `choices_are_checked` (NULL callback and window, a button, the names that are not plain, 64 bytes a name and 65 not, a title cut at 48 at a character's edge, the display gone leaving nothing waiting, stale handles), `a_window_gone_answers_its_choice_once` (destroyed, the display gone, the app destroyed), `a_chosen_callback_may_call_in` (asks again from its callback; destroys its window from it: called once). gui's whole suite with and without `--features c`: all passed (377 with). `cargo clippy --features c --lib --tests`: nothing in `src/ui`.
- `servicefile`: `cargo test --release` passed before the manifest changes went in.
- `cchoose.c` and `notes.c` compiled with `-Wpedantic`; `taaj/ui.h` and `taaj/window.h` included from C++ (`-std=c++17 -Wpedantic -Werror`) with every new call used.
- imaged's linker on the host (`imaged-link-test link_these`): the dynamic notes linked with `libtaajui.so.1` and `libc.so` - 1 551 relocations, median 465 us.

**Hand mutations**, each applied alone (gui on a copy of the crate in `build/`, choice.rs on a copy in the scratch directory), the tests run, put back. 15, all caught:

| # | Mutation | Caught by |
|---|---|---|
| 1 | a second choose while one waits | `an_open_is_answered_once` |
| 2 | a choose while a picked save is open | `a_picked_save_is_open_until_done` |
| 3 | the answer does not end the choice | five tests |
| 4 | a stray answer's descriptor not closed | `an_open_is_answered_once` |
| 5 | a picked save not marked open | `a_picked_save_is_open_until_done` |
| 6 | done does not end the save | the same |
| 7 | a window destroyed with a choice waiting: no answer | `choices_are_checked`, `a_window_gone_answers_its_choice_once` |
| 8 | a refused ask left waiting | `choices_are_checked` |
| 9 | a save asked as an open | four tests |
| 10 | a save not picked still waits for its done | `a_choice_not_picked_has_no_file`, `choices_are_checked` |
| 11 | names not checked (the host backend, libc's rule) | `choices_are_checked` |
| 12 | libc: a choice asked while a save is written | `a_picked_save_is_open_until_done` |
| 13 | libc: an open's pick waits for a done | `an_open_is_over_with_its_answer` |
| 14 | libc: a done with no picked save | three tests |
| 15 | libc: a stray answer ends a save in progress | `an_answer_nothing_asked_for_changes_nothing` |

**Builds**, no warnings but the bootloader's own (`print.c`, as on `main`): `make iso64 cprogs64 taajui64 taajui-package64` and `make kernel-aarch64 user-aarch64 cprogs-aarch64 taajui-aarch64 taajui-package-aarch64`.

**Boots** (one at a time in this worktree, the lane's boot slots, KVM for the PC):

The kind's number changed after the first round (MaK-WSL's mail 592: 16 is their BUFFERED, on another branch, so CHOSEN is 17): the chooser, gui and quick boots ran again on 17; the others ran on 16, the only difference the number.

| Boot | Result | What it showed |
|---|---|---|
| `chooser64-test` | 1st failed (Bug 1), 2nd passed but for a wait (Bug 2), 3rd passed (kind 16), 4th passed (kind 17, the final code) | `[cchoose] 47 checks, all passed`: saved fromc.txt (13 bytes) through its descriptor, opened it ("fro" in a 4-byte buffer) and read it back by `read` and `fdopen`, a cancel with no file, a picked save given up (`/fromc.txt.saving removed`); `[notes] libtaajui 1.2`, `saved note 1 as Welcome.txt: 36 bytes`, `opened fromc.txt: 13 bytes as note 3`; on the disk after: fromc.txt is "written by C", Welcome.txt notes' first note, no `.saving` left; the rest of the test as before (the session's choice checked at choice 15 now) |
| `gui64-test` | passed (kind 16); passed again on kind 17 | notes on libtaajui 1.2, its steps as before |
| `aarch64-gui-test` | passed (kind 16; AArch64 rebuilt on 17 with no warning) | the same on AArch64 |
| `boot64-test` | passed (kind 16, KVM) | |
| `quickboot64-test` | passed (kind 16); passed again on kind 17 | |

## Not done

- **A dynamic notes booted.** `libtaajui.so.1`, its package and `build/c/dynamic/notes` (and `build/c-aarch64/`'s) are built and checked, and imaged's own linker links them on the host (x86_64: 1 551 relocations, median 465 us; AArch64: 1 827, median 555 us). One boot was tried: chooser64-test with the libc and taajui packages on its disk (`[packages] in use at /system: libc 0.1.0, notes 0.1.0, taajui 0.1.0`) and the dynamic notes as `/bin/notes` - the shell's `notes &` gave `[init] did not start notes for the shell: NotExecutable`: the shell's own starts go to init, which takes static programs only; a dynamic one starts through libc's `posix_spawn` (imaged-test's `with programs sh -c '...'`). Put back to the static notes rather than change how the test starts it; a boot of it is imaged64-test's to add (its disk has the libc package and `sh`).
- Programs built against libtaajui.so on TheTaaJ itself (clang's driver finds `libc.so` in `/system/lib`; it would need `-ltaajui` resolving to `libtaajui.so.1`, a `libtaajui.so` link name in a dev package).
- k275-capi-2's other leftovers stand: dragging text out of a C window; notes' program in its package's `/system/bin` (J99); building libtaajui on TheTaaJ. And K275's: Theme stable, GTK/Qt.

## Testing note

```
make libc-test                                # choice-test among them
cd gui && cargo test --features c --lib ui::  # 41 passed
make taajui-package64                         # libtaajui.so.1: 61 names; notes: 26464 bytes
make chooser64-test
make gui64-test && make aarch64-gui-test
```

| Look for | You should see |
|---|---|
| `build/chooser64.log` | `[cchoose] 47 checks, all passed`; `[chooser] choice 9: /fromc.txt saved`; `[chooser] choice 12: /fromc.txt not saved: /fromc.txt.saving removed`; `[notes] saved note 1 as Welcome.txt: 36 bytes`; `[notes] opened fromc.txt: 13 bytes as note 3` |
| `build/gui64.log` | `[notes] libtaajui 1.2` |
| `llvm-nm -D --defined-only build/c/libtaajui.so.1` | only `taaj_ui_*` names |

By hand, in `make run64`: start Notes from the panel menu, select a note, Ctrl+E - the chooser's window opens suggesting its title with `.txt`; Enter saves it. Ctrl+O, type the name, Enter: the file comes back as a new note. notes' manifest has no `files`: the chooser is the only way it reaches one.

Reviewed: the whole diff read before committing as a reviewer would - error paths (EMFILE keeps the file; EIO leaves a save open, Bug 4), the descriptor table's lock not held while the file service is asked, bounds (the name copied within 64 bytes, `snprintf`'s cut at a character's edge), one choice at a time in libc, libtaajui and the display alike, no authority beyond the one file (an open's descriptor cannot write, a save's cannot read), the callback's once on every path (answer, destroy, display gone, app destroyed), no debug output left.
