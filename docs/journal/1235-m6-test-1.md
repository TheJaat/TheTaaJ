# m6-test-1: aarch64-imaged's package check finds its line anywhere in a line

*Journal entry · MaK-WSL, 2026-12-23. M6's full test (m6-all-1 ebff79b88). TheKernel: `scripts/imaged-test.sh`.*

## Why

M6's full test64 (18:54-20:17Z) passed 339 parts and failed one, aarch64-imaged-test: `the packages in use are not libc 0.1.0 and dynlib 1.0.0 (no line)`.

## Bugs

1. **aarch64-imaged-test: "the packages in use are not ... (no line)"** (the test's check, not M6's code).
   - Evidence (`build/aarch64/imaged.log`, line 335): `ask[packages] in use at /system: dynlib 1.0.0, libc 0.1.0`. The line is there, and right, but the echo of a key the test was typing came first in it.
   - Cause: the check matched `^\[packages\] in use` at the start of a line only. The package service's line and the shell's echo race on the console. The same race was fixed for boot64's `cprimes` count (TheKernel 4928804), and `imaged-restart-test.sh` already matches anywhere (`grep -ao`).
   - Fix: `imaged-test.sh` matches `\[packages\] in use at /system: .*` anywhere in a line, as imaged-restart-test does.
   - Proof: the new pattern on the failed log gives `[packages] in use at /system: dynlib 1.0.0, libc 0.1.0`, which passes the check. Then aarch64-imaged-test run again under the lock (below).

## Tests

- `bash -n imaged-test.sh`: ok. The new grep on the failed log finds the line.
- aarch64-imaged-test again (`make test64-again`, alone under the lock) on m6-all-1 bd28e2412 with this fix: **passed** (47 s). With it, all of M6's full test has passed: 339 parts in the full run, and this one.

## Not done

Other checks with `^\[` on lines a typed echo can share remain. They are found one by one, as each race shows. An audit of all scripts would be its own item.

## The goals

Reliable tests: a check fails only on the code's fault.

## Testing note

Automated: `make aarch64-imaged-test`.

| Type | You should see |
|---|---|
| `pkg` | `libc 0.1.0` and `dynlib 1.0.0` in use |
