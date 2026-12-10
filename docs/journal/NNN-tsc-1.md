# The clock's rate: stated where the platform states it, measured well where it does not (tsc-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10. From `main`; stands alone. The bug was found by TheJat-WSL's soak-1 (their message 13, `docs/journal/NNN-soak-1.md` on `soak-1`).*

## Why

TheTaaJ's x86_64 clock counts TSC cycles at a rate learnt at boot (`apic::calibrate`): one 10 ms window of the PIT. soak-1 showed that under KVM this rate is always too high. It was at least 270 ppm high, 1416 ppm in the median and 10.8% at worst, across 358 boots. The guest's clock fell behind the host's by exactly that: 6.8 s an hour in their trial.

## What changed

- **`kernel64::tscrate`** (new, in the kernel library, host-tested) decodes and computes the rate. Its sources are, in order:
  1. **A hypervisor that states it**: leaf 0x4000_0010 (VMware; KVM/QEMU with `+invtsc` or `tsc-frequency=`). This already existed as `stated_frequencies`.
  2. **CPUID leaf 0x15** (Intel, Skylake on): the TSC as a ratio of the crystal, or leaf 0x16's base frequency where no crystal is stated, as Linux's `native_calibrate_tsc` reads it (`cpuid_15`). The APIC timer is then measured against the TSC (`bus_from_windows`). Both run on the host's clocks, so a delay changes both alike.
  3. **The PIT, measured well** (`from_windows`):
     - three windows of 5 ms and three of 25 ms, taken in turn;
     - of each length, the shortest by the TSC, because a delay only ever makes a window longer;
     - the rate from the difference between the two lengths, which cancels what every window loses the same way (the port accesses that start the count and read its end, each an exit to the hypervisor);
     - each window's length taken from the count actually programmed, plus mode 0's extra clock, not from the microseconds asked for (`pit::start` returns it).
     This costs 90 ms of boot; the old single window cost 10 ms.
- **The boot log** names the source, and the PIT's measurement next to a stated rate, in ppm. The rate is now in Hz:
  `[irq] APIC timer at 100 Hz (bus clock 62 MHz), TSC 2918654870 Hz: measured against the PIT (the shortest of several windows of two lengths)`
- **`check-boot.sh`** (in `boot64-test` and every boot that uses it) checks that the line names its source. Where a rate was stated, the PIT's measurement must agree to 1000 ppm.

## How I checked it

- Host tests (`kernel64` library, `tscrate`, 4):
  - the old single window: ~300 ppm high with 3 µs lost to the ports, over 1000 ppm with a little delay, as soak-1 saw;
  - the new method with windows delayed by up to 1 ms: within 1 ppm, and under 60 ppm when every window was delayed a little;
  - the APIC timer measured against a known TSC;
  - CPUID 0x15 read for Raptor Lake (38.4 MHz × 76 = 2918.4 MHz) and for Skylake (leaf 0x16).
- `cargo check --release` of the kernel: clean.
- **soak-1's own measure, before and after** (`make soak64 SOAK_MINUTES=3`, KVM, this PC: an i7-13620H whose TSC the host states as 2918.400 MHz). Both runs used soak-1 with the kernel merged locally for the second; that merge was not pushed.

  | | rate at boot | vs the host's TSC | drift column (63 s, 123 s, 181 s) |
  |---|---|---|---|
  | before (soak-1) | 2920185200 Hz | +612 ppm | -569, -599, -611 |
  | after (tsc-1) | 2918654870 Hz | +87 ppm | -59, -92, -82 |

  The error is seven times smaller, and the drift column follows the rate as soak-1 found. This KVM does not pass CPUID 0x15 to the guest under the repository's `-cpu`, so the PIT path was the one used. Where a source states the rate it is exact.
- Boot: `make boot64-test smp64-test` (KVM, under the test lock) passed, with the new check. The three boots measured 2918534071, 2918812667 and 2918852267 Hz: +46, +141 and +155 ppm from the host's 2918.4 MHz. Before this change, soak-1 measured 270 ppm high at best.

## Bugs

1. **The TSC was measured too fast under KVM, and the clock drifted by as much** (found by soak-1).
   - *Evidence:* soak-1's 358 boots; here, 2920185200 Hz against the host's 2918400000 Hz, and the drift column -569 to -611 ppm.
   - *Cause:* one 10 ms PIT window. Each port access to the PIT is an exit to the hypervisor, and a vCPU the host does not run sees the countdown end late. Every error made the window longer, never shorter.
   - *Fix:* above.
   - *Proof:* +87 ppm and a drift of -59 to -92 ppm on the same machine, and the host tests.
2. **The window's length was what was asked, not what was programmed.** 10 ms is 11931.8 PIT clocks; 11931 were programmed, and mode 0's output rises one clock after zero. The rate was worked out over 10,000 µs that were really 10,000.2 µs (+15 ppm the other way). Fixed: `pit::start` returns the count, and `tscrate::pit_clocks` gives the window's length.

## What is still missing

- **Refining the rate against the CMOS clock or the HPET over the first seconds** (the coordinator's third step). The remaining ~85 ppm is what the shortest window still lost.
- **kvmclock** (KVM's paravirtual clock states the TSC's scale exactly, and needs no `-cpu` option).
- The same for AArch64, whose generic timer states its own frequency (CNTFRQ) and has no such problem.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests (`kernel64` library, `tscrate`, 4):
  - the old single window: ~300 ppm high with 3 µs lost to the ports, over 1000 ppm with a little delay, as soak-1 saw;
  - the new method with windows delayed by up to 1 ms: within 1 ppm, and under 60 ppm when every window was delayed a little;
  - the APIC timer measured against a known TSC;
  - CPUID 0x15 read for Raptor Lake (38.4 MHz × 76 = 2918.4 MHz) and for Skylake (leaf 0x16).
- `cargo check --release` of the kernel: clean.
- **soak-1's own measure, before and after** (`make soak64 SOAK_MINUTES=3`, KVM, this PC: an i7-13620H whose TSC the host states as 2918.400 MHz). Both runs used soak-1 with the kernel merged locally for the second; that merge was not pushed.

  | | rate at boot | vs the host's TSC | drift column (63 s, 123 s, 181 s) |
  |---|---|---|---|
  | before (soak-1) | 2920185200 Hz | +612 ppm | -569, -599, -611 |
  | after (tsc-1) | 2918654870 Hz | +87 ppm | -59, -92, -82 |

  The error is seven times smaller, and the drift column follows the rate as soak-1 found. This KVM does not pass CPUID 0x15 to the guest under the repository's `-cpu`, so the PIT path was the one used. Where a source states the rate it is exact.
- Boot: `make boot64-test smp64-test` (KVM, under the test lock) passed, with the new check. The three boots measured 2918534071, 2918812667 and 2918852267 Hz: +46, +141 and +155 ppm from the host's 2918.4 MHz. Before this change, soak-1 measured 270 ppm high at best.
