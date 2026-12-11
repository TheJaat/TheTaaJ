# term-18's boot check sees a directory as private (term-18-private)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `term-18`, with `settings-private-1` (TheJat-WSL's, c52870ab) merged in. Merge it after both. Boot tests: for the night.*

## Why

`term-18` keeps each pane's directory in the settings as `terminal.directory.N`, and its `gui-test` check read settingsd's log line `[settings] terminal.directory.1=/bin`. Directories can be home paths, so the coordinator asked that they be logged only as private (mailbox 115). TheJat-WSL said yes and built `settings-private-1`, which makes settingsd log `[settings] NAME=(N bytes, private)` for names under `terminal.directory.`. With it merged, term-18's check would fail; this branch changes the check.

## What it is

- **`gui-test.sh`** (TheKernel):
  - the check is now `[settings] terminal.directory.1=(4 bytes, private)` ("/bin" is 4 bytes);
  - a new check fails the test if any `[settings] terminal.directory.N=/...` line is logged with its path.
- **TheTaaJ:** `term-18` with `settings-private-1` merged in (clean), the kernel at `term-18-private`.

## Bugs

None.

## How I checked it

- `bash -n gui-test.sh`.
- The pattern was read against `servicefile::settings::log_line`'s format on `settings-private-1`: `[settings] {name}=({len} bytes, private)`.
- The merge of `settings-private-1` into `term-18` was clean.
- Boot tests: for the night (`gui-test`).

## Not done

Nothing.

## For the coordinator

- Merge after `term-18` and `settings-private-1`. It contains both, so merging it alone brings them.

## Testing note

- `bash -n gui-test.sh`.
- The pattern was read against `servicefile::settings::log_line`'s format on `settings-private-1`: `[settings] {name}=({len} bytes, private)`.
- The merge of `settings-private-1` into `term-18` was clean.
- Boot tests: for the night (`gui-test`).
