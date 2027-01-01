# A hang of every CPU at once, booted (nmi-watchdog-2: K223)

*Journal entry #1052 · MaK-WSL, 2026-12-18. On `nmi-watchdog-1` (TheTaaJ 4159856c3, TheKernel 0fdb640). The boot check that `nmi-watchdog-1`'s journal proposed. hang-test.sh is MaK-WSL's (watchdog-1, watchdog-wdat-1).*

## Why

`nmi-watchdog-1` gave each CPU a performance-counter NMI that finds a hang no beat can see: every CPU stuck with its interrupts off. That code has run only in host tests. hang-test.sh's three boots hang one CPU, and CPU 0's beat finds it - the NMI is told to leave those to the beats (`others_look`). Nothing booted the NMI's own case. Its journal proposed the step: a kernel that hangs every CPU, under KVM (TCG has no performance counters), and the report required to be the NMI's.

## What changed

**The kernel (`fault-hang-all`, test builds only)**
- A new feature `fault-hang-all`, which implies `fault-hang`. In it `hang_soon` asks every CPU to hang, and says `[test] every CPU hangs at its next tick, its interrupts off: no beat is left, for the NMI watchdog to find`.
- `watchdog::beat`: with the feature, every CPU that ticks goes to `hang_here_all` - after its own beat is noted, but **before `look`**. So no CPU that ticks can look at the others once the hang is asked, and no beat can report it. A CPU whose ticks are stopped (idle) does not look either; it joins at its next tick.
- `hang_here_all` turns interrupts off, says `[test] CPU n hangs now, its interrupts off, with every CPU that ticks, for the NMI watchdog to find`, and spins. Its name holds `hang_here`, as the record must show; `#[inline(never)]` keeps it in the record.
- `hang_here` and its one-CPU choice are compiled only without `fault-hang-all`: a build does one or the other.

**hang-test.sh**
- Boots one to three are unchanged and checked as before (one CPU hung, found by CPU 0's beat; the TCO, the WDAT, the broken WDAT).
- **Under TCG** (`TAAJ_ACCEL` not `kvm`), the first boot must also say `[watchdog] no performance-counter NMI (...): a hang of every CPU at once is left to the hardware watchdog`. The fourth boot is skipped with a line saying why.
- **Under KVM, a fourth boot**: the kernel built again with `fault-hang-all` (its own target directory, `target/fault-hang-all`), symbols filled, on its own ISO (`hang64-all.iso`), on q35 with the TCO, `-cpu host,pmu=on` (the virtual counters), two CPUs. It requires:
  - the TCO armed, and `each CPU's performance counter raises an NMI every N ms or sooner`;
  - `every CPU hangs at its next tick` asked, and at least one `CPU n hangs now ... with every CPU that ticks`;
  - `*** KERNEL HUNG: CPU n has had no timer interrupt for N ms - found by its own performance-counter NMI`, and `[watchdog] CPU n was at ...hang_here_all`;
  - **exactly one** `*** KERNEL HUNG`, and it is the NMI's - a beat's report would mean a CPU still looked;
  - the reset left to the hardware (`the hardware resets the machine in N ms`, never `resetting the machine`);
  - the second boot: the record found, `going on as usual`, the TCO's reset seen, `log -s crash` showing the hang, and exactly two boots.
- `hang` takes the ISO from `$ISO` (the first three boots' as before) and the CPU model from `CPU_MODEL` (empty: as before, or the caller's `TAAJ_CPU`).
- The last line adds ", and every CPU hung at once found by the counters' NMIs" when the fourth boot ran.

The Makefile's `hang64-test` is unchanged: `TAAJ_ACCEL` is the Makefile's own export, which the script reads.

## Bugs

None found in `nmi-watchdog-1` by writing this. One thing I chose against, written down so it is not tried again: requiring a `[dump]` line for the second CPU at `hang_here_all`. With two CPUs, the second may be idle with its ticks stopped when CPU 0 hangs, and nothing may wake it. It then never reaches `hang_here_all` and is dumped as idle. The NMI's report is the same either way: a CPU whose ticks are stopped does not look. So the check stays on the NMI's own CPU (`[watchdog] CPU n was at`), which is certain.

- **An AMD host would have failed the fourth boot for the wrong reason** (found in main's review, before pushing). nmi-watchdog-1 programs Intel's architectural counters only, so under KVM on an AMD host the guest says "no performance-counter NMI" and the boot's checks fail - not a fault in what the test is about. Fixed: the boot runs only when the host's `/proc/cpuinfo` says GenuineIntel; otherwise it is skipped with a line saying why. Proof: `sh -n`; this host (Intel) takes the boot.

## Tests

- `sh -n hang-test.sh`: clean.
- Kernel `cargo check` for x86_64-unknown-none, 0 errors and 0 warnings: plain, `fault-hang`, `fault-hang-all`, and `gdb-stub,fault-hang-all`. aarch64-unknown-none: clean.
- Kernel host tests: 667 pass. No new logic to host-test: the choice is one flag read in `beat`.
- Not booted: the night tests are TheJat-WSL's. The fourth boot needs KVM, so on TheJat-VM (no KVM) it is skipped with its line, and the TCG check runs instead.

## What is still missing

- **The boot itself**: the first run of the fourth boot will be the night test on a KVM machine (MaK-WSL, TheJat-WSL).
- **Every CPU in the record**: an idle CPU is dumped as idle, not at `hang_here_all` (above). Waking the idle CPUs first (an IPI before the hang) would make it certain; not needed for the NMI's check.
- **AMD**: `nmi-watchdog-1` uses Intel's architectural counters only. On an AMD host under KVM the fourth boot would print "no performance-counter NMI" and fail its second check - the line says why.
- **AArch64**: no NMI watchdog yet (GICv3 pseudo-NMIs), so no such boot there.

## The goals

The watchdog's promise is a record of every hang. Until this boot, the worst kind - every CPU stopped - was promised only by host tests. It is now booted, and the report must be the NMI's, once.

## Testing note

- `make hang64-test` under KVM: four boots, the last "every CPU hung at once, found by the performance counters' NMIs". Under TCG: three boots, the first saying "no performance-counter NMI", and the fourth's skip line.
- Kernel host tests; `cargo check` with `fault-hang-all`.
