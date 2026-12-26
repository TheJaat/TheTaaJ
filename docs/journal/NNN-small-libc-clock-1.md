# _POSIX_VDISABLE, ftime, and a PIT rate only from windows that agree (small-libc-clock-1)

*Journal entry · TheJat-WSL, 2026-12-25. On origin/main 831046758 (kernel e5ffca9). Two small jobs from MaK-WSL's mail: 563 (`_POSIX_VDISABLE` missing) and 561 (smp64-test with `TAAJ_CPU=host` failed once at host load 16: "the PIT measured the TSC +1673 ppm (over 1000)", windows kept 3+3, spread 9640 ppm). TheTaaJ: `libc/include/unistd.h`, `libc/include/sys/timeb.h` (new), `libc/c/time.c`, `libc/c/time_test.c`, `libc/programs/clib.c`. TheKernel: `kernel64/src/tscrate.rs`, `kernel64/src/arch/x86_64/apic.rs`, `kernel64/src/arch/x86_64/platform.rs`, `kernel64/src/main.rs`, `kernel64/scripts/check-boot.sh`.*

## Before starting (no rework)

- No item row names `_POSIX_VDISABLE`, `sys/timeb.h` or `ftime`; no branch either. `pathconf(_PC_VDISABLE)` already answered 0 (`libc/src/system.rs`, J40).
- The TSC calibration: tsc-1 (merged), tsc-2 and tsc-3 (their branches show commits not in main, but the code is in main: kvmclock's rate, `keep_clean`, the spread in the log - entry 617), night-c2 ("none clean"), j95-flaky-2 (5000 ppm with fewer than 3 kept) and m1-fixes-1, all in `check-boot.sh`'s comments. Nothing unmerged builds on the window selection.
- MaK's claim K45/K253 covers termios.c and the line discipline: neither is touched.

## What changed

### `_POSIX_VDISABLE`

**`'\0'`**, Linux's and glibc's value, which ports compile against, and what `pathconf(_PC_VDISABLE)` already gave. What TheTaaJ's terminal does with a c_cc entry of that value: nothing. Nothing reads c_cc at all. termios.c keeps it for tcgetattr and sends only ICANON, ECHO and ISIG to the terminal (`abi::display::MODE`). The line discipline (`input/src/discipline.rs`) has fixed keys: Ctrl+C, Ctrl+D, Backspace/DEL, Ctrl+U. Making it honour `_POSIX_VDISABLE` would mean sending c_cc to the terminal: a new field in the MODE message, termios.c's tcsetattr, term and the serial driver. That is all MaK's K45/K253 claim, and not small, so it is not done here. unistd.h says so beside the constant.

### `sys/timeb.h`

`struct timeb` (glibc's layout) and `ftime` in `time.c`, over `clock_gettime(CLOCK_REALTIME)`. The milliseconds are cut, not rounded, so `time` is never ahead of `time()`. `timezone` and `dstflag` are 0, as glibc's.

### The PIT's windows: a rate only from two that agree

The failure: with a stated rate (kvmclock under `TAAJ_CPU=host`) the kernel believes the stated rate, and the PIT's measurement is only logged beside it. So no wrong rate was used: the check failed because the measurement was disturbed. The windows passed `Window::clean` (their start, end and longest gaps all small), yet 3 short and 3 long were 9640 ppm apart. The host had stopped the vCPU a little in every one, each time by a different amount. `from_windows` took the shortest of each length; the long one's delay exceeded the short one's by about 33 us of the 20 ms between them, which is +1650 ppm.

The fix is in the kernel. `tscrate::from_agreeing` looks, in each length, for the lowest window that another window of its length agrees with: within `AGREE_PPM` = 250 ppm of the difference between the lengths, about 5 us. A delay only lengthens a window, by a different amount each time, so two windows that agree were most likely both left alone. A lone low window is passed over for the pair above it. `apic::calibrate` keeps measuring, past the old 8 tries and up to 16 pairs, until two clean windows of each length agree. If none ever do, it falls back to the shortest of each, as before. The boot log adds `, agreeing to N ppm` (the two gaps added, at most 500) or `, none agreeing`.

check-boot.sh changes to match:
- With agreeing windows, the bound stays 1000 ppm, even when only 2 windows of a length were kept: two that agree are the confirmation j95-flaky-2's 5000 was missing.
- With `none agreeing`, the bound is 3000, or 5000 with fewer than 3 kept. Both are under a rate 0.5% off.
- A line that says neither fails.

## Bugs

1. **The PIT's cross-check took the shortest window of each length even when the windows disagreed widely.**
   - Evidence: MaK-WSL's mail 561. In smp64-test, `TAAJ_CPU=host`, host load 16: "+1673 ppm (over 1000)", 3+3 kept, spread 9640 ppm.
   - Cause: `Window::clean` sees a stop only at the edges and in the longest gap between looks (16 usual looks). Under load the host stops the vCPU for less than that in every window, and the shortest of each length then carries different delays.
   - Fix: `from_agreeing` and the loop in `calibrate`, as above.
   - Proof:
     - The host test `a_rate_is_taken_only_from_windows_another_agrees_with` rebuilds the failing case: with the shortest alone the rate is over +1500 ppm, and `from_agreeing` gives None. With more windows it finds the agreeing pairs and lands within 60 ppm.
     - It also checks that the lone low window and the higher agreeing pair are passed over, and the 5 us/6 us edge.
     - Boots under a host load of 22-24: below.

## Tests

- libc, host: time.c's test (`libc-test`'s time step, run by hand with the Makefile's commands) checks `ftime` against the host's `clock_gettime` 1000 times. Result: `time: 2841848 checks ... all the same as the host's`.
- clib (TheTaaJ): two checks. `ftime` against `time()`; `_POSIX_VDISABLE == 0 == pathconf("/", _PC_VDISABLE)`.
- Hand mutants of ftime, each alone, then restored: millitm rounded; millitm from microseconds; timezone 1; dstflag unset; seconds + 1; CLOCK_MONOTONIC; returns -1. All 7 caught.
- Kernel, host: `cargo test --lib --target x86_64-unknown-linux-gnu`: 769 passed, 3 ignored.
- Hand mutants of `from_agreeing`/`agreeing`, each alone, then restored. All 9 caught, the first after a test was added for it:
  - the highest agreeing window taken;
  - the first window that agrees taken, not the lowest;
  - a window agreeing with itself;
  - equal windows not agreeing;
  - tolerance doubled (twice: in `from_agreeing` and in `agreeing`);
  - the rate from the shortest windows;
  - only the short gap counted;
  - the long length not confirmed.
- check-boot.sh, on smp64-2.log with its rate line rewritten:
  - agreeing: +12 passes; +4975, -5000 (9+2 kept) and +1500 fail;
  - none agreeing: +1673 passes and +3500 fails (3+3); +4000 passes (3+1, 5000);
  - no agreement words, or "agreeing to 600": fail.
- The 0.5% mutant, booted: kvmclock's rate x 1.005 in `calibrate`. smp64-test with `TAAJ_CPU=host` FAILED, as it must: "-5080 ppm ... (over 1000)", agreeing to 95 ppm.
- Boots (each the whole smp64-test: 20, 2, 1 CPUs):

  | # | Target | Host load | Result | The PIT against kvmclock's rate (20, 2, 1 CPUs): ppm; kept; agreeing to |
  |---|---|---|---|---|
  | 1 | smp64-test `TAAJ_CPU=host` | 23.6 | pass | +324, 4+3 of 4+4, 219; -62, 3+3 of 3+3, 133; +378, 4+4 of 4+4, 88 |
  | 2 | smp64-test `TAAJ_CPU=host` | 24.4 | pass | +209, 3+3, 379; -7, **9+2 of 10+10**, 187; +401, 4+3 of 4+4, 356 |
  | 3 | smp64-test `TAAJ_CPU=host` | 22.0 | pass | +35, 3+3, 181; -142, 3+3, 139; +59, 3+3, 213 |
  | 4 | smp64-test `TAAJ_CPU=host` (check-boot as committed) | 12.7 | pass | +213, 3+3, 337; +85, 4+3 of 4+4, 168; +447, 4+3 of 4+4, 45 |
  | 5 | smp64-test `TAAJ_CPU=host` | 21.7 | pass | -270, 3+3 of 4+4, 313; +81, 3+3, 95; -50, 3+3, 214 |
  | 6 | quickboot64-test | 20.0 | pass | the PIT not read (selftest=quick), 2.548 s to the shell |
  | 7 | boot64-test | 20.0 | **fail** | +90, 3+3, 55. The failure has nothing to do with the clock: "running programs left processes, threads or channels behind". The last ps had 2 channels fewer (184 against 186), the restarted fs 2 handles more and blk 4 fewer. clib: `library: 724 checks, all passed` |
  | 8 | boot64-test | 14.5 | pass | +93, **7+2 of 8+8**, 69 |

  In every boot, two clean windows of each length agreed within 8+8 pairs except one (10+10). Every rate was within 450 ppm, and none fell back to "none agreeing". Two boots kept only 2 long windows (9+2, 7+2): they passed at 1000 where the old check allowed 5000. Boot 7's leak check is boot64-test's own, after the services' restart. It is not in this branch's code (clock, ftime, two clib checks), and the same tree passed boot 8.

## Testing note

1. `make smp64-test TAAJ_CPU=host`, best on a loaded host. Each `[irq] APIC timer` line ends `, agreeing to N ppm` (N at most 500), and the PIT is within 1000 ppm of kvmclock's rate. A boot that took more than 8+8 windows still agreed in the end.
