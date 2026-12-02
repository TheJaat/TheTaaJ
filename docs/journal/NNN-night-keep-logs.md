# K?-night-keep-logs: a failed try's logs kept before the retry

*Journal entry #NNN · MaK-WSL/sched, 2026-12-02. The first of the evening's branches (the user's list of 2026-12-02: every open item of MaK-WSL's lanes, grouped into branches, developed first and then night-tested and merged). Stacked on `k9-ahci-ncq`, which added this item.*

## Why

On 2026-12-02 K9's first night test saw `aarch64-libmake-test` fail once ("make install did not exit with code 0") and pass on the retry (entry NNN, K9). Nothing was left to find out why:
- the retry (`make test64-again`) wrote its log, `build/aarch64/libmake.log`, over the failed one;
- the night's own log has only the part's `FAIL` line.

A part that fails once in a night is exactly the one whose log is wanted (rule 17: every test day is learned from). Here it was lost, so the cause of that failure is unknown and will cost another failure to find.

## What changed

`tools/night-test.py`, `test_retrying`:
- **When a part fails:** before the retry runs, every log the build wrote since the test began is copied to `NAME-first/` beside the night's log (`~/.cache/taaj-night/logs/STAMP/BRANCH-N-first/`). It keeps the paths under `build/`, so `aarch64/libmake.log` stays `aarch64/libmake.log`.
- **What counts as a log:**
  - A file whose name has `.log` in it, written since the test started.
  - Disk images named like logs (`NAME.log.disk`, `.img`, `.iso`, `.ppm`, `.qcow2`, `.elf`, `.bin`) are not kept: some are hundreds of MB, and `build/` is 7.3 GB here.
  - Neither is a file over 16 MiB.
- **What the night's log says:** `night-test: the first try's logs kept: N files in DIR`.

## How I checked it

- **`keep_first_logs` on a made-up `build/`:** it kept `aarch64/libmake.log` and `ahci64.log.pc.text`, both written after the start. It left out:
  - a log older than the start;
  - `ahci64.log.disk`;
  - a `.txt`;
  - a 16 MiB + 1 byte log.
- **This branch's night test:** `make test64` with main merged in, passed before the merge (`night-test.py --merge` merges only a branch whose whole test passed, on exactly what is merged).

## Bugs

None found.

## Testing note

When a night test retries a part, `~/.cache/taaj-night/logs/STAMP/BRANCH-N-first/` holds what the first try wrote. Look there first for a part that "failed once: flaky?".
