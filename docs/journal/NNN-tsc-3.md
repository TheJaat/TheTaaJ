# The PIT's windows that a stopped vCPU spoilt, seen and set aside (tsc-3)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) a9f8649, 29709f0 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10. On `tsc-2` (and `tsc-1` under it). The finding came from tsc-2's own boots.*


> **Merge tsc-2 and tsc-3 together, never tsc-2 alone** (2026-12-10). Under host load tsc-2's PIT measurement can be 8.6% off (-86025 ppm in tsc-3's runs with every host CPU busy). Under KVM tsc-2 uses kvmclock's rate and only logs the PIT beside it, but its 1000 ppm check then fails the boot. Without kvmclock, the PIT's rate is the clock's until the CMOS clock refines it. tsc-3 fixes the measurement.


> **Author name, to fix at merge (2026-12-10):** this branch's TheKernel commit(s) 29709f0 (and tsc-2's a9f8649 under it) carry the author `TheJat`, not `The-Jat` (rule 3). The worktree's fresh submodule clone had no local `user.name`, so it used the global one. The email is the usual one. Not force-pushed: whether to re-author them at merge or to rewrite the branch is the user's decision. All six such commits: 98d4cab, 71087c2 (console-fast-1), a9f8649 (tsc-2), 29709f0 (tsc-3), 42bc319 (k14-prt-1), eef0ad7 (k80-nvme-1).

## Why

