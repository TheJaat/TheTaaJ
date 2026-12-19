# imaged-test fails when clib fails, not only when the two libcs differ (imaged-test-2)

*Journal entry #997 · MaK-WSL/sched, 2026-12-18 (TheJat-WSL's mail 290). On `full-1219-fix-1` (TheKernel 0c2b8b6). TheKernel: kernel64/scripts/imaged-test.sh (MaK-WSL's).*

## Why

TheJat-WSL found it, reading an early ppoll-1 round: clib and dclib (libc's own checks, linked with libc.a and with libc.so) both said "library: 1 of 524 checks failed", and imaged64-test said "passed". The test only compared the two summaries and the lists of failed checks. Failing the same check in both libcs passed. full-1219's aarch64-imaged failure was caught only because the two happened to differ.

## What changed (TheKernel)

- `imaged-test.sh`: after "clib did not finish its checks", each summary must also read `library: N checks, all passed`. The message names which one did not, with what it said.
- The comparisons after it are kept: they still catch a libc.so that ran a different number of checks.

## Bugs

1. **The test could not fail on a libc bug that both libcs have.**
   - *Evidence:* TheJat-WSL's round on an early ppoll-1 (mail 290): both "1 of 524 checks failed", test passed.
   - *Cause:* `STATIC`/`DYNAMIC` match any `library: <digit>` line, the failure line included, and only equality was checked.
   - *Fix:* both must match `^library: [0-9]+ checks, all passed$`. The log has had its `\r` removed (line 239), so the anchor holds.
   - *Proof:* the pattern accepts "library: 524 checks, all passed" and refuses "library: 1 of 524 checks failed" (checked by hand); `sh -n` is clean. The boot is in the testing note.

## The goals

- **Tests that can fail:** a check that passes on a broken library proves nothing.

## Testing note

Tonight, with the batch: `imaged64-test`, `aarch64-imaged-test` (both should pass with 524 checks, all passed). Results are added here before a merge.
