# K?-cpu2-idle closed: 40 four-CPU AArch64 boots, every CPU ran a spinner (cpu2-idle-close)

*Journal entry #1205 · MaK-WSL/sched, the night of 2026-12-17. Item 4 of the night's list (the user's yes). The closing run that K?-cpu2-idle's row asked for since sched-13 (entry 687): "Closed if the night's `smp4-repeat.sh` (20 boots before, 20 after) shows no CPU without a spinner after."*

## What the item was

On AArch64's 4-CPU boot, the SMP self-test once found a CPU that ran none of its spinning threads in 2 s (`{0, 1, 3}`; entries 283 and 315; and on TheJat-WSL 2026-12-09, `{0, 1, 2}` under load). sched-13 found the way in: an interrupt between the idle loop's last look and its halt could run a `schedule` that collected its own CPU's poke, so the CPU halted claimed. Its fix: the look made with interrupts masked up to the halt, and a `dsb` before AArch64's SGI. What was left was the run after.

## The run

- **The kernel:** `tick-keep-1` (TheKernel f4f91b8, on full-1218), the newest change to the idle path: it keeps an idle CPU's tick through short idles. If anything brought the lost wake-up back, it would be that.
- **The machines:**
  - 20 boots on `-smp 4` with the plain `virt` machine;
  - 20 with `,virtualization=on,gic-version=3`, the machine of the boot that failed on TheJat-WSL (aarch64-test's smp4-el2v3).
  - `kernel/kernel64/scripts/smp4-repeat.sh`, under the test lock, 2026-12-17 ~20:45-21:05 UTC, TCG (AArch64 is emulated here as everywhere).
- **Results:**

| Machine | Boots | `threads ran on all 4 CPUs at once` | A CPU with no spinner | Slow (a spinner on every CPU only after 2 s) | Kernel panics |
|---|---|---|---|---|---|
| plain `virt` | 20 | 20 | 0 | 0 | 0 |
| EL2, GICv3 | 20 | 20 | 0 | 0 | 0 |

Every boot also took CPU 3 offline and back (K256) with none of 8 spinners on it while off, and one on it again after.

## Not done

The "20 boots before" (a kernel from before sched-13) was not run again. sched-13's own journal has the before, and the condition is about the after.

## Bugs

None found: no boot failed.

## Testing note

- `smp4-repeat.sh IMAGE OUT 20` on tick-keep-1's AArch64 image, then the same with `MACHINE=',virtualization=on,gic-version=3'`: both printed `20 boots: 20 passed, 0 with a CPU that ran no spinner (0 CPUs in all), 0 slow, 0 ended otherwise`.
- Counted again from the 40 logs: each has `[selftest] smp: threads ran on all 4 CPUs at once; 40000 hand-offs between two threads, none lost; nothing leaked`, none has `every CPU ran a spinner only after`, and none a panic.