tsc-2's boots under KVM log, beside kvmclock's rate, what the PIT measured. One boot, run while the test lock's other boots were going, had the PIT **790 ppm** off kvmclock. tsc-1's check allows 1000 ppm, and the bound stays (the coordinator's decision). Where no rate is stated, the PIT's measurement *is* the rate until the CMOS clock refines it (tsc-2).

## The finding, measured

Ten boots each with every host CPU busy: one busy loop per CPU at nice 19, alongside QEMU, also at nice 19. Run with `tools/boot-timeline.py --accel kvm`, up to the interrupt-controller line. The figure is the PIT's measurement against kvmclock's 2918400000 Hz:

| | the PIT's error, ppm (10 boots) |
|---|---|
| tsc-2 | +209, -68, -46, **-35924**, +242, -393, **-86025**, +58, **-62853**, +275 |
| tsc-3 (start and end checked, midpoints) | +257, -417, +86, -8, +261, **+918**, +362, -560, -232, +85 |

On a quiet host, tsc-3 gave +77, -10, -126, -25, +78, -137, +8, -112, -116 and +14.

## What changed

- **The window starts where the PIT starts, whoever the PIT is.** A real PIT in mode 0 counts from the gate's rise. KVM's (`i8254.c`) ignores the gate in mode 0 and counts from the count's load, the high byte. tsc-1 loaded the count, raised the gate, and only then read the TSC. A vCPU stopped in between (the host stops vCPUs at exits, and each port write is one) made the window *shorter* by the TSC. "The shortest window wins" then picked exactly the spoilt one. That is the -86025 ppm.
  - Now the TSC is read before the high byte (`pit::prepare` and `pit::begin`). Every stop can only make a window longer.
- **Every window is timed at its start, at its end and in between** (`pit::wait_timed`):
  - the start: the TSC around the load, gate and APIC-timer start;
  - the end: the time between the last look at the PIT's output that saw it low and the one that saw it high;
  - the shortest gap between two looks (one look's cost);
  - the longest gap.
- **`tscrate::Window::clean` rejects a window** whose start took more than 8 looks, whose end gap was more than 4, or whose longest gap was more than 16.
  - Windows are taken in turn until 3 clean ones of each length are kept, up to 8 of each (`keep_clean`).
  - If none of a length comes clean, all of them are used. A machine whose every look is slow (TCG) is still measured, and the CMOS clock refines it later (tsc-2).
  - The longest-gap rule came from the under-load runs: some windows were stopped in the middle and came out up to 36% long. KVM's PIT, as QEMU reads it for port 0x61, does not seem to count on while the vCPU stands.
- **Each window's ends are taken at the middle** of the time they are known to lie in.
- **The boot log says how it went:** `...; PIT windows kept 3+3 of 3+3, spread 618 ppm`. The spread is how far apart the kept windows' rates were, slowest against fastest.
- **Host tests** (`tscrate`): a window stopped for 1.7 ms after the gate, one with a late end, and one stopped for 1 ms in the middle are all rejected; none clean keeps all; the spread is checked.

## Boot tests: for the night

The user's rule for the day (2026-12-04): develop only, tests at night. Done before the rule was given, on this branch's state *before* the longest-gap rule:

- `make boot64-test smp64-test` (KVM): passed.
- `make boot64-test TAAJ_ACCEL=tcg`: passed. Under TCG, 2 to 8 long windows of 8 came clean. The CMOS clock refined the rate from +300 ppm to 2918398033 Hz.

For the night, on this branch as pushed:

1. `make boot64-test smp64-test` and `make boot64-test TAAJ_ACCEL=tcg`. These are the first boots with the longest-gap rule.
2. **The under-load remeasure:** `tools/boot-timeline.py build/image64.iso --accel kvm --until "[irq] the interrupt controller"`, 10 boots, with one busy loop per host CPU at nice 19. Wanted: every boot's PIT within ±500 ppm of kvmclock, and the "kept" counts. The longest-gap rule should bring tsc-3's +918 down. If it does not, the rule is wrong: set it aside and write why.
3. The same 10 boots on a quiet host, for the spread.

Host tests: `tscrate` and `hypervisor`, 10, passed. The kernel builds.

## Bugs

1. **Under host load the PIT was measured up to 8.6% off** (found from tsc-2's 790 ppm boot).
   - *Evidence:* the table above: 3 of 10 boots under load were 35924-86025 ppm off.
   - *Cause:* the window began at the count's load under KVM, but the TSC was read only after the gate's port write, an exit where the host stops vCPUs. The window came out short, and the shortest was chosen.
   - *Fix:* the TSC is read before the load, and windows with a slow start, end or middle are set aside.
   - *Proof:* 10 of 10 within ±918 ppm under the same load, before the longest-gap rule (that rule's runs are for the night). On a quiet host, 10 of 10 within ±137.
2. **Windows stopped in the middle were long by up to 36%.**
   - *Evidence:* the logged spread of windows that passed the start and end checks: 72308 to 574221 ppm under load.
   - *Cause:* KVM's PIT, as read through port 0x61, does not seem to count while the vCPU stands. This is inferred from the spread, not read in QEMU's source.
   - *Fix:* the longest-gap rule.
   - *Proof:* for the night, item 2.

## What is still missing

- The longest-gap rule, measured (the night's item 2).
- Under TCG most windows fail the rules; the CMOS refinement covers that.

## Testing note

Copied from this entry's "Boot tests: for the night" above, so that `docs/testing-notes.md` has it:

The user's rule for the day (2026-12-04): develop only, tests at night. Done before the rule was given, on this branch's state *before* the longest-gap rule:

- `make boot64-test smp64-test` (KVM): passed.
- `make boot64-test TAAJ_ACCEL=tcg`: passed. Under TCG, 2 to 8 long windows of 8 came clean. The CMOS clock refined the rate from +300 ppm to 2918398033 Hz.

For the night, on this branch as pushed:

1. `make boot64-test smp64-test` and `make boot64-test TAAJ_ACCEL=tcg`. These are the first boots with the longest-gap rule.
2. **The under-load remeasure:** `tools/boot-timeline.py build/image64.iso --accel kvm --until "[irq] the interrupt controller"`, 10 boots, with one busy loop per host CPU at nice 19. Wanted: every boot's PIT within ±500 ppm of kvmclock, and the "kept" counts. The longest-gap rule should bring tsc-3's +918 down. If it does not, the rule is wrong: set it aside and write why.
3. The same 10 boots on a quiet host, for the spread.

Host tests: `tscrate` and `hypervisor`, 10, passed. The kernel builds.
