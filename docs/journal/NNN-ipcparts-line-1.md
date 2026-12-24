# ipcparts-line-1: each trace starts on its program's line - ipcparts64's second trace saw nothing

*Journal entry · MaK-WSL, 2026-12-24. On main (1966dc74d, TheKernel 37e4c7d). TheKernel: kernel64/scripts/ipcparts-test.sh.*

## Why

ipcparts64-test failed in round 3's full test, in its rerun, and in each diagnosis run since: "build/ipcparts64.log.x86_64.1: trace saw only 0 round trips to the replying server".

## Bugs

1. **The trace's span ran out before the program it was to trace had started.**
   - **Evidence** (`build/ipcparts64.log.x86_64.1.replying`, r3-diag-3):
     - `trace: 3.99 s on 1 CPUs: 22897 events (0 lost)`, then `trace: round trips by channel_call: 0 seen`.
     - Only after it: `[shell] line: "with programs ipcbench calls replying"`, ipcbench started from the disk, and its 2000 round trips.
   - **Cause:**
     - The test started `trace -s 4 -e 0 -c &` on a line of its own, then typed the program's line a key at a time (qemu-boot.sh's typist). Then ipcbench was read from the disk and started.
     - trace's span is 4 s from its own start. On one emulated CPU with the host busy, the typing and the start took all of it.
     - The first trace had the same flaw with a shorter line, and still caught enough.
     - ipcparts-fix-1 (entry 1254) moved `ipcbench ways` out of the first span. It did not touch this.
   - **Fix:** each trace is started on its program's line, `trace -s 4 -e 0 -c & with programs ipcbench calls ...`. The span begins as the program does; the typing comes before both.
   - **Proof:** Tests.

## Tests

- See the testing notes of the round this is merged with: ipcparts64-test, x86_64 and AArch64, on 1 and 2 CPUs.

## The goals

A test fails for what it tests, not for the speed of the typist.

## Testing note

Automated: `make ipcparts64-test`.
