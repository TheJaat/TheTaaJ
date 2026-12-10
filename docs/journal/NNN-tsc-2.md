# The clock's rate: kvmclock's scale under KVM, refined against the CMOS clock elsewhere (tsc-2)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) a9f8649 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10. On `tsc-1` (needs it first). The rest of tsc-1, the bug found by TheJat-WSL's soak-1.*


> **Merge tsc-2 and tsc-3 together, never tsc-2 alone** (2026-12-10). Under host load tsc-2's PIT measurement can be 8.6% off (-86025 ppm in tsc-3's runs with every host CPU busy). Under KVM tsc-2 uses kvmclock's rate and only logs the PIT beside it, but its 1000 ppm check then fails the boot. Without kvmclock, the PIT's rate is the clock's until the CMOS clock refines it. tsc-3 fixes the measurement.


> **Author name, to fix at merge (2026-12-10):** this branch's TheKernel commit(s) a9f8649 carry the author `TheJat`, not `The-Jat` (rule 3). The worktree's fresh submodule clone had no local `user.name`, so it used the global one. The email is the usual one. Not force-pushed: whether to re-author them at merge or to rewrite the branch is the user's decision. All six such commits: 98d4cab, 71087c2 (console-fast-1), a9f8649 (tsc-2), 29709f0 (tsc-3), 42bc319 (k14-prt-1), eef0ad7 (k80-nvme-1).

## Why

tsc-1 brought the clock's rate under KVM from about +600 ppm to about +90 ppm by measuring the PIT better. That is still 8 s a day. Two things were left:

- KVM's paravirtual clock states the scale it uses itself.
- Where nothing states a rate, a few seconds against the CMOS clock measure it far better than 90 ms against the PIT.

## What changed

- **kvmclock gives the TSC's rate under KVM** (`apic::kvmclock_tsc`; decoding in `kernel64::hypervisor`, host-tested). It is offered when the guest is KVM and its feature leaf 0x4000_0001 has `KVM_FEATURE_CLOCKSOURCE2`.
  - **How it is read:** the boot CPU registers a 32-byte pvclock page through `MSR_KVM_SYSTEM_TIME_NEW` and reads the scale. It reads under the version, so a half-written page is never used. It then gives the page back.
  - **The rate:** `10^9 · 2^32 / tsc_to_system_mul`, shifted by `tsc_shift`, as Linux's `pvclock_tsc_khz` computes it.
  - **Order:** this comes after a hypervisor's leaf 0x4000_0010 and before CPUID 0x15 and the PIT. The APIC timer is measured against the TSC, as with CPUID 0x15.
  - **The log:** says `stated by KVM (kvmclock's scale)`. It adds "(KVM did not mark the TSC stable)" when the page lacks `PVCLOCK_TSC_STABLE`.
  - **The clock is still the TSC, counted at kvmclock's rate. kvmclock's own time is not read at every clock read.** The APIC's timers and every deadline are kept in TSC counts. With a stable TSC, kvmclock *is* the TSC times this scale, so the two keep the same time. Reading the page at every clock read would cost a page per CPU and change the clock's units, for no gain when the TSC is stable.
- **A rate only the PIT measured is refined against the CMOS clock** (`platform::refine_tsc_rate`, the kernel thread "tsc rate", started after the selftests and kept, asleep, once done).
  - It finds an edge of the CMOS clock's seconds roughly, by looking once a tick while asleep.
  - It sleeps until just before the next edge. It then reads the seconds register back to back, with the TSC read around every read.
  - The change falls between the last read of the old second and the first of the new: a window of a few µs. A window over 50 µs (something came between) is retried at the next second.
  - Two such edges 4 s apart give the rate to a few ppm (`tscrate::from_edges`, `seconds_between`, host-tested).
  - It is used only if it is sure to 20 ppm and within 2000 ppm of the PIT's.
  - Then the clock counts on at the new rate from that moment (`clock::refine_rate`). This happens once and has no lock: before and after give the same time at the moment of change, so time does not jump or go back. Only its pace changes. The APIC timer's tick and input clock are scaled with it.
  - It logs, for example: `[clock] the TSC's rate refined against the CMOS clock over 4 s: 2918382284 Hz, to within 9 ppm; the PIT's was -35 ppm`. Or why it was not refined.
