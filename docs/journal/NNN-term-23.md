# A program may say where it is (term-23, OSC 7)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `term-22`. Boot tests: for the night.*

## Why

From term-17's "Not done": OSC 7, the working directory. The coordinator's condition: it only records the directory, validated as term-18's are.

TheTaaJ's own shell tells its terminal its directory (term-18, `display::DIRECTORY`). Other programs say it the common way, with OSC 7 (`file://HOST/PATH`): a ported `bash` or `fish` with its usual prompt, or a program that keeps a pane's directory itself. The terminal ignored it.

## What it is

- **`console::local_directory`:** an OSC 7 address as this machine's path.
  - Only `file://` with no host or `localhost`. Another machine's path means nothing here.
  - The path is %-decoded. A bad escape, a NUL, a path that is not absolute, or one longer than 240 bytes gives nothing.
- **`Grid::take_directory`:** the path said since the last call, for the terminal. A crashed program's is dropped at `adopt`, as its title is.
- **`term`:**
  - It checks the path with `abi::stream::directory_of`, as for the shell's (absolute, UTF-8, no control character, at most 240 bytes).
  - It records the path as the pane's directory, the one kept for the next start's layout (term-18).
  - It logs only the path's length, never the path: a directory may be private. One it refuses is logged as refused, with no path.
- **Nothing else changes:** nothing is opened, and nothing is sent anywhere.
- **`LAYOUT` 0x5447_0007.**
- `docs/terminal.md`'s OSC row says it.

## Bugs

None. This item was left not done by term-17.

## How I checked it

- `cargo test` in `console/`: 47 (1 ignored). New: `a_program_s_directory_is_taken_only_as_this_machine_s_path`:
  - `file:///home/a%20b` gives `/home/a b`, taken once;
  - `file://localhost/etc` with ST;
  - nothing from another host, from no `file://`, from no path, from a cut or bad escape, from `%00`, or from one too long;
  - `%0A` decodes, for the terminal's check to refuse.
- `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night** (`gui-test`'s third boot): `cat osc7`, a file saying `file:///docs` and then another machine's directory. The keys wait for the terminal's log line (`see:` reads the log, not the screen).
  - The log must say `program said its directory (5 bytes)`.
  - It must not say a directory was refused: another host's never reaches the check.
- Boot tests: for the night (`gui-test`).

## Not done

- OSC 8: the next branch.

## For the coordinator

- Merge after `term-22`. TheKernel: `term-23` (gui-test), on term-20's kernel.
- `LAYOUT` goes to 7: term-19 to term-23 in one night cost one blank kept screen.

## Testing note

- `cargo test` in `console/`: 47 (1 ignored). New: `a_program_s_directory_is_taken_only_as_this_machine_s_path`:
  - `file:///home/a%20b` gives `/home/a b`, taken once;
  - `file://localhost/etc` with ST;
  - nothing from another host, from no `file://`, from no path, from a cut or bad escape, from `%00`, or from one too long;
  - `%0A` decodes, for the terminal's check to refuse.
- `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night** (`gui-test`'s third boot): `cat osc7`, a file saying `file:///docs` and then another machine's directory. The keys wait for the terminal's log line (`see:` reads the log, not the screen).
  - The log must say `program said its directory (5 bytes)`.
  - It must not say a directory was refused: another host's never reaches the check.
- Boot tests: for the night (`gui-test`).
