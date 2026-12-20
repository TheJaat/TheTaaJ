# A hang of every CPU at once (nmi-watchdog-1: K223's rest)

*Journal entry #1051 · MaK-WSL, 2026-12-18. On `main` (63ee58680). K223's rest, as found open by the search of 2026-12-18: "a hang on every CPU at once leaves no record of where each CPU was (journal 735)".*

## Why

The watchdog of entry 735 is two layers. Each CPU's timer interrupt is its beat, and another CPU's beat notices one that has gone silent for 10 s: it writes where every CPU was into the crash record, and the hardware resets the machine. But that needs one CPU still beating. When every CPU hangs together - each spinning with its interrupts off, or two CPUs deadlocked on each other's locks with the rest idle - nothing is left to look. Only the hardware's reset came (the TCO or the firmware's WDAT), and the next boot knew only that it had been reset, not where any CPU was. On a machine with one CPU the beats could never see a hang at all.

An NMI arrives even with interrupts off. Linux's hard-lockup detector (`kernel/watchdog_hld.c`) has each CPU's performance counter count its cycles and raise an NMI every few seconds. In that NMI the CPU looks at its own timer interrupts, and if none has come it has hung. This branch does the same.

## What changed

**kernel64::hangs (host-tested)**
- `stuck(now, cpu)`: this CPU's own beat, judged by the same rule as `hung` (silent past `HUNG_MS`; idle with its ticks stopped, never).
- `others_look(now, me, cpus)`: whether another CPU still beats - one whose beat is within `LOOKING_MS` (2 × `LOOK_MS`). If one does, it will find this CPU at its next look and write the fuller record, so the NMI leaves the hang to it. See Bugs 1.
- `pmu`: x86's architectural counters (Intel SDM 3, 20.2).
  - `decode`: CPUID leaf 0xA's EAX and EBX. Version 0 means no counters; it also refuses no general counter, the cycles event not offered, or a width outside 32-64.
  - `period`: `NMI_MS` (2 s) of TSC cycles. It is capped at 2^31 - 1, the most a legacy IA32_PMCx write can set (bits 31:0, sign-extended), and below the counter's top bit. At 3 GHz the NMI comes every ~0.7 s.
  - `preload`: the period counted back from overflow, masked to the width as Linux writes it.
  - `overflowed`: the top bit clear. That is the version-1 test, needing no global status register.
  - `CYCLES_EVENT` (0x53003C): unhalted core cycles, user and kernel, interrupt on overflow, enabled.

**The kernel**
- **`arch/x86_64/watchdog.rs`**:
  - `nmi_plan` (once, on the first CPU) decides the period, or why there will be none.
  - `nmi_arm_here` sets each CPU's general counter 0 and its APIC entry, at that CPU's first tick once watching begins. At every later tick it costs one load.
  - `nmi_counter` claims an NMI only on a CPU whose counter is set and has overflowed. It sets the counter again, clears the overflow (version 2+), and unmasks the entry, which some CPUs mask on delivery.
  - The NMI watchdog is held whenever the hardware watchdog is: `hold`, for gdb and for a sleep's parked CPUs. The next `feed` lets it go on.
  - After S3 every CPU's counter is set again at its next tick: `arm_again` forgets them, since the sleep lost them.
- **`apic.rs`**: `performance_nmi`, the LVT performance-counter entry (0x340) in NMI mode, unmasked.
- **`idt.rs`**:
  - Every NMI asks both the counter and the dump (K222). Two NMIs that arrive together are delivered as one, so both must be asked.
  - An NMI that was both sets `swallow_next`: the counter's own NMI, delivered after it, finds the counter already set again and nobody claims it. It is swallowed once instead of reaching the exception path, where an NMI nobody claims stops the kernel. This is Linux's `swallow_nmi`; the flag is forgotten at the next counter NMI.
- **`watchdog.rs`**: `on_nmi` looks at this CPU's own beat, and reports only if all of these hold:
  - the NMI interrupted ring 0, since in a program interrupts are on and GS is the program's;
  - watching is on, nothing is held, and gdb is not attached;
  - this CPU's own beat is past `HUNG_MS`;
  - no other CPU still beats.

  The report is `*** KERNEL HUNG: CPU n has had no timer interrupt for N ms - found by its own performance-counter NMI, its interrupts off (the watchdog, K223)`, then `[watchdog] CPU n was at <symbol>`. After that comes the beats' own report and reset, now `report_and_reset`: where every CPU was (the dump), the others stopped, and the hardware's reset. If another CPU is already reporting a hang, this one goes back to where it was. With NMIs on again there, it answers that report's dump.
- **`main.rs`**: `nmi_watchdog=0` on the kernel's command line turns it off.
- **At boot, one line says which:**
  - `[watchdog] each CPU's performance counter raises an NMI every N ms or sooner: a CPU silent for 10 s is found even when every CPU's interrupts are off`
  - or `[watchdog] no performance-counter NMI (<why>): a hang of every CPU at once is left to the hardware watchdog`
- **AArch64, RISC-V, LoongArch**: stubs saying why. They have no NMI a kernel can ask; AArch64's would be Linux's pseudo-NMI (GICv3 priorities, ICC_PMR_EL1 in place of PSTATE.I), a change to how the kernel turns interrupts off everywhere.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| What raises the NMI | general counter 0, cycles | fixed counter 1 (version 2+ only; general counter 0 is in version 1 too) |
| Writing the counter | IA32_PMC0, period under 2^31 | IA32_A_PMC0's full width (only with PERF_CAPABILITIES.FW_WRITE): NMIs every 2 s instead of ~0.7 s, for a second path |
| Overflow seen by | the counter's top bit | IA32_PERF_GLOBAL_STATUS (version 2+ only) |
| Who reports | the beats while any CPU beats; the NMI only when none does | the NMI whenever it sees itself hung: it raced the beats, and its record says less (Bugs 1) |
| The time | the clock (TSC), against the beat's time | counting NMIs (Linux's `hrtimer_interrupts`): a capped period makes N NMIs mean different times on different CPUs |

