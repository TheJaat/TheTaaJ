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
