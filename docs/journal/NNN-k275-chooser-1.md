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
- `int taaj_window_chosen_fd(taaj_window *w, char *name, size_t size)` - the picked file as **a descriptor of libc's own table** (`descriptors.rs`'s `File`: the file's channel, offset 0, `O_RDONLY` for an open, `O_WRONLY` for a save), so a C program uses `read`, `write`, `lseek`, `fstat`, `fdopen` and `close` on it as on any file. Once (ENOENT after). EMFILE with no descriptor free - when asked, or when the slot was to be filled (another thread took the last) - and then the file is kept for a second try (in the window, or in libc's `CWindow::file` once taken out of it; review A4). The kind is asked of the file service (`File::from_handle`) with no lock held, as descriptors.rs requires; the slot is found and filled under one lock. Close-on-exec, as window.h says. Its `File::path` is `chooser:NAME` (`descriptors::CHOSEN_PATH`), not a path: the file is in the chooser's namespace, not the program's, so fstat looks for no mount on it and `fchdir`/`fdopendir` refuse it (ENOTDIR). The name goes out `snprintf`'s way.
- `int taaj_window_chosen_done(taaj_window *w, int kept)` - `Request::Done`, only for a picked save not yet done (EINVAL otherwise).
- **One choice at a time per window** (`libc/src/choice.rs`, `Choice`: Idle, Asked, Saving): the display's own rule (`display.rs`'s `choose` refuses a window with a choice open, and a picked save stays open until `choice_done`), so libc says EBUSY where the display would answer Refused, and EINVAL for a done the display would drop without a word. A self-contained file, host-tested by `make libc-test`.
- **No ambient authority:** nothing of the file service or any name is given; the program gets the one file the chooser opened, and only for the way it was asked, enforced by the file service, not only by libc: an open's channel is the file service's read-only one (every change ReadOnly), and a save's is **written only** (review A1: the chooser opens `TARGET.saving` with `open::WRITE` and without `open::READ`, and the service now refuses READ, READ_INTO, READ_INTO_AT, MAP and STREAM_IN on such a channel with NotPermitted, and any OPEN from it that would read - so even raw file-protocol requests, after the save is kept and the channel follows the rename to the user's target, get none of the file's bytes). libc says the same first: `read`/`pread` on a save's descriptor are EBADF, `write` on an open's EBADF. What a write-only channel still answers: STAT (fstat on O_WRONLY). Its attributes are refused too (second review, B1: they are user data, and a kept save's file is given the replaced file's); libc's fsetxattr writes through such a channel as given. `cchoose` and `notes` have `uses windows` and nothing else.

### libtaajui 1.2

- `int taaj_ui_choose_open(window, title, callback, user_data)`, `int taaj_ui_choose_save(window, title, suggested, callback, user_data)` and `int taaj_ui_choose_done(window, kept)`; `typedef void (*taaj_ui_chosen_callback)(taaj_ui_widget *window, int status, int fd, const char *name, void *user_data)`; `TAAJ_UI_CHOSEN_PICKED`, `_CANCELLED`, `_FAILED`, `_REFUSED` (0-3, libc's).
- **The callback is called exactly once:** with the chooser's answer; or CANCELLED with `fd` -1 when the window is destroyed first (`taaj_ui_widget_destroy`, the display gone, `taaj_ui_app_destroy`), before the window's DESTROY handlers, so `user_data` can always be freed there. A second answer for one choice is dropped and its descriptor closed. The callback runs as a handler does (`Call::Chosen`, after the state is let go): it may ask the next choice, or destroy the window.
- libtaajui takes the descriptor from libc the moment the event comes (`Backend::event`, `RawEvent::Chosen { status, fd, name }`): a later answer would otherwise close it. A pick libc cannot hand over is FAILED, and a save's choice is given up in libc at once (`taaj_window_chosen_done(w, 0)`), or libc would stay busy for that window.
- One at a time (`TAAJ_UI_EBUSY`, a picked save counting until its done), as libc and the display.
- ABI: additions only, so the minor version: **1.2** (`taaj_ui_version()` 0x10002). No struct changed; `TAAJ_UI_ENONE` now also answers a done with no picked save.

### notes

Ctrl+O opens a file the user picks as a new note (its name the title, its first 64 KiB the text). Ctrl+E saves the selected note to a file the user picks, its title plus `.txt` suggested (`taajui/c/notes_name.h`, host-tested: the title decoded as UTF-8 and every `/`, control character - C0, DEL and C1, all that `plain_name`'s `char::is_control` refuses - bidirectional control, and byte that is not UTF-8 as `-`; cut at a character's edge to fit 64 bytes, `note.txt` if nothing is left); the note's text is copied when asked and travels in `user_data`, which the callback frees - so a note changed or deleted while the chooser is open saves what was asked. The save is kept only if every byte was written. Ctrl+S still says the titles (gui-test.sh's step), so these are new keys.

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