- **`check-boot.sh`:** "stated by KVM" counts as a named source, and a refined rate is checked (bug 4 has the bounds and why).
- **The HPET is not used.** The kernel does not map it, and the CMOS clock already gives a few ppm. The two edges cost ~60 ms of polling, each at its second, in a thread that sleeps otherwise.

## How I checked it

- Host tests: `kvmclock_rate` (this PC's 2918.4 MHz scale, a slow TSC, nonsense scales, offered only by KVM with the bit) and `rate_from_cmos_edges`. Together with tsc-1's tests, the `tscrate` and `hypervisor` tests (9) pass.
- **soak-1's measure** (`make soak64 SOAK_MINUTES=3`, KVM, this PC, host TSC 2918.400 MHz). Each run used soak-1 with this kernel merged locally; the merge was not pushed. "Refined" is the same run with QEMU given `-cpu qemu64,kvmclock=off` by a wrapper for the run only, so that the PIT path and its refinement were used.

  | | rate | vs the host's TSC | drift column (64 s, 124 s, 182 s) |
  |---|---|---|---|
  | before tsc-1 | 2920185200 Hz | +612 ppm | -569, -599, -611 |
  | tsc-1 | 2918654870 Hz | +87 ppm | -59, -92, -82 |
  | tsc-2, kvmclock | 2918400000 Hz | 0 ppm | +49, -30, -19 |
  | tsc-2, refined (PIT -35 ppm) | 2918382284 Hz | -6 ppm | +78, +7, +25 |

  The rate is now exact under KVM, and within 10 ppm where it is refined. The drift column no longer follows the rate: it moves by ±50-80 ppm around zero from sample to sample. That is the soak's own resolution (the guest's time is read through the shell), not the clock's.
