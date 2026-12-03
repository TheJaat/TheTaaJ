# The night test's lessons of 2026-12-03: a part's mark after the prompt, and the menu test's slot

*Journal entry #309 · MaK-WSL/sched, 2026-12-03. Rule 17 (learn from every test day): two test faults that failed parts of the night test of 2026-12-02, fixed where they are. Neither was in the system under test.*

## Why

The night test of 2026-12-02 tested 31 runs. 13 of them failed somewhere, most passing on the retry. Two of those failures were the tests' own, and both would come back on any night:

- **`aarch64-pci-test`** (`sched-4`'s try 13): `nvme: the disk's size is wrong`.
  - The disk's size was right: `disk: 24576 sectors of 512 bytes (12288 KiB)` was in the log.
  - But its part's mark was written on the prompt's line, `taaj:/> == info ==`. The test finds a part only from a line that is exactly `== info ==`, so it found nothing.
- **`aarch64-menu-test`** (`boot-2`'s run, under load): boot 2 did not finish in its 120 s.
  - The 120 s were counted from the start of QEMU's slot wait, not from the boot.

## What changed

- **A part's mark after the prompt, in all 14 scripts that cut a boot's log into parts** (`aarch64-pci-test.sh`, `basics-test.sh`, `ahci-test.sh`, `bigmem-test.sh`, `ab-test.sh`, `install-test.sh`, `nvme-test.sh`, `libc-make-test.sh`, `thread-test.sh`, `ground-test.sh`, `pipe-test.sh`, `usb-test.sh`, `stick-test.sh`, `make-test.sh`):
  - A mark now also counts at the end of a line after `> ` (the prompt).
  - The end of a part is found the same way.
  - The shell's own echo of the command (`[shell] line: "echo == info =="`) ends in a quote, so it is still no mark.
  - The 14 had one copied line. Each fix was made once, in one script, while the others kept the fault: a new test copies its model's fixes, or a shared helper does it once.
- **`aarch64-menu-test.sh`:** waits for QEMU's monitor socket before counting its 120 s, as `uefi-menu-test.sh` does.

## How I checked it

- The new awk line on a sample: `taaj:/> == info ==`, a line, the shell's echo of the next mark, then `taaj:/> == check ==`. The part came out as the line and the echo, and ended at the next mark.
- `sh -n` on every script.
- Four of the tests whose scripts changed, run whole: `aarch64-pci-test`, `aarch64-menu-test`, `aarch64-basics-test` and `bigmem64-test` passed. The rest in the night test.
- The night test of this branch on main: `night-test.py --merge`.

## Bugs

**1. `aarch64-pci-test` (and 13 others) missed a part whose mark followed the prompt.**
- **Evidence:** `build/aarch64/pci.log.nvme` of `sched-4`'s try 13, line 219: `taaj:/> == info ==`. The size line was there, at line 224.
- **Cause:** `part()` began a part only at a line equal to the mark. The shell writes its prompt as the next command runs, so the echo's text can land after it, on the same line.
- **Fix:** a mark may follow `> ` on its line, in all 14 copies.
- **Proof:** the sample above; the tests pass.

**2. `aarch64-menu-test` counted its slot wait in its 120 s.**
- **Evidence:** `boot-2`'s night test: boot 2's QEMU waited for a slot while other parts ran, and the boot did not finish in time. It passed on the retry.
- **Cause:** the deadline started when QEMU was launched, not when it was running.
- **Fix:** wait for the monitor socket (QEMU is up) before the 120 s.
- **Proof:** `aarch64-menu-test` passes.

## What is still missing

Nothing for these two. The night's other failures were host stalls (`CPU 0 had no tick for 2500 ms`) and the machine-wide stall of K?-blk-stall, which is its own item.

## Testing note

`FAIL: <machine>: <why>` from a part not found, with the line in the log: since this entry, a part's mark is found after the prompt too (`taaj:/> == info ==`).
