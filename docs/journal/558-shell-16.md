# A new tab or pane starts where its shell was (shell-16)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `term-17` (by merge, never rebased). It changes the shell, the taaj library (`taaj::start_directory`), gui-test (TheKernel) and `docs/terminal.md`. Searched first: no branch had it. The shell began with `directory: String::new()` (the root) whatever it was given.*

## Why

`cd ~/project`, then Ctrl+Shift+T or Ctrl+Shift+D, gave a shell at `/`, and the first thing to type was the `cd` again. Every terminal on other systems opens there.

## What it is

- **Every program is already told the directory it was started in** (abi::startup::DIRECTORY, one message, from the shell's `start` through init). Programs read it through `taaj::file_service`. The shell keeps its own directory, and never read the message.
- **`taaj::start_directory()`** reads it: None if none was given or it is not text. The message comes once, so a program calls this or `file_service`, not both. The shell calls only this.
- **At its start the shell takes that directory** before `.shrc`, so a `.shrc` may still `cd` elsewhere. If it is not a directory any more (removed meanwhile, or never one), the shell stays at the root and says so: `[shell] started in /x: not a directory - in / instead`. A shell given a directory logs `[shell] started in /bin`; the first shell is given none, and says nothing.
- **This covers** a new pane's shell (`open_pane`, given by the shell with the keys), an extra terminal's, and `shell` typed. A layout put back after a restart (term-15) asks the first shell, so it starts at `/`.
- **`.shrc` is read as `/.shrc`**, wherever the shell starts. It was read relative to the directory, which was always the root until now. The history file was already the root's (`Files` with no directory).

## Bugs

None found.

## How I checked it

- `shell` builds for x86_64 and AArch64 (the taaj library with it). The parts are the existing `path::resolve` and `chdir`; nothing new is pure enough to host-test apart from them.
- Boot check added to `gui-test.sh` (TheKernel), in the tabs steps: tab two's shell runs `cd /bin`, then Ctrl+Shift+D splits it. The new pane's shell must log `[shell] started in /bin`. The steps after it run programs by name, which the directory does not change.
- **Boot tests: for the night:** `gui64-test` (the tab steps are in its first boot; `aarch64-gui-test` too, if it runs them).

## Not done

- A kept layout's shells in their own directories: the layout keeps shapes, not directories (term-15).
- The terminal's own idea of the directory (OSC 7): not needed for this, as the shell that opens the pane knows it.

## For the coordinator

- Merge after `term-17`. TheKernel's commit (gui-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `shell` builds for x86_64 and AArch64 (the taaj library with it). The parts are the existing `path::resolve` and `chdir`; nothing new is pure enough to host-test apart from them.
- Boot check added to `gui-test.sh` (TheKernel), in the tabs steps: tab two's shell runs `cd /bin`, then Ctrl+Shift+D splits it. The new pane's shell must log `[shell] started in /bin`. The steps after it run programs by name, which the directory does not change.
- **Boot tests: for the night:** `gui64-test` (the tab steps are in its first boot; `aarch64-gui-test` too, if it runs them).
