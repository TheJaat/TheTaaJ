# Tier 1 on both CPUs: the table, and six tests more on AArch64

*Journal entry #NNN · K168 begun, in a branch (`arch-3`) stacked on `crypto-1`. Written on TheJat-WSL/ci, the night of 2026-12-03 (the user asleep, building the planned items while MaK-WSL's night test ran). K168 is not done: what is left, and whose, is in `docs/tier1-tests.md`.*

## Why

Era 28's Tier 1 promises all of `make test64` on x86_64 and AArch64. Nobody had written down which parts ran on which CPU: "about half", the era said. K168 asks for every Tier 1 test on both CPUs, or a written reason why not.

## What it is

- **`docs/tier1-tests.md`** lists every part of `make test64` and where it stands:
  - run on both CPUs inside one part (9);
  - a part for each CPU (29, and four more under other names: the typed boot, UEFI, the boot menu, the e1000);
  - not a CPU's test at all (the host's: the kernel's logic, the timing check, coverage, Miri's big-endian runs);
  - **not yet on AArch64**, each with what it needs and whose it is. The loader's tests are the `boot` lane's (TheBootloader is MaK-WSL's). The PCI controllers' are the `devices` lane's. The fault kernels, the debugger, twenty CPUs, the log across a switch-off, the lossy network, `/mnt` and the two benchmarks are the `arch` lane's.
- **Five more on AArch64**, all in `make test64`:
  - `aarch64-top-test`, `aarch64-trace-test`, `aarch64-profile-test`: the same scripts, now given the CPU (`top-test.sh ARCH ISO DISK LOG`), with the disk on virtio-mmio and two CPUs;
  - `aarch64-lossy-test`: its script took the CPU already;
  - `aarch64-mnt-test`: `/mnt`'s FAT volumes, the whole disk and a partition, on a second disk on virtio over the virt machine's PCIe;
  - `aarch64-log-test`: the system log across a switch-off; peek's crash report in AArch64's words (a data abort, `pc` and `sp`) where the PC's are a page fault, `rip` and `rsp`.

## Bugs

All three tests' checks were the PC's, not the system's:

- **top**: a frame begins with a clear screen. On the PC's console that is a form feed, which the check took out; on AArch64's serial port it is `ESC [2J ESC [H`, which it did not, so `^top:` never matched.
- **trace**: it runs in the background, and on AArch64 its first line came right after the shell's prompt, on the same line.
- **profile**: the busy loop is one instruction on the PC and two on AArch64, so its half of the time was split between two places. The check now adds forever's places together.
- **The new targets first did nothing at all**: `ifeq ($(HAVE_A64),yes)` is read with the Makefile, and they stood above the line that sets `HAVE_A64`. They "passed" by skipping. Moved below it, and seen to boot.

- **Found and fixed: a crash report longer than 1024 bytes was two reports** (K138's). On AArch64 the line "stack at ..." of every crash report was cut in two in the system log, a header between its halves; it never happened on the PC.
  - **The cause:** the kernel's log ring holds at most 1024 bytes of text in a record (`abi::log::TEXT_MAX`), and writes a longer one as several records of the same kind. AArch64's report, with 31 registers, is longer. logd took each REPORT record for a whole report: a second header, and the second half written to the same file name as the first - so **every crash report file on AArch64 held only its second half**. On the PC, a report with a long stack would do the same.
  - **The fix:** logd puts the pieces back together (`syslog::ReportPieces`). The kernel writes them one after another under the ring's lock, with one pid and one time, so any other record ends a report - but an empty ring does not, for the reader may be between two pieces; a quiet while does.
  - `log-test` now checks the line whole, one header, and the file beginning with what the program did, on both CPUs.
- **Found: a second virtio-mmio disk is not driven on AArch64.** With the system disk and a FAT disk both on virtio-mmio, blk drove one, the FAT one, and fs found no TaajFS. On PCIe each virtio disk is driven, and the test uses that. The limit is written down for the `devices` lane.

- **The new AArch64 boots took fewer of the host's CPUs than they used.** A boot takes a "slot" for each CPU it emulates (`boot-slots.sh`), so that boots wait instead of starving each other's timing. `aarch64-boot.sh` takes `SLOTS` (one by default) whatever `-smp` says, and the new two-CPU boots took one. In the whole `make test64` that was load nobody counted: `aarch64-test`'s smp4 boot found a CPU that had not run within its self-test's window, and the profiler's busy program had 69% of the samples instead of about half. They take two now. The profiler's range on emulated AArch64 is 35% to 70%: its idle CPU's timer comes late on a busy host.

## How I checked it

`aarch64-top-test`, `aarch64-trace-test`, `aarch64-profile-test`, `aarch64-lossy-test`, `aarch64-mnt-test` (fsck.fat found both volumes clean), `aarch64-log-test`, and `top64-test`, `trace64-test`, `profile64-test`, `mnt64-test`, `log64-test` with the same scripts: all passed. After logd's change, `boot64-test`, `handles64-test` and `crash64-test` (they wait for logd's reports), and `syslog`'s host tests with one for the pieces. The whole of `make test64` on the first three: passed, but for `crash64-test` once - its `log -s crash` came before logd had written the record, a race of that test's own that this branch does not touch; passed twice alone. On AArch64: forever at 99.8% of a CPU; 2884 events on two CPUs, none lost; forever with 49.9% of the samples, over two places.

## Not done

The rest of `docs/tier1-tests.md`'s last table. `crash64-test`'s race: it could wait for logd's line before typing.

## What I learned

A test that skips looks like a test that passes. Each new target was first seen to boot, not only to end with "passed".

## Testing note

Automated: `make aarch64-top-test aarch64-trace-test aarch64-profile-test`.
