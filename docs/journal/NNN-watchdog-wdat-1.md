# The watchdog the firmware describes (watchdog-wdat-1: K223)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `service-kill-1`. Milestone 2 part A.*

## Why

Entry 735 gave the kernel a hardware watchdog on one chipset, the ICH9 of 2007, which is also QEMU's `q35`. Every AMD PC and every newer Intel one had none: a kernel hung on all its CPUs stayed so until somebody held the power button.

## What it is

ACPI's WDAT table describes a watchdog as instructions: for each action (feed, set the count, run, stop, "did you reset the machine?") a register, a shift, a mask and a value. `kernel64::wdat` reads it and carries it out.

- **First the firmware's, then the TCO** as before, where there is no WDAT or it is refused or does not start.
- **Used whole or not at all.** A wrong table resets a healthy machine, or writes into memory. Refused, with the reason in the log: cut short; switched off by the firmware; no period; an action missing that is needed; an instruction that cannot be a watchdog's; a register in the machine's memory, not aligned, past the last port, or in the real-time clock's ports (Linux leaves those alone too: they are shared with the clock).
- **Asked afterwards.** When it says it does not run, or would not reset the machine, it is stopped and the TCO tried.
- **How long it really lasts is said**: the count is clamped to what the watchdog can.
- **Sleep (S3).** Nobody feeds it there, and one that counts on would reset a sleeping PC. It is held before the sleep and armed again after the wake, once the chipset's registers are placed again. The same now for the TCO.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| AMD | the table | a driver for AMD's own registers (SP5100): right for a PC with no WDAT, to be seen on a real one |
| Which first | the firmware's: it knows its board, and Windows uses it, so it is tried on every PC sold | the TCO first: two drivers for one timer |

## Bugs

1. **The sleep's first test could not fail.** It slept 33 s beside a watchdog of 24 s and was not reset: passed. So did a kernel made for it, without the line that holds the watchdog. QEMU's TCO stands still in S3 by itself, which a PC's need not. The register is read now, through QEMU's monitor; that kernel fails.
2. **`hang64-test`'s later runs could pass on an earlier one's log**: the three shared a disk, and `log -s crash` showed all the hangs on it. A disk for each, and exactly one hang in it.

## Results (2026-12-14)

| | |
|---|---|
| `hang64-test`, three hangs | found after 10.5 s, reset by the hardware, the record read by the next boot: by the TCO, by the WDAT, and by the TCO again beside a WDAT that points into memory |
| `suspend64-test`, TCO1_CNT before, in and after the sleep | 0x0000, 0x0800, 0x0000: runs, held, runs |
| the same without the line that holds it | 0x0000 three times: FAIL, as it should |
| `crash64-test`, `sysrq64-test`, the host's 631 | passed |

## Not done

- **ARM's generic watchdog** (GTDT): QEMU's `virt` has none, so it could not be tried. For a real board.
- **A real PC's table**: on `docs/milestones/real-pc-list.md`.

## Testing note

- Automated: `cargo test wdat` in `kernel/kernel64` (12); `make hang64-test` (three times a hung CPU: the TCO, a WDAT, a WDAT that points into memory); `make suspend64-test` (its fourth boot reads the watchdog's control register before, in and after a sleep).
- By hand: on a real PC, the log's `[watchdog]` line says which one is used, or why not.