## Bugs found by review

An independent review of the branch as handed over (d88402c38, TheKernel 8639aadd) found these; each fixed in new commits, each with a test that fails without the fix (Tests, "After the review": mutations R1-R20).

- **A1. A save's descriptor could be read - "a save cannot read" was libc's say only.**
  - *Cause:* the chooser opens a save as `open::WRITE | open::CREATE | open::TRUNCATE`, but the file service had two levels only (`fileserver/src/nodes.rs`'s `opened`: `access = if writes { access } else { ReadOnly }`), and never looked at `open::READ` ("every open allows that; the flag is for clarity"). A WRITE-only open was a read-write channel; libc's O_WRONLY only stopped libc's own `read`. A program sending raw file-protocol requests on the descriptor's channel (READ, READ_INTO, MAP, STREAM_IN) got the file's bytes - and after `done(kept=1)` the channel follows the rename onto the user's target, so a save of an existing file read what the user had there before.
  - *Fix (file service):* a write-only level - `Node::reads`, false for a file opened with WRITE and without READ (a directory is always read: its names are what it is opened for; an open without WRITE reads whether or not it says READ, as before, so no open that read before stops). `Nodes::may_read` refuses, with NotPermitted, the requests that give the file's bytes (`gives_contents`: READ, READ_INTO, READ_INTO_AT, MAP - read or write, the pages hold the bytes - STREAM_IN; and LIST, QUERY, READLINK, which a file never answers anyway), on every path they come by (`answer`, `serve_into`, `mapped`, `open_stream`); an OPEN on such a channel that would read (READ asked, or WRITE not) is refused, and one that writes gives another write-only channel; a node kept with the service's hold carries the level (`describe`'s fourth byte, WRITTEN_ONLY; a record saying a directory is written only is refused). STAT, ACCESS, WATCH and LOCK still answer, as on a Linux O_WRONLY descriptor. (This first fix left ATTRS and ATTR_READ answered too, reasoning from Linux's fgetxattr on O_WRONLY - wrong, see the second review's B1: Linux checks the inode's MAY_READ there, and here the channel is the whole permission.) `protocol::open::READ`'s and `Status::NotPermitted`'s comments say so.
  - *Every in-tree open with WRITE and no READ, checked (grep `open::WRITE` and `O_WRONLY`):* libc's `open_flags` (O_WRONLY: C programs, which read only through libc - EBADF already - and whose `mmap`/`__taaj_file_map`/`__taaj_file_read_into` check `reads()` first); libc's directory opens (`descriptors.rs` 522, `spawn.rs`'s `open_root`, `namespace.rs`: directories, and with READ); `fsbench`'s small files (written, then read by name on the root's channel); the chooser's save (written only - the point); `viewescape`'s and `session.rs`'s opens (directories and views). None reads back through a write-only channel, so no READ had to be added. The host tests that did (`open_files_follow_their_file`'s `made` and `emptied`, `MAKE` in the commit tests) now open with READ, as their reads need.
  - *Also in the chooser* (`user/src/bin/chooser.rs`, K279; MaK-WSL agreed these are this branch's, mail 600): `TARGET.saving` was opened `WRITE | CREATE | TRUNCATE` without NOFOLLOW, so a symbolic link planted there would have been followed - its target emptied and handed out - and a planted regular file (a second name of another file, J109's hard links) emptied and reused. Now the save always writes a new file: whatever has the name - a stale one a crash left, or something planted - is removed first (`fileserver::save::clear_stale`: the name only, never what a link names or a second name's other names; nothing there is fine; a removal that fails, a directory with something in it, refuses the save), then it is opened `WRITE | CREATE | EXCLUSIVE | NOFOLLOW` - Exists if anything came back in between, and the save answers Failed.
  - *Proof:* `a_file_opened_to_write_only_gives_nothing_of_what_it_holds` (fileserver): READ, READ_INTO, READ_INTO_AT, MAP, STREAM_IN, LIST, QUERY, READLINK refused, nothing written into the buffer; no reading channel re-opened from it; written, truncated, stamped, STAT said, an attribute written; a second channel from it written only too; still written only after a rename onto another file and after a hold's restore; the chooser's flags refusing a planted link and a planted file (Exists, the file not emptied) and making a new file written only. `a_stale_or_planted_saving_is_cleared_and_never_reused` (fileserver::save): a second name of another file, a stale file and a symbolic link planted as `f.saving` each removed with the other file whole, a directory with something in it refused (NotEmpty). In the boot, `choosecheck abandon` asks READ and MAP straight on a save's channel (taaj::files, below libc): `refused (true), mapped: refused (true)`.
- **A2. A note whose title had a C1 control could never be saved.** *Cause:* notes.c's `file_name` turned only bytes below 0x20 and 0x7F into `-`, but `gui::chooser::plain_name` refuses every `char::is_control()` - C1 (U+0080-U+009F) too: a title with U+0085 gave a name libtaajui refused (EINVAL) before asking. *Fix:* `file_name` moved to `taajui/c/notes_name.h` and decodes UTF-8: every control character (C0, DEL, C1), `/`, byte that is not well-formed UTF-8 (stray continuation, overlong, surrogate, cut short) and bidirectional control (ALM, LRM, RLM, U+202A-202E, U+2066-2069 - they turn the name shown around, `evil<RLO>txt.exe`) is one `-`. *Proof:* `notes_name_test.c` (make libc-test, ASan/UBSan): the cases, and every two-byte start before U+00A0 giving a name that passes plain_name's rule written again in C. *A weaker concern, not changed:* `plain_name` itself allows the bidirectional controls in a name an application suggests (and the user types); the chooser shows names as they are. That is K279's to decide (the display draws the name; a name the user picks with such a character is theirs).
- **A3. A picked file never taken stayed open past a later answer; a Picked answer without a handle would have handed out the old file.** *Cause:* `user/src/window.rs`'s `receive` replaced (and closed) the kept handle only on a Picked answer carrying one: a Cancelled, Failed or Refused answer left an untaken pick's file open in the window (until another pick or the window's close), and a Picked answer with no handle left the old file to be taken as the new pick's. *Fix:* the decision is `gui::chooser::chosen_handles`: every Chosen answer replaces what is kept - the Picked answer's first handle, or nothing - and the old file is closed. *Proof:* `a_window_keeps_only_the_last_picks_file` (gui).
- **A4. The EMFILE race in `taaj_window_chosen_fd` lost the file.** *Cause:* the free-slot check and the insert were two `descriptors::with` calls with `picked` cleared and the handle taken out of the window between them: another thread taking the last descriptor in between made the second fail EMFILE with the file already dropped - the header's "the file is kept" untrue. *Fix:* the slot is found and filled under one lock; if none is free then, the file (already asked its kind) is kept in `CWindow::file` with the pick for the next call, and let go by the next answer or the window's close. (Not the reviewer's placeholder slot: an `Open::Reserved` would have had to be handled by every `match` on the table - poll, spawn's inheritance, fstat, close by another thread - where keeping the file back needs nothing of the table.) *Proof:* cchoose fills its table with `dup` and checks EMFILE, then one closed and the file given (`the open's descriptor, after one was closed`, read back whole). The race itself needs a second thread between two locks - not made to happen in a boot; the path is the same `window.file` the early EMFILE does not use, read in review.
- **Weaker, also fixed:**
  - `tools/build-taajui-so.sh` looked at llvm-readelf's and llvm-nm's output through pipes, where `sh` counts only the last command's status: a failing readelf made `grep -q COPY` find nothing and pass. Every tool's output is now taken into a variable first (with `set -e`, a failure stops the script; `sh` has no portable pipefail), and an empty answer fails. The dynamic notes is checked for COPY, IRELATIVE and TEXTREL too (none). `the_header_s_version_is_the_library_s` (gui, `--features c`): `gui::ui::VERSION` is taaj/ui.h's TAAJ_UI_VERSION_MAJOR and _MINOR, and `taaj_ui_version()` both - the SONAME comes from the header's major.
  - The chosen descriptor is close-on-exec (window.h): a program this one starts is not given the user's file unless fcntl says so. cchoose checks FD_CLOEXEC on both.
  - `File::path` was the bare name ("fromc.txt"), which fstat took for a path in the program's namespace (`mount_of`) and fchdir/fdopendir would have used as one. Now `chooser:NAME`, documented on `File::path`: no mount looked for, fchdir and fdopendir ENOTDIR. cchoose checks fchdir.

## Bugs found by second review

A second independent review of the fixed branch confirmed that every other request is closed on a write-only channel, with no way back to a reading one (TWIN, `..`, OPEN), that a restart keeps the level, that `clear_stale` with `EXCLUSIVE | NOFOLLOW` is race-safe, and that A2-A4 are right. It found one real bug and some smaller points; each fixed in a new commit, each with a test that fails without the fix (mutations R21-R24, and cchoose's new checks).

- **B1 (real). After a kept save, the write-only channel could read the replaced file's attributes.**
  - *Cause:* `save::put_in_place` copies the target's attributes onto `TARGET.saving` before the rename, and ATTRS and ATTR_READ were left answered on a write-only channel - this branch's own reasoning in A1, from Linux's fgetxattr working on an O_WRONLY descriptor. That analogy was wrong: Linux checks the inode's MAY_READ for it, the descriptor's mode does not matter; here the channel *is* the permission, and on TaajFS attributes are user data (J111's tags, ratings). So a program handed a save could learn the tags of the file the user chose to replace.
  - *Fix:* ATTRS and ATTR_READ in `gives_contents` (STAT and ACCESS still answered). libc's `fsetxattr` asks an attribute's type before writing (to keep it): on a write-only descriptor that is now refused, so `xattr.rs`'s `set` takes NotPermitted from that question as "type unknown" and writes the value as given (raw); with XATTR_CREATE or XATTR_REPLACE, which it then cannot check, EPERM.
  - *Proof:* `a_file_opened_to_write_only_gives_nothing_of_what_it_holds`: after the rename over a file whose attribute was copied on first (as `put_in_place` does), ATTR_READ and ATTRS on the save's channel are NotPermitted while the root reads the attribute. cchoose, through a save's O_WRONLY descriptor: `fsetxattr` works; `fgetxattr` and `flistxattr` are EPERM - refused by the service, not libc; `fsetxattr` with XATTR_REPLACE EPERM.
- **W1. One place that every request goes by.** Rather than move the check into serve.rs (J115's request paths, MaK-WSL's claim), a test walks it: `no_request_on_a_write_only_channel_gives_what_the_file_holds` sends every request byte 0-255 (CRASH and STALL too since the third review) on a write-only file's channel and checks that no reply holds the file's bytes, an attribute's name or its value, and that each `gives_contents` names is NotPermitted - and that the same requests on a channel that reads do give them (READ, ATTRS, ATTR_READ: the check can see a leak). A request added later that answers with the file's contents fails it. READ_INTO, READ_INTO_AT, MAP and STREAM_IN come by their own entry points (`serve_into`, `map_target`, `open_stream`), which `a_file_opened_to_..._holds` asks directly.
- **W2. `taaj_window_chosen_done` left the pick.** A save given up (or kept) before its descriptor was taken left `picked` and the file waiting, and a later `taaj_window_chosen_fd` handed it out after the save was over. Now `done` drops `picked`, libc's kept `file` and the window's handle. *Proof:* cchoose's fourth choice is given up before its file is taken, then `taaj_window_chosen_fd` is ENOENT.
- **W3. `clear_stale` would remove a directory named `TARGET.saving`** (an empty one; REMOVE takes empty directories). A directory is never a save's: `Beside::is_directory` (not following a link) is asked first and the save refused (`NotCleared::Directory`, IsDirectory in the chooser); only a file or a symbolic link is removed. And the chooser gives up (removes) `TARGET.saving` after a failure only if its own create-new open made it: one refused Exists is someone else's, left alone. *Proof:* `a_stale_or_planted_saving_is_cleared_and_never_reused`: an empty and a full directory both refused and left; a link to a directory removed, the directory kept.

## Bugs found by third review

A third independent review found no real bug in the second round's fixes: it checked the byte walk, the ATTRS refusal, libc's xattr EPERM flags, the chooser removing `.saving` only when its own open made it, `chosen_done` letting the handle go (no double close), and that the merge of k275-capi-2 is journal only. It asked for these; each fixed in one new commit, with a test that fails without it (mutations R25-R27):

- **C1. `taaj_window_chosen_done(window, 1)` for a save whose file was never taken.** Done(kept) went to the chooser, which put the empty `TARGET.saving` in place of the file the user chose - emptying it. Now libc keeps `taken` (set when `taaj_window_chosen_fd` gives a descriptor, cleared with each answer): kept is sent only if the file was taken; otherwise the save is given up and `done` is -1 EINVAL, so the program knows nothing was kept. Given up rather than only refused, so no later call can keep it. window.h says so, at `chosen_fd`'s "a file not taken" too. *Proof:* cchoose's fourth save is said kept before its file is taken: EINVAL, then `done(window, 0)` EINVAL (given up already), `chosen_fd` ENOENT; the boot script finds `fromc.txt.saving removed` and fromc.txt as saved first. With the mutation (R27) the boot failed: `[cchoose] FAILED: a save kept with its file never taken`, then `[chooser] choice 12: /fromc.txt saved`.
- **C2. CRASH and STALL on a file's channel.** A program handed a save (or any file opened to change) could crash or stall the file service, which every program waits on. Now refused NotPermitted on every channel that stands for one file (`Kind::File`: a save's, an open's, one opened both ways); a directory's channel that may change files, the root's that the tests use, still has them. *Proof:* `no_file_s_channel_stops_or_holds_the_service` (since the final review `only_the_root_s_channel_stops_or_holds_the_service`, below); and the W1 walk now sends them as well.
- **C3. ATTR_REMOVE on a write-only channel** answered Ok or NoAttribute, which says whether the file has an attribute of the name given, one guess at a time. Now in `gives_contents`: NotPermitted (fremovexattr on a save's descriptor is EPERM, cchoose checks it; Linux would allow it on O_WRONLY). *Proof:* `a_file_opened_to_write_only_...` removes an attribute there and one not there: both NotPermitted; on a channel that reads, NoAttribute as before. ATTR_WRITE's TooBig is under Not done.

## Bugs found by the final review

The final check of the third round found no bug in it (`taken`, the file channels' CRASH and STALL, ATTR_REMOVE; libtaajui unaffected). It found one real bug beside fix C2, older than this branch, and one in libc's answer handling; fixed in one new commit, each with a test that fails without it (R28-R30):

- **D1 (real, older than the branch). Any program could stall or crash a shared file service through a directory's channel.** Every user session is given `tmp` as a writable directory on the shared tmp service (user/src/session.rs), and taaj_mount's channels are directories opened the same way (libc/src/namespace.rs). C2 refused CRASH and STALL only on a file's channel, so any program could hold every user's `/tmp` for 30 s again and again, or crash it (the poison counts request bytes, so a changed name is a new request: no limit). *Fix:* CRASH and STALL only on the service's own root channel; the read-only root's still says ReadOnly (fscheck checks it); every opened node, file or directory, NotPermitted. The senders, each checked to use the root's channel: fscheck (the kernel's selftest gives it the root's two channels, `selftest/user.rs`), `poisoned` and `survive` (typed in boot64-test's shell, whose `files` is init's root channel - the boot passed), the shell's `fs stall` (the same channel; no test types it), viewescape (expects NotPermitted through a view: unchanged). None needed a test-build flag. *Proof:* `only_the_root_s_channel_stops_or_holds_the_service`: refused on a file's channels, a session-style `tmp` opened to change files, a directory opened from it, and the root opened again as a directory; ReadOnly on the read-only root; Ok on the root. R28 (C2's file-only check) and R29 (the read-only root refused NotPermitted, not ReadOnly) caught.
- **D2. An answer during a save wiped the save's state.** While a picked save was written (`Choice::Saving`), a TAAJ_WINDOW_CHOSEN nothing asked for (a display started again, a second answer) still cleared `picked`, `file` and `taken`, so a later `done(window, 1)` gave up a save that was written - after C1, with EINVAL, but the user's data lost. *Fix:* `Choice::answered` returns None while a save is written; libc then changes nothing of the save, closes the answer's own file (never handed out) and gives the program no event. One case it cannot keep: a save's file not taken yet was already closed by taaj::window's receive (any answer replaces the waiting file), so that pick goes and a `done(kept)` is refused - nothing was written to it. *Proof:* cchoose cannot make the display send a stray answer, so a libc unit test: `an_answer_nothing_asked_for_changes_nothing` (choice.rs, in `make libc-test`) checks None for every status while saving, the save still waiting for its done. R30 (Saving answered as an open's, the code before) caught.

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

### After the review

**Host:**
- `fileserver`: `cargo test --release`, all passed (249 + 7 + 3 after the second review), 3 new: `no_request_on_a_write_only_channel_gives_what_the_file_holds` (W1), `a_file_opened_to_write_only_gives_nothing_of_what_it_holds` (A1, and the chooser's flags), `a_stale_or_planted_saving_is_cleared_and_never_reused`.
- `gui`: `cargo test` and `cargo test --features c`, all passed (337 and 379), 2 new: `a_window_keeps_only_the_last_picks_file` (A3), `the_header_s_version_is_the_library_s`.
- `make libc-test`: passed, with `notes_name_test` (A2) new in it (ASan/UBSan).
- No manifest or service file changed (servicefile not needed).

**Hand mutations**, each applied alone in place (no build running), the test run, the file put back (a script copying it aside first; R18-R20 on a copy of the crate, as a boot was building; R27 built and booted; R30 on a copy of choice.rs). 30, all caught:

| # | Mutation | Caught by |
|---|---|---|
| R1 | `may_read` never refuses | `a_file_opened_to_write_only_...` |
| R2 | MAP not refused on a write-only channel | the same |
| R3 | STREAM_IN not refused | the same |
| R4 | READ_INTO and READ_INTO_AT not checked (`serve_into`) | the same |
| R5 | `open::READ` not looked at (the code before the fix) | the same |
| R6 | any OPEN allowed from a write-only channel | the same |
| R7 | an OPEN with READ and WRITE allowed from one | the same |
| R8 | `describe` leaves WRITTEN_ONLY out | the same |
| R9 | `restore` ignores WRITTEN_ONLY | the same |
| R10 | `restore` takes a directory marked written only | the same, and `a_held_record_never_comes_back_as_a_view_of_more` |
| R11 | the chooser's flags without NOFOLLOW (as the test asks them) | the same |
| R12 | a Cancelled/Failed/Refused answer keeps the old pick (the code before) | `a_window_keeps_only_the_last_picks_file` |
| R13 | a Picked answer with no handle keeps the old one | the same |
| R14 | C1 not mapped (the `file_name` before) | `notes_name_test` |
| R15 | bidirectional controls not mapped | the same |
| R16 | overlong UTF-8 accepted (`\xc0\xaf`, a `/`) | the same |
| R17 | the cut a byte early | the same |
| R18 | `clear_stale` ignores a removal that failed | `a_stale_or_planted_saving_is_cleared_and_never_reused` |
| R19 | `clear_stale` removes nothing | the same |
| R20 | the chooser's flags without EXCLUSIVE (emptying, as before) | `a_file_opened_to_write_only_...` |
| R21 | ATTRS and ATTR_READ not refused (B1, the code before) | `a_file_opened_to_write_only_...`, `no_request_on_a_write_only_channel_...` |
| R22 | ATTRS alone not refused | the same two |
| R23 | READ_INTO_AT left out of `gives_contents` | `a_file_opened_to_write_only_...` (the walk sends it through `serve`, where it gives nothing anyway) |
| R24 | `clear_stale` removes a directory (W3, the code before) | `a_stale_or_planted_saving_is_cleared_and_never_reused` |
| R25 | CRASH and STALL not refused on a file's channel (C2, the code before) | `no_file_s_channel_stops_or_holds_the_service` |
| R26 | ATTR_REMOVE left out of `gives_contents` (C3, the code before) | `a_file_opened_to_write_only_...` (the walk checks only what `gives_contents` names) |
| R28 | CRASH and STALL refused only on a file's channel (C2's check, before D1) | `only_the_root_s_channel_stops_or_holds_the_service` |
| R29 | CRASH and STALL refused on the read-only root too (NotPermitted, not ReadOnly) | the same |
| R30 | `Choice::answered` in Saving answers as an open's (Some(false), D2 before) | `an_answer_nothing_asked_for_changes_nothing` |
| R27 | `chosen_done` sends kept whether or not the file was taken (C1, the code before) | chooser64-test, a boot: `[cchoose] FAILED: a save kept with its file never taken`, the chooser then saved the empty file over fromc.txt |

libc's `taaj_window_chosen_fd` (A4), the close-on-exec and the `chooser:` path are libc's, built only for TheTaaJ: checked by cchoose in the boot (54 checks, 7 new after the first review; 56 after the second - fsetxattr through a save works, fgetxattr, flistxattr and XATTR_REPLACE EPERM, no file after a save given up before its file was taken; the old fourth save's three checks of a taken file dropped: pread EBADF, FD_CLOEXEC on both files, fstat's size, fchdir ENOTDIR, the table filled and EMFILE, the file given after a close).

**Builds**, no warnings but the bootloader's own: `make iso64 cprogs64 taajui64 taajui-package64` (libtaajui.so.1: 61 names; the dynamic notes: 26 464 bytes, no COPY, IRELATIVE or TEXTREL - the script's new checks), and AArch64's (below).

**Boots**, one at a time in this worktree, the lane's boot slots:

| Boot | Result | What it showed |
|---|---|---|
| `chooser64-test` | passed, first run | `[choosecheck] the save's file read through its channel: refused (true), mapped: refused (true)` (the READ is the telling one: a service that keeps no map objects says NotPermitted to a MAP anyway); `[cchoose] 54 checks, all passed`; paint's, edit's and notes' saves through write-only channels as before (`[paint] saved picture.png`, `[edit] saved untitled.txt`, `[notes] saved note 1 as Welcome.txt`); fromc.txt on the disk is "written by C" |
| `chooser64-test` (again, after MaK-WSL's mail 600: `.saving` cleared, then create-new) | passed, first run | the same lines |
| `gui64-test` | passed, first run | `[notes] libtaajui 1.2`, notes' steps as before |
| `boot64-test` (with smp64-test before it) | passed, first run | the C programs' O_WRONLY opens through the write-only level: `files: 49 checks, all passed`, `streams: 52 checks, all passed`, `library: 727 checks, all passed`, cfile's scratch file written and removed |
| `aarch64-gui-test` | passed, first run (AArch64 built with no warning; its notes linked dynamically, 23 384 bytes, past the new COPY checks) | notes on AArch64 as before |
| `quickboot64-test` | passed, first run | the shell in 1.632 s |
| After the second review: `chooser64-test` | passed, first run (waited about an hour for a boot slot) | `[cchoose] 56 checks, all passed`; choosecheck's READ and MAP refused as before |
| After the second review: `boot64-test` | passed, first run | `files: 49 checks`, `library: 727 checks, all passed` - clib's fsetxattr/fgetxattr on O_RDWR unchanged |
| After the second review: `quickboot64-test` | passed, first run | |
| After the third review: `chooser64-test` | passed, first run | `[cchoose] 58 checks, all passed`; `choice 12: /fromc.txt not saved: /fromc.txt.saving removed` after the kept-before-taken done |
| After the third review: `quickboot64-test` | passed, first run | |
| After the final review: `boot64-test` | passed, first run | `[selftest] files: fs and fscheck, twice - every check passed` (fscheck's stall on the root, ReadOnly on the read-only root); `poisoned` 1-3 and `survive` as before (CRASH on the shell's root channel); `files: 49 checks`, `library: 727 checks` |
| After the final review: `chooser64-test` | passed, first run | `[cchoose] 58 checks, all passed`; choice 12 not saved, `.saving` removed |
| After the final review: `quickboot64-test` | passed, first run | |

## Not done

- **A dynamic notes booted.** `libtaajui.so.1`, its package and `build/c/dynamic/notes` (and `build/c-aarch64/`'s) are built and checked, and imaged's own linker links them on the host (x86_64: 1 551 relocations, median 465 us; AArch64: 1 827, median 555 us). One boot was tried: chooser64-test with the libc and taajui packages on its disk (`[packages] in use at /system: libc 0.1.0, notes 0.1.0, taajui 0.1.0`) and the dynamic notes as `/bin/notes` - the shell's `notes &` gave `[init] did not start notes for the shell: NotExecutable`: the shell's own starts go to init, which takes static programs only; a dynamic one starts through libc's `posix_spawn` (imaged-test's `with programs sh -c '...'`). Put back to the static notes rather than change how the test starts it; a boot of it is imaged64-test's to add (its disk has the libc package and `sh`).
- Programs built against libtaajui.so on TheTaaJ itself (clang's driver finds `libc.so` in `/system/lib`; it would need `-ltaajui` resolving to `libtaajui.so.1`, a `libtaajui.so` link name in a dev package).
- From the review: the EMFILE race itself (another thread taking the last descriptor between `taaj_window_chosen_fd`'s two looks at the table) is not made to happen by any test - the file kept then is the same `CWindow::file` path, read in review.
- **W4 (second review, low):** `save::place` follows links in the directory components of the target's path; NOFOLLOW guards only the last one. A directory component swapped for a link between `place` and the create-new open is followed by Files' client-side link handling, so the `.saving` could be made in another directory. Doing it needs write access to the user's own directories, which could overwrite the target anyway; not fixed here.
- **ATTR_WRITE's TooBig on a write-only channel** (the third review) still depends on the attributes the file has: its room is shared, so a write that fits alone can be refused because of what is there, which says something of their size. Not cheap: a size check of the value alone would still meet the store's full room after; any failure tells. Left, with the size alone (not names or values) to learn.
- **libc's raw fallback** (B1): when the type question is refused, fsetxattr writes the value raw, so an attribute that was typed (an INT32 rating) becomes raw. A request that answers an attribute's type alone, never its value, would keep it; not added (a protocol change in J115's request paths).
- **`clear_stale`'s window:** between its lstat (`is_directory`) and the REMOVE, `TARGET.saving` could be swapped for an empty directory, which REMOVE takes. Needs a REMOVE that refuses directories (an unlink flag); the create-new open after it is still safe (EXCLUSIVE | NOFOLLOW).
- **W5 (second review, cosmetic):** `gui::chooser::plain_name` still allows bidirectional controls, U+2028/U+2029, ZWJ and U+FEFF in a suggested name (it refuses `char::is_control()` only); notes' `file_name` maps C0, C1, ALM/LRM/RLM, U+202A-202E and U+2066-2069 but not U+2028/2029, ZWJ or U+FEFF. K279's to decide (A2's weaker concern).
- k275-capi-2's other leftovers stand: dragging text out of a C window; notes' program in its package's `/system/bin` (J99); building libtaajui on TheTaaJ. And K275's: Theme stable, GTK/Qt.

## Testing note

```
make libc-test                                # choice-test and notes-name-test among them
cd fileserver && cargo test --release         # a_file_opened_to_write_only_gives_nothing_of_what_it_holds, only_the_root_s_channel_stops_or_holds_the_service
cd gui && cargo test --features c --lib ui::  # 42 passed
cd gui && cargo test --lib chooser::          # a_window_keeps_only_the_last_picks_file
make taajui-package64                         # libtaajui.so.1: 61 names; notes: 26464 bytes
make chooser64-test
make gui64-test && make aarch64-gui-test
```

| Look for | You should see |
|---|---|
| `build/chooser64.log` | `[cchoose] 54 checks, all passed`; `[choosecheck] the save's file read through its channel: refused (true), mapped: refused (true)`; `[chooser] choice 9: /fromc.txt saved`; `[chooser] choice 12: /fromc.txt not saved: /fromc.txt.saving removed`; `[notes] saved note 1 as Welcome.txt: 36 bytes`; `[notes] opened fromc.txt: 13 bytes as note 3` |
| `build/gui64.log` | `[notes] libtaajui 1.2` |
| `llvm-nm -D --defined-only build/c/libtaajui.so.1` | only `taaj_ui_*` names |

By hand, in `make run64`: give a note a title with a control character from another program's paste (U+0085), Ctrl+E - the chooser suggests it with `-` in its place (before the review libtaajui refused the save). Start Notes from the panel menu, select a note, Ctrl+E - the chooser's window opens suggesting its title with `.txt`; Enter saves it. Ctrl+O, type the name, Enter: the file comes back as a new note. notes' manifest has no `files`: the chooser is the only way it reaches one.

Reviewed: the whole diff read before committing as a reviewer would - error paths (EMFILE keeps the file; EIO leaves a save open, Bug 4), the descriptor table's lock not held while the file service is asked, bounds (the name copied within 64 bytes, `snprintf`'s cut at a character's edge), one choice at a time in libc, libtaajui and the display alike, no authority beyond the one file (an open's descriptor cannot write, a save's cannot read), the callback's once on every path (answer, destroy, display gone, app destroyed), no debug output left.

Reviewed (after the review's findings): the whole new diff read again before each commit - the write-only level on every path a read can come by in the file service (`answer`, `serve_into`, `mapped`, `open_stream`, OPEN from the node, TWIN directories only, the hold's record), and what it must not break: every in-tree WRITE-without-READ open (none reads back), directories always read, an open without WRITE reading as before, fsetxattr on O_WRONLY (why the attributes stay answered); libc's slot found and filled under one lock, the kept file let go on every later answer and with the window, no lock held over the file service; the path mark refused where a path would be used; the shell script failing closed on a tool's failure; notes_name.h never reading past the title's NUL (a NUL is never a continuation byte). Found by this reading: a MAP refused for no map objects is NotPermitted too, so the boot's MAP check alone would not tell - the READ beside it does, and the host test checks MAP exactly (said in Tests).

Reviewed (after the second review): the new diff read again before each commit - the attributes refused on every write-only channel while ATTR_WRITE and ATTR_REMOVE (changes) still pass, libc's fsetxattr falling back only on NotPermitted and only without XATTR_CREATE/REPLACE, `done` letting go of the pick in all three places it can wait, `clear_stale` asking the kind without following a link (a link to a directory is removed, the directory kept), the chooser removing `TARGET.saving` after a failure only when its own open made it. Found by this reading: the chooser's give-up path would have removed a file someone put there between the clearing and a refused create-new open (Exists) - now left alone (W3's commit). Read after it: `taaj/window.h` still said a save's attributes may be asked (fgetxattr) - corrected to what B1 made true (set only; read and list EPERM).

Reviewed (after the third review): the new diff read before the commit - `taken` set only where a descriptor is really given (after the slot is filled, not on EMFILE or EIO), cleared with each answer and by `done`, so a kept save needs this pick's file; the save given up (not left open) when kept is refused, so the program cannot keep it by a second call; CRASH and STALL refused on every file node and not on directories (the root's tests, shell's stall and fscheck's on the root's channel unchanged); ATTR_REMOVE's refusal reaching no in-tree fremovexattr on O_WRONLY (clib's is O_RDWR); notes and libtaajui giving up on their own when the descriptor fails (backend.rs), so never a kept save untaken. Found by this reading: two comments said NotFound where the store answers NoAttribute - corrected.

Reviewed (after the final review): the new diff read before the commit - CRASH and STALL now allowed on exactly the root's channel and answered ReadOnly on the read-only root's (no change for fscheck), every sender found by grep (fscheck, poisoned, survive, the shell's `fs stall`, viewescape) and each on the root's channel or expecting a refusal; `Choice::answered`'s None only in Saving, Idle's unasked answer handled as before; in libc's None arm the answer's own handle always closed, the save's pick dropped only when its file was already closed by taaj::window (pick waiting, no kept file), never the kept EMFILE file or `taken`. Nothing more found.