## Bugs

1. **The NMI would have raced the beats in `hang64-test`, and lost it half the time.**
   - **Evidence:** read before any boot, from `hang-test.sh`'s checks against the first draft. Under KVM, CPU 1 (hung by `fault-hang`) is found by CPU 0's look at 10.0-10.5 s, and by its own counter's NMI at 10.0-10.7 s. In the draft, whichever came first wrote the record. When CPU 1's NMI won, `dump_for` printed CPU 1 as `here, in the kernel` (the dump records its caller's place) and CPU 0 as wherever it was. That failed lines 72 (`[dump] CPU 1: in the kernel at .*hang_here`) and 73 (`[dump] CPU 0: here, in the kernel`).
   - **Cause:** the NMI reported hangs the beats were about to report better.
   - **Fix:** `hangs::others_look`. While any other CPU's beat is recent, the NMI leaves the hang to it; the delay is at most one look. The NMI reports only what no beat can see, which is what it is for.
   - **Proof:** `a_hang_is_left_to_the_beats_while_another_cpu_still_beats`. The mutation that counts this CPU's own beat fails it.
2. **A counter NMI handled together with the dump's would have stopped the kernel.**
   - **Evidence:** read from `idt.rs`. An NMI nobody claims goes to the exception path, `*** CPU EXCEPTION 2`.
   - **Cause:** if the counter overflows while the dump's NMI is being handled, that one NMI sets the counter again; the counter's own NMI, latched, then finds it not overflowed.
   - **Fix:** `swallow_next` / `swallowed`, once, and forgotten at the next counter NMI so a stale flag cannot hide a real NMI later.
   - **Proof:** by reading only; a boot cannot place the two NMIs together on purpose.
3. **A kernel stopped in gdb with every CPU halted would have been reported as hung.**
   - **Cause:** the beats' own protection is `look`'s hold, and with every CPU stopped no beat is left to look and hold.
   - **Fix:** `on_nmi` asks `gdb::attached()` itself.
   - **Proof:** `cargo check --features gdb-stub,fault-hang` builds it; no boot yet.

- **The counter NMI stayed armed while a hibernation image was restored** (found by an independent review of the pushed branch, 2026-12-18, before any merge). Evidence: `ipc.rs`'s restore path turned interrupts off and KVM's paravirtual EOI word off, then called `enter`, but never stopped counter 0 or masked the APIC's performance entry. `enter` switches to the restore's own tables, which map the direct map, its own page and `hibernate_resume` only - not this kernel's IDT or NMI handler - and `cli` does not hold an NMI back. Copying the image counts unhalted cycles, and the period is at most 2^31 of them (about 0.7 s at 3 GHz): an NMI in that window faults on the IDT, double-faults, and triple-faults - the machine resets and the hibernated session is lost. Only with an architectural PMU, which KVM's `-cpu host` gives (so hibernate64 under KVM could hit it); TCG has none. The second half: the resumed image's `NMI_ARMED[0]` came back `true`, as the saving boot had it - if the restoring boot had no counter (`nmi_watchdog=0`, no PMU), CPU 0 was never set again. Cause: nmi-watchdog-1 stopped its counters for S3 (`arm_again`) but not for a restore. Fix: `arch::watchdog::nmi_off_here` (EVTSEL0 0, GLOBAL_CTRL's bit 0 cleared, the overflow cleared, the entry masked by the new `apic::performance_masked`), called beside `pv_eoi_off_here` before `enter` - a restore runs on one CPU (`debug_assert_eq!(cpus(), 1)` there), so the one call covers it; and `nmi_forget` in `snapshot`'s RESUMED branch (shared with `arm_again`), so each CPU sets its counter again at its next tick. Stubs on AArch64, RISC-V and LoongArch. Proof: by reading - the restore's tables and `enter` are as described; no boot can time an NMI into the copy on purpose. 667 host tests pass; `cargo check` clean on x86_64 (no features, `fault-hang`, `fault-hang-all`, `gdb-stub,fault-hang-all`), aarch64 and loongarch64. hibernate64 under KVM (an Intel host, `-cpu host`) is its boot.

