# files-launch-1: Files opens a file through the desk - its program started by the terminal's shell with its own manifest's rights

*Journal entry · TheJat-WSL, 2026-12-29. On main 662eef33e (TheKernel 96ce7222). TheTaaJ: `gui/src/protocol.rs` (`Request::OpenPath`, `open_path_valid`, `PERMIT_OPENS`), `gui/src/limits.rs` (a door's permits, `may_ask_open`), `user/src/window.rs` (`Window::open_path`), `user/src/bin/display.rs` (the OpenPath arm, `OPEN_PATH_BURST`, the door's permits byte kept), `user/src/bin/shell.rs` (`manifest_permits`), `user/src/bin/fileman.rs`, `user/manifests/fileman.manifest`, `servicefile/src/lib.rs` (`opens`), `idl/window.idl` (OpenPath 31, Program's permits bit 2) with `idl/abi.lock`, `protocols/` and `docs/protocols/window.md` written again, `Makefile` (`put-open-files`), `docs/app-guide.md`, `documentation/15-graphics-desktop-and-input.md`. TheKernel `files-launch-1`: `kernel64/scripts/gui-test.sh`. A .manifest change: `cargo test --release` in servicefile/ passes.*

## Why

Gap 7 of the coordinator's list (the user, 2026-12-29: "we have to resolve all known gaps too tonight"): a program Files starts from /bin - `view`, `edit` and the rest - gets no names at all. Files started it itself with `taaj::start` and `Given::default`, so the program had no "windows" and opened nothing: Open in Files did nothing a user could see. The coordinator's fix: Files asks the shell or the desk to launch, by the path the desk uses, so that each program gets exactly its built-in manifest's rights, never Files' own.

## Bugs

1. **Files' Open started programs with no names** (gap 7). `fileman.rs`'s `open()` called `taaj::start::start(program, &[path], Given::default())`: no registry at all.
   - Fix: Files asks the desk. A new window request, `OpenPath` (31), carries the path. The display hands it to the terminal's shell exactly as a desk icon's or menu entry's "open path" (desktop-basics-1: `ask_shell`, `Event::Launch`, `abi::stream::launched_path`). The shell opens it as a Ctrl+clicked path (`open_clicked`, `gui::terminal::open_link`): the program for its kind (`gui::launcher::opener`, the same choice Files made), the path its last argument and never a command line, started with its own built-in manifest (`signed_manifest`).
   - Files starts nothing itself any more: `uses init` is gone from its manifest.
2. **Found by the review: any window could have asked.** The first version allowed OpenPath from any focused window: every client could have had the shell start view, edit, browse, player or video on any path, as often as it liked.
   - Fix: a door permission, as for full screen (k125-lock-1). A manifest line `opens` (alone, once: `servicefile::opens`) becomes PROGRAM's permits bit 2 (`gui::protocol::PERMIT_OPENS`), read by the shell from the system's built-in manifest only (`manifest_permits`; a package, a developer's list or an unsigned program gets 0, as for `fullscreen`). Only fileman's manifest says it.
   - The display takes OpenPath only from a window whose door has it (`Programs::may_ask_open`), only while that window has the focus, and not more than four in any second (OPEN_PATH_BURST). Each refusal is a log line saying why.
   - The door's permits are kept in the display's hold as the PROGRAM byte (0 or 1 before, as an older display kept it; checked by `program_door` when taken back).
3. **Found by the review: two mistakes in the first test steps.** b.txt's two lines and their final newline are three lines to `edit` (`Editor::load` splits on '\n'), and the Down after view's `q` could reach view's window before the display moved the focus back to Files. The check now reads "[0-9]+ lines, 23 bytes", and the step waits for the display's `focus: window` line.

## The path's rule

`open_path_valid` is `abi::stream::launched_path`'s rule, checked again at both ends: absolute, not the root alone, at most LAUNCH_MAX (56) bytes, printable ASCII with no blank, quote or backslash. So the terminal's 64-byte LAUNCH always carries it, and the shell can only take it as a path. A leading '/' can never be the desk's own words ('!', `desktop_asked`), a terminal program ('+') or a program's name (letters, digits and '-'). Files says "cannot be opened from here" for a path outside the rule (a blank in a name, for one). Before this change no program Files started could open a window at all, so nothing is lost.

## Tests

- Host: `gui` 481 (protocol: OpenPath there and back, every path the rule refuses refused by encode and decode, PROGRAM's new bit; limits: a door's `opens` apart from its full screen), `servicefile` 88 + 9 (the `opens` line), `protocols` 54 (the generated OpenPath and Program as gui's).
- `make idl-check`.
- gui-test.sh (x86_64 and AArch64): `put-open-files` puts /0open/a.png (user/icons' picture.png) and /0open/b.txt on the disk. Files from the menu goes into /0open and opens a.png: Files asks the desk, the desk the shell, view shows the picture. `q` ends view; Files opens b.txt in edit. Checked: Files' door says "may ask to open files", the display's "asked to open /0open/a.png: asked of the terminal's shell", the shell's line (the PC's log only), view's picture line, edit's "opened /0open/b.txt", and no OpenPath refused.

## The goals

- Each program Files opens gets exactly its built-in manifest's rights, never Files': yes, the shell starts it as it starts a desk icon's.
- gui-test and aarch64-gui-test open a picture in `view` and a text in `edit` from Files: see the testing note.
- No new authority for other programs: only a manifest that says `opens` (fileman's) may ask, from its focused window, four a second at most.

## Testing note

On TheJat-WSL, 2026-12-29, the final build:
- host: `gui` 481, `servicefile` 88 + 9, `protocols` 54; `make idl-check`;
- gui64-test and aarch64-gui-test passed: Files' door "may ask to open files"; Files opened /0open/a.png - "[shell] the terminal asked to open /0open/a.png: view started", "[view] /0open/a.png: 16x16, shown at 16x16" - and, after `q`, /0open/b.txt - "edit started", "[edit] opened 0open/b.txt: 3 lines, 23 bytes", its window open.
- Two earlier runs failed on the test's own expectations, fixed: the first rate rule (one open each quarter second) refused the test's second open, typed well inside a quarter second of the first - now four in any second; and edit says the path without its leading '/'.

For the full test: gui64-test and aarch64-gui-test (Files' new step), and any boot that restarts the display with program doors held (their permits byte is kept in the hold now; 0 or 1 from before still taken back).

## Fix after stack-batch-2's test

MaK-WSL's full test of stack-batch-2 (gui64-test, aarch64-gui-test; monitors64-test once) found three faults this branch caused or made common. Fixed on batch2-files-fix-1:

1. **The shell opened every film, sound and page in edit.** Files names its program by `gui::launcher::opener` (a film in video, a sound in player, a page in browse), but the shell starts the one `gui::terminal::open_link` picks, whose own `gui::terminal::opener` knew only pictures; this entry's "the same choice Files made" was not so. Its test opened only a picture and a text, which both tables agreed on; gaps-1's /0films/clip.avi step showed it ("edit started" for clip.avi).
   - Fix: `gui::terminal::opener` is `gui::launcher::opener` - one table for Files, the desk's icons, the menu and a Ctrl+clicked path (which now open a .wav, .avi or .html by its kind too; edit-3's `+LINE:COLUMN` still only for edit). Host test `the_terminal_opens_each_kind_with_the_program_files_names` (clip.avi video, a.wav player, index.html browse, a.png view, note.txt and b.txt edit, a directory fileman; both openers and `open_link` agree), and `open_link`'s place dropped for video, player and browse.
2. **The shell panicked at every file opened through the desk** ("RefCell already borrowed", the shell started again, its jobs and variables lost). `attend` holds `jobs` for a turn of its loop; its keys arm reaches `open_clicked`, which borrowed `jobs` again to add the job. The code is older (edit-3, desktop-basics-1); this branch made it Files' every Open.
   - Fix: `open_clicked` puts the started program in `opened`; it is made a job at once if `jobs` is free, else by `take_opened` right after the keys that brought it, on `attend`'s own borrow (and at each turn). Numbered and said as before.
   - In stack-batch-2 the shell part was taken as shell-borrow-1 instead (ca67abbff, `NNN-shell-borrow-1.md`): `attend` notes the marked piece and calls `marked_line` only after the job list's borrow is dropped, so no borrow is held across the open at all. The `opened` list and `take_opened` above are not in the stack; the rest of this fix (the opener, fileman, start.rs) is.
3. **Dragging Files' selected row opened it.** A press on the selected row is the list's Activated, so the drag in monitors64-test (click note.txt, then press on it and drag) opened note.txt; before this branch the program so started showed nothing, so no test saw it.
   - Fix: fileman holds that press (`open_at_release`) and opens at the release only if it never became a drag and the row is still the selected one, of the same entries; a key, the right button, the focus lost, a dialog or the menu, or the list read again forget it.

Also: gaps-1's `Given::own_names`, which nothing sets since Files asks the desk (stack-batch-2's merge took this branch's fileman), removed from `taaj::start`; gaps-1's case is kept - the shell starts a package's program from /system/bin with its package's grants (J99). TheKernel's gui-test.sh checks that the shell started video for clip.avi and edit for b.txt and that the shell never panicked; monitors-test.sh that the drags never opened note.txt.

Reviewed by an independent agent, three rounds (round 1: a stale held press could open a wrong row or index past the end; round 2: the focus given just after a press forgot it; round 3 clean).

Tests, on TheJat-WSL, 2026-12-31: `gui` host tests 486 + the rest pass; user64 and user-aarch64 build with no warning; `make idl-check` not needed (no IDL change). gui64-test passed twice on the final code (and once before the last fileman change): "[shell] the terminal asked to open /0films/clip.avi: video started", no shell panic. aarch64-gui-test passed twice (the same line, Files' video step's counter window). monitors64-test passed twice of three, never "asked the desk to open" note.txt; the failed run passed the drag and stopped at the later hot-plug step, its wait for "1 monitor(s): 1920x1080" missing a line the window manager's print had cut in two on the serial log ("[display] 1 monitor(s):[wm] the screen is 1920x1080") - test-side, not this fix.
