# Three test scripts that full-1222 outgrew, and suspend64 left known-failing (fix1222-scripts-1)

*Journal entry #1148 · tests only. Written on MaK-WSL/sched, 2026-12-20. On `full-1222-fix-1` (9b13ffda2). TheKernel only: kernel64/scripts/install-test.sh, hang-test.sh and race-test.sh. No code outside the test scripts changed.*

## Why

full-1222's night test (TheJat-WSL, mails 337, 338 and 340) left three parts failing on scripts of MaK-WSL's, none of them on the code they test:

- **install64:** `install: /boot/kernel.elf: no free blocks - disk 1 is not usable as it is`. install copies every file, the 12.3 MB kernel with them, into the target's TaajFS; in the test's 64 MiB target that TaajFS is 30 MiB, and the programs and the kernel have both grown past it. The same growth as the 32 MiB /boot disk, one step later.
- **hang64:** the every-CPU hang (`fault-hang-all`, nmi-watchdog-2) booted 449 times in 3 h 48 min on TheJat-WSL, until stopped by hand. hang-test.sh turned that boot on for any Intel host under KVM; WSL2's Intel host shows no `arch_perfmon`, the guest's `-cpu host,pmu=on` has no counters, the watchdog says `no performance-counter NMI`, nothing reports the hang, and the TCO resets the machine 24 s later, for ever. qemu-boot.sh's 120 s counts only silence, and every reset prints.
- **aarch64-race:** the race itself was clean (`race: done - 3 probes, 20000 rounds each, 0 escapes, 0 odd`), but its start line came after the shell's prompt - `taaj:/> race: 20000 rounds a probe, seed 1` - and race-test.sh looked for it only at the start of a line.

## What changed

- **install-test.sh:** the target disk is 96 MiB (was 64), so its TaajFS is 62 MiB (was 30). The four expected lines say so. 62 is install's own arithmetic (`Layout::of` in user/src/bin/install.rs): (196,608 sectors - the 34 of the backup GPT - 2048 before the ESP - the ESP's 65,536) in whole 8-sector blocks = 128,984 sectors = 62 MiB, as TheJat-WSL worked out (mail 340). The ESP stays 32 MiB at 1 MiB, so the sgdisk check is unchanged.
- **race-test.sh:** the start line may follow the prompt: `^(taaj:[^ ]*> )?race: ...`. The program's first write can beat the echo of the newline that ran it.
- **hang-test.sh:**
  - The every-CPU boot needs `arch_perfmon` in the host's /proc/cpuinfo as well as an Intel host; without it the boot is skipped, with a line that says why.
  - And a bound that holds whatever the cause: each hang boot is watched, and at a third `Hello from TheTaaJ` (a hang, its reset and the boot after are two) QEMU is told to quit through the monitor qemu-boot.sh opens. The checks then say what is missing, in a minute instead of hours.

## Bugs

None in the code: each was a test that the tree outgrew or a host it did not know. The hang64 loop is the one that cost most - a whole night test's slot on TheJat-WSL - and the bound is so that no cause, known or not, can do that again.

## Known failing: suspend64 (the user's decision, 2026-12-20)

suspend64 fails on full-1222 and on mak-1222 alone (TheJat-WSL, mail 339): the machine sleeps and wakes (`powerwatch: suspend: slept 3 s, and back (woke 1)`, init restarts the drivers), but lines after the wake are missing from the log - `[acpi] suspend: awake after N s` and one or another of `[power] suspend: ...` - a different set each run. full-1221's suspend64 passed. The user's decision: **full-1222 merges with suspend64 known-failing**, and MaK-WSL finds the cause next (a line lost between logd and a vconsole being restarted at the wake, or the wake path's own timing; devpower-3/4 run at the wake and are the first suspects).

## Tests

On full-1222-fix-1 (9b13ffda2) with this kernel (9580f86), KVM, each under the test lock:

- `install64-test` passed (216 s): the 96 MiB target, TaajFS 62 MiB.
- `hang64-test` passed (103 s): `Every CPU hung at once: skipped - the host's CPU shows no architectural performance counters (arch_perfmon; WSL2 hides them)` - this host is WSL2 too. The ordinary hang boots had two kernels each (hang64.log: 2), so the bound does not touch them.
- `race64-test` and `aarch64-race-test` passed.

## What is still missing

- The bound itself has not fired in a boot here: the all-CPU boot is skipped on both WSL machines. It is plain shell (a count of a log line, `quit` to the monitor), read twice.
- suspend64's cause (above).
- Whether install should copy /boot into TaajFS at all, when the ESP holds the loader and kernel (TheJat-WSL's question, mail 340) - a design question for K12, not this round.

## The goals

A night test that ends. A test that cannot loop for hours, and checks that grow with the tree instead of failing on its size.

## Testing note

test scripts, KVM:

- `make install64-test`, `make hang64-test`, `make race64-test`, `make aarch64-race-test` - each says `passed`. On a host without `arch_perfmon` (WSL2), hang64 says `Every CPU hung at once: skipped - ...`.
- suspend64 is known-failing (above).