## Tests

- `cargo test --lib hangs` in `kernel/kernel64`: 10 (was 4) - `a_cpu_sees_itself_hung_by_the_same_rule`, `a_hang_is_left_to_the_beats_while_another_cpu_still_beats`, `the_counters_are_used_only_as_the_sdm_describes_them`, `the_period_is_the_wanted_time_within_what_the_counter_takes`, `a_preloaded_counter_overflows_after_its_period_and_not_before` (widths 32/40/48/64, a legacy write's sign extension too), `the_cycles_event_counts_everywhere_and_interrupts`. Mutations each caught: `others_look` counting its own CPU, `overflowed` inverted, the 2^31 cap dropped, version 0 accepted. The whole library: 667 passed.
- `cargo check`: x86_64-unknown-none (also with `gdb-stub,fault-hang`), aarch64-unknown-none, loongarch64-unknown-none-softfloat - 0 errors, 0 warnings; clippy: no new warning (the six in these files were there before). RISC-V's check stops at a C test program this worktree never built (`build/c-riscv64/ctls`), not at this code.
- Not booted: the night tests are TheJat-WSL's (the user, 2026-12-17).

## What is still missing

- **A boot that proves it** (below): a hang of every CPU at once, under KVM. Under TCG there are no counters, and the line says so.
- **AMD's counters** (PERF_CTL0/PERF_CTR0 at 0xC0010000, event 0x76): AMD PCs get the "no architectural performance counters" line.
- **The dump's record of the reporting CPU:** when the NMI reports, `dump_for` writes that CPU as "here" (its caller), and the place the NMI caught is the line before it, not in the dump. A `dump_for_from(why, rip, rsp, rbp)` would put it there. `dump.rs` is K222's; a proposal, not done here.
- **Locks in the report:** like the beats' report, the dump's thread names (`threads::running_on`, `report_all`) are read after the places are written down. If a hung CPU holds the lock they need, the report stops there, and the hardware resets the machine with the places already in the record.
- **The swapgs window:** an NMI in ring 0 in the few instructions of a system call's entry, before `swapgs`, sees a program's GS, which the report would use. The report only follows a 10 s hang with interrupts off, where that window cannot be.
- **The network gdb stub (K225)**: `on_nmi` asks the serial stub's `attached()`. If the network stub stops CPUs another way, it needs the same question.
- **Hybrid CPUs**: leaf 0xA is read on the first CPU. P- and E-cores differ in how many counters they have, but counter 0 and the 48-bit width are on both.

## The goals

- **Reliability**: the last hang that left no record now leaves one, on any x86 machine with counters, one CPU or many.
- **Microkernel**: all in the kernel's watchdog, as the beats are. No new system call, no new right.
- **Cost**: none at rest. One load per tick, and an NMI every ~0.7-2 s per running CPU that looks at one word. Idle CPUs count no cycles and are not woken.

## Testing note

- **Automated now:** `cargo test --lib hangs` in `kernel/kernel64` (10).
- **Boot check proposed for `hang64-test`** (`hang-test.sh`, MaK-WSL's, from watchdog-1), under KVM only (`TAAJ_ACCEL=kvm`). Under TCG, require the "no performance-counter NMI" line instead.
  - `fault-hang` gains an "every CPU" mode, the kernel's command line saying `hang=all`: each CPU hangs at its next tick, interrupts off.
  - Require `*** KERNEL HUNG: CPU [0-9]+ has had no timer interrupt for [0-9]+ ms - found by its own performance-counter NMI`.
  - Require `[watchdog] CPU [0-9]+ was at .*hang_here`.
  - Require the record read by the next boot, as the first hang's.
  - The existing one-CPU hang must still be reported by the beats, the line without "found by" (Bugs 1).
- **Boot lines to read in any x86 log** (boot64, smp64, hang64):
  - under KVM, `[watchdog] each CPU's performance counter raises an NMI every N ms or sooner`;
  - under TCG, `[watchdog] no performance-counter NMI (no architectural performance counters ...)`.
- **Tests that must still pass, because they send NMIs:**
  - `sysrq64-test`: the dump's NMIs, now asked beside the counter;
  - `crash64-test` and every panic: stop_other_cpus' NMIs, handled first;
  - `suspend64-test`: the hold through a sleep, the counters set again after it;
  - `hang64-test`: as above.
- **By hand, on a real PC:** the boot line, and `nmi_watchdog=0` gives the "off" line.

After the review fix: hibernate64-test (and hibernate-user64) under KVM on an Intel host, where the counter runs - the restore must resume the session, and the resumed kernel must say its counter is set again (no `KERNEL HUNG` afterwards).