- Boots: `make boot64-test smp64-test` (KVM) passed, with `TSC 2918400000 Hz: stated by KVM (kvmclock's scale) ...; the PIT measured ... (+70 ppm)`.
- TCG (The-Jat's way): `make boot64-test TAAJ_ACCEL=tcg` (which runs `smp64-test` first) passed after bugs 2-4 below. Under TCG there is no kvmclock, so the PIT path and the refiner run: `[clock] the TSC's rate refined against the CMOS clock over 5 s: 2918387177 Hz, to within 1 ppm; the PIT's was +35 ppm`. One edge was retried, so the span was 5 s.
- KVM again after those fixes: `make boot64-test` (with `smp64-test`) passed.
- The soak runs above were taken before the thread was moved and kept (bugs 2 and 3). Those changes do not touch the measurement.

## Bugs

1. **The rate under KVM was still ~90 ppm off** (soak-1's bug, tsc-1's rest).
   - *Evidence:* tsc-1's +46 to +155 ppm.
   - *Cause:* the PIT is read through VM exits.
   - *Fix:* kvmclock's scale.
   - *Proof:* 2918400000 Hz, the host's own number.
2. **The refining thread made `selftest::kill` fail under TCG.**
   - *Evidence:* `smp64-test` with 20 CPUs under TCG: "killed processes leaked frames, left: 128188, right: 128173". It shows 15 frames *more* free at the second count, not fewer.
   - *Cause:* the thread was started before the selftests. Under TCG it ended between the selftest's two counts of free frames, and its stack was freed in between. (Under KVM kvmclock is used, so no thread is started.)
   - *Fix:* it starts after the last selftest, just before init.
   - *Proof:* `smp64-test` under TCG passed, 20 CPUs included.
3. **The refining thread, ending during the boot test, looked like a leak.**
   - *Evidence:* TCG `boot64-test`: "running programs left processes, threads or channels behind". The first `ps` said 30 threads and the last 29; the refiner's `[clock]` line came between them.
   - *Cause:* the test compares the first and last `ps`. A kernel thread that ends in between is counted as a leak, as "alarms" once was (alarms.rs, journal entry 128).
   - *Fix:* as for "alarms", the thread stays, asleep, once done. That costs one 64 KiB stack, and only on machines where nothing states the rate.
   - *Proof:* TCG and KVM `boot64-test` passed.
4. **The check this branch added was first too strict, then too weak.**
   - **As first written,** `check-boot.sh` required, wherever the rate was PIT-measured, the `[clock] ... refined` (or `not refined`) line. That bound was wrong for a reason unrelated to the clock's accuracy. The line comes a few seconds after the selftests: two CMOS edges 4 s apart. `smp64-test`'s boots end once their checks are met, and with 20 CPUs under TCG they ended first.
   - **My first relaxation** only checked the line's form when it was present: almost no check.
   - **Now:**
     - Wherever the line says "refined", it must be sure to 20 ppm (the kernel's own bound for using it), and within 1000 ppm of the PIT's rate. That is the bound tsc-1 holds a stated rate to, for the same reason: the PIT's windows are that good on a loaded host, and a CMOS clock further off is not keeping time.
     - In `boot64-test`'s main boot, which lasts minutes, the line is required (`CHECK_REFINE=1`, set by the Makefile for that boot only). "Not refined" passes there too, because it says why; a missing line fails.
   - **Under TCG:** tsc-2 does change TCG. The refiner moves the rate there by tens to ~200 ppm, towards the CMOS clock, which runs on the host's time. That is the purpose, not a regression. tsc-1's checks were not touched.

## What is still missing

- kvmclock's time as the clock itself, for a TSC KVM does not mark stable. This KVM marks it stable. Such a host would now log it.
- The same on AArch64, whose CNTFRQ states its rate and needs none of this.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests: `kvmclock_rate` (this PC's 2918.4 MHz scale, a slow TSC, nonsense scales, offered only by KVM with the bit) and `rate_from_cmos_edges`. Together with tsc-1's tests, the `tscrate` and `hypervisor` tests (9) pass.
- **soak-1's measure** (`make soak64 SOAK_MINUTES=3`, KVM, this PC, host TSC 2918.400 MHz). Each run used soak-1 with this kernel merged locally; the merge was not pushed. "Refined" is the same run with QEMU given `-cpu qemu64,kvmclock=off` by a wrapper for the run only, so that the PIT path and its refinement were used.

  | | rate | vs the host's TSC | drift column (64 s, 124 s, 182 s) |
  |---|---|---|---|
  | before tsc-1 | 2920185200 Hz | +612 ppm | -569, -599, -611 |
  | tsc-1 | 2918654870 Hz | +87 ppm | -59, -92, -82 |
  | tsc-2, kvmclock | 2918400000 Hz | 0 ppm | +49, -30, -19 |
  | tsc-2, refined (PIT -35 ppm) | 2918382284 Hz | -6 ppm | +78, +7, +25 |

  The rate is now exact under KVM, and within 10 ppm where it is refined. The drift column no longer follows the rate: it moves by ±50-80 ppm around zero from sample to sample. That is the soak's own resolution (the guest's time is read through the shell), not the clock's.
- Boots: `make boot64-test smp64-test` (KVM) passed, with `TSC 2918400000 Hz: stated by KVM (kvmclock's scale) ...; the PIT measured ... (+70 ppm)`.
- TCG (The-Jat's way): `make boot64-test TAAJ_ACCEL=tcg` (which runs `smp64-test` first) passed after bugs 2-4 below. Under TCG there is no kvmclock, so the PIT path and the refiner run: `[clock] the TSC's rate refined against the CMOS clock over 5 s: 2918387177 Hz, to within 1 ppm; the PIT's was +35 ppm`. One edge was retried, so the span was 5 s.
- KVM again after those fixes: `make boot64-test` (with `smp64-test`) passed.
- The soak runs above were taken before the thread was moved and kept (bugs 2 and 3). Those changes do not touch the measurement.
