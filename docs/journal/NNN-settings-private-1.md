# settingsd's log leaves out private values (settings-private-1)

*Journal entry #NNN · settings-private-1, written on TheJat-WSL, 2026-12-10, as promised to MaK-WSL (their mailbox 115, the coordinator's 20). For term-18 (MaK-WSL's), whose panes keep their directories as settings.*

## Why

settingsd logs every change it makes: `[settings] name=value`. The log goes to the console, which anyone at the machine reads, and into the boot tests' logs. Most settings are nothing private: a keyboard layout, a time zone. But term-18 keeps each terminal pane's directory as `terminal.directory.N`, and a directory can be private - a home directory's name, a project nobody else should know about.

## What it is

- **`servicefile::settings::PRIVATE_PREFIXES`**: the names whose values are left out of the log. It holds `terminal.directory.` for now. It sits beside `valid_name` and `valid_value`, with a doc comment saying why.
- **`servicefile::settings::log_line(name, value)`**: the line settingsd logs.
  - A name under a private prefix: `[settings] NAME=(N bytes, private)`.
  - Any other name: `[settings] NAME=VALUE`, as before.
- **settingsd's SET arm** prints `log_line`. Nothing else changed: the value is kept in /etc/settings, listed, and told to watchers as before - only the log leaves it out.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the rule lives | In `servicefile::settings`, beside `valid_value`, as a function settingsd calls | In settingsd itself: it is a `no_std` program with no host tests; the crate has them, and a coverage floor of 100 |
| What is logged for a private value | Its length | Nothing at all: a line that a setting changed, and how big it is, still helps whoever reads a boot test's log. The value itself: the point |
| Which names | A list of prefixes, one so far | A mark on each setting kept on the disk: a format change for one name; and a name is private whoever sets it |
| Listing and watching | Unchanged | Hiding private values from `LIST` too: whoever holds the settings channel is given it to read them (manifests, K105); the log is read by anyone at the console |

## Bugs

None found: the change is a few lines and its test.

## How I checked it

- **`cargo test` in `servicefile/`: 12 tests** (1 new, `private_settings_are_logged_without_their_values`):
  - `terminal.directory.0` and `terminal.directory.12` give their length and "private", the empty value as 0 bytes;
  - `keyboard.layout`, `terminal.font`, `terminal.directory` itself (no dot after it), and `terminal.directoryx.1` are logged as before.
- **`python3 tools/coverage.py servicefile`**: 100.0% (floor 100).
- **boot64-test and aarch64-test** (touched-parts: always): see the testing note. No boot test sets a private setting on main: term-18, which does, is MaK-WSL's and not merged.

## Not done

- **Other private settings**: none known yet. A name added to `PRIVATE_PREFIXES` is all one needs.

## Testing note

- `cd servicefile && cargo test`.
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: boot64-test passed; aarch64-test "all passed".
- On TheTaaJ, after term-18: changing a pane's directory logs `[settings] terminal.directory.N=(N bytes, private)`.
