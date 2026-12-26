# k223-arm-1 (K223): pseudo-NMIs on AArch64, its NMI watchdog and hang test, ARM's SBSA watchdog, and AMD's counters for x86's

*Journal entry · MaK-WSL, 2026-12-25. On main (831046758, night-r5-1). Claimed by MaK-WSL in mail 557. TheKernel 35ec7d6 (k223-arm-1): `kernel64/src/pnmi.rs` and `sbsawdt.rs` (new, host-tested), `hangs.rs` (AMD), `gic.rs` (SOFTWARE_DUMP), `devicetree.rs` (`arm,sbsa-gwdt`), `watchdog.rs` (the NMI's name per architecture), `main.rs` (`pseudo_nmi=0`, the SBSA watchdog found, `fault-hang` on AArch64), `arch/aarch64/{pnmi.rs (new), mod.rs, vectors.rs, gic.rs, smp.rs, watchdog.rs}`, `arch/x86_64/watchdog.rs`, `arch/watchdog_none.rs` (RISC-V's and LoongArch's stubs, which were AArch64's file), `selftest/system.rs` (bug 5), `scripts/aarch64-hang-test.sh` (new), `scripts/hang-test.sh`. TheTaaJ: Makefile (`aarch64-hang-test`, in `test64`), K223's row.*

## Why

K223's row said what was left after nmi-watchdog-1/2 and watchdog-idle-1 (entries 1051, 1052, 1097): ARM's watchdog, AMD's counters, AArch64's pseudo-NMIs.

- **AArch64 had no NMI.** "Interrupts off" was PSTATE.I, which holds back every interrupt. So on AArch64:
  - a CPU stuck with its interrupts off could be found only by another CPU's beat - a hang of every CPU at once left no record at all;
  - the state dump (K222) could not ask the other CPUs where they were: `[dump] CPU n: did not answer (not asked: this CPU has no NMI here)`, so the watchdog's own report never said where the hung CPU was;
  - the stop sent at a panic did not reach a CPU with its interrupts off.
- **ARM's generic watchdog** (SBSA) was not driven at all.
- **On an AMD PC** x86's NMI watchdog said "no architectural performance counters": it knew only Intel's leaf 0xA.

## Design

### Pseudo-NMIs: masking by priority (GICv3)

Linux's arm64 pseudo-NMI (`CONFIG_ARM64_PSEUDO_NMI`), with its numbers (kernel64's `pnmi`, host-tested):

| | Value | Meaning |
|---|---|---|
| `NMI_PRIORITY` | 0x20 | the stop and dump SGIs, the watchdog's timer |
| `PMR_OFF` | 0x60 | the kernel's "interrupts off": only NMIs pass |
| `IRQ_PRIORITY` | 0xA0 | every other interrupt (`gic::PRIORITY`, unchanged) |
| `PMR_ON` | 0xF0 | "interrupts on" |

A GIC CPU interface signals an interrupt only if its priority is numerically below PMR. All four values keep their meaning on a GIC with only 4 priority bits (const-asserted).

- **Interrupts are on** only when PSTATE.I is clear *and* PMR lets ordinary interrupts through (`pnmi::irqs_on`).
- **When:** a GICv3 with one security state (GICD_CTLR.DS set - QEMU's `virt` without `secure=on`, KVM's vGIC), unless `pseudo_nmi=0`. Decided once, on the boot CPU, right after `gic::init` and before any interrupt is enabled, so every interrupt gets its priority from the start (`gic::enable` asks `pnmi::priority_for`). One line says which: `[irq] pseudo-NMIs: ...` or `[irq] no pseudo-NMIs (why): interrupts off by PSTATE.I`.
- **Not used:** a GICv2 (its mask is a memory-mapped register, not the CPU's), and a GIC with two security states. There a Non-secure kernel sees priorities shifted, and whether PMR is shifted too depends on SCR_EL3.FIQ (Linux's `gic_prio_init` table). That is refused with its reason rather than guessed at. PSTATE.I is the mask there, exactly as before.
- **Each CPU** (`pnmi::setup_here`, from `decide` on the boot CPU and `gic::init_here` on the others, every start): ICC_BPR1_EL1 = 0, so an NMI's group priority is above an ordinary interrupt's and preempts its handler; PMR = PMR_OFF while PSTATE.I is still set.

### The NMIs

- **The stop** (SGI 1): `stop_other_cpus` now reaches a CPU stuck with its interrupts off.
- **The dump** (SGI 2, new: `gic::SOFTWARE_DUMP`): `smp::nmi_others_for_dump` sends it, and `dump::on_nmi` writes down where the CPU was (ELR, SP, the frame walk from x29). This is K222's dump on AArch64, the same code as x86's NMI uses.
- **The watchdog's timer** (the physical timer, PPI 30 or the device tree's second timer interrupt): `crate::watchdog::on_nmi`, the same judgement as x86's counter NMI (`hangs::stuck`, `others_look`).

### The NMI watchdog on AArch64: why a timer, not the PMU

- **The physical timer (CNTP)** is free: the kernel's ticks are the virtual timer's. It is in every AArch64 CPU and every emulator, and it counts the same time everywhere. Its compare value is 64 bits (CNTP_CVAL_EL0), so no period needs capping.
- **The PMU's cycle counter** was the other choice (Linux's arm64 hard-lockup detector). Under TCG it counts emulated time rather than cycles, and it is optional on real cores.
- **Idle:** the counter counts no halted cycles, but a timer would wake an idle CPU every 2 s. So it is paused while the CPU's ticks are stopped (`nmi_pause_here` from `timer_stop_ticks`) and set again when they start (`nmi_resume_here`, a load otherwise). An idle CPU is not watched by the beats either (watchdog-128).
- **Set:** on each CPU at its first tick once watching starts (`nmi_arm_here`), and again after the CPU was switched off (`cpu_quiet` calls `nmi_off_here`).
- **When it fires:** a timer that fires while not set is silenced (CNTP_CTL 0); left alone, its level-triggered interrupt would come for ever.
- **In the log:** `[watchdog] each CPU's physical timer raises a pseudo-NMI every 2000 ms or sooner`, and the report reads `... - found by its own timer pseudo-NMI, its interrupts off`. The words are the architecture's (`arch::watchdog::NMI_WHAT`, `NMI_EVERY`); x86's are unchanged, byte for byte.

### ARM's SBSA generic watchdog

kernel64's `sbsawdt` (host-tested) and `arch/aarch64/watchdog.rs`:

- **Found:** the device tree's `arm,sbsa-gwdt`, its control frame first, then its refresh frame (the binding's order, as Linux's `sbsa_gwdt` reads it). W_IIDR gives the version: v0's WOR is 32 bits, v1's 48.
- **How it resets:** the reset comes at the second timeout, so WOR is half the wanted time.
- `arm`: WOR, then WCS.EN.
- `feed`: a write to WRR, and enabled again if it was held.
- `hold`: WCS 0.
- `reset_soon`: WOR rewritten for the short time (writing WOR is itself a refresh).
- **On QEMU:** `virt` has none, and `-device sbsa_gwdt` is refused there ("expects a pluggable device type"). `sbsa-ref` has one, but boots only through its own TF-A and EDK2. So this is host-tested only (Tests).

### AMD's counters for x86's NMI watchdog

kernel64's `hangs::pmu::amd`, host-tested:

- **The vendor** (leaf 0) is AuthenticAMD, or HygonGenuine (a Zen).
- **Which counter:** leaf 0x8000_0001 ECX bit 23 (PerfCtrExtCore, family 15h on) chooses the core counters: PERF_CTL0/PERF_CTR0 at 0xC0010200/0xC0010201. Otherwise the legacy K7 pair at 0xC0010000/0xC0010004.
- **Global control:** leaf 0x8000_0022 EAX bit 0 (PerfMonV2, Zen 4) adds it - PerfCntrGlobalCtl 0xC0000301 bit 0, and the overflow cleared through 0xC0000302.
- **The event:** 0x76, "CPU clocks not halted" (Linux's `amd_perfmon_event_map`), with the same USR/OS/INT/EN bits as Intel's.
- **The width:** 48 bits, written whole. So the period is the full 2 s, not Intel's legacy cap of 2^31 - 1.
- **One code path for both vendors:** `arch/x86_64/watchdog.rs` keeps the chosen MSRs (`pmu::Counter`) in atomics.
- **A hypervisor with no counters to offer:** KVM with its PMU off answers AMD's MSRs anyway - reads 0, writes dropped. So `nmi_plan` writes a count and reads it back, counting stopped, before trusting the counters. The line then says "AMD's performance counters keep nothing written to them".
- **hang-test.sh's fourth boot** now runs on an AMD KVM host that shows `perfctr_core`, as it runs on an Intel one that shows `arch_perfmon`.

## Masking correctness

Every place on AArch64 that masks or unmasks interrupts, and every way into and out of the kernel, with pseudo-NMIs on. With them off nothing below changes: each new step starts with `if pnmi::on()`.

1. **`disable_interrupts`:** returns `interrupts_enabled()` (both masks), then writes PMR_OFF and leaves PSTATE.I as it is.
   - An interrupt between the read and the write is handled and returns with PMR as it was.
   - Writes to PMR are self-synchronising: no ordinary interrupt is taken after the write.
2. **`enable_interrupts`:** PMR_ON and `dsb sy`, so an interrupt held back meanwhile is signalled now (Linux's `pmr_sync`); then PSTATE.I cleared.
   - PSTATE.I must be cleared too, since every exception sets it.
   - `restore_interrupts(true)` is the same.
3. **The way into an exception** (`vectors.rs`, `exception`):
   - The CPU set PSTATE.I. The assembly saved ELR and SPSR in the frame, so a nested exception from here on loses nothing.
   - PMR is not in SPSR, so it is read into the Rust function's frame, on the thread's own stack. A thread switched away inside the handler therefore gets its own PMR back, whatever the thread that switched to it left.
   - `pnmi::entry` (host-tested) then decides between three cases:
   - **An IRQ taken while PMR held back ordinary interrupts** (`NmiOnly`): only an NMI can have been signalled, and the interrupted code may hold any lock.
     - Handled with PSTATE.I still set, taking no lock, counting no time, switching no thread (`mod.rs`, `nmi`).
     - PMR is untouched, so it is as it was on the way out.
   - **An IRQ taken with interrupts on** (`Irq`): `interrupt` handles each interrupt in four steps.
     - **Acknowledge** with PSTATE.I set and PMR open (`before_acknowledge`). The GIC hands over only an interrupt PMR lets through (Bugs 1).
     - **Mask** by priority and clear PSTATE.I (`after_acknowledge`). The running priority now holds back every other ordinary interrupt, and PMR_OFF holds them after the EOI. So only an NMI can preempt the handler, and a hang inside a handler is still found.
     - **Handle, then EOI.**
     - **After the loop,** the time accounting and `interrupt_done` (which may switch threads) also run NMI-able.
   - **A synchronous exception or an SError** (`Other`): PSTATE.I is left as the CPU set it until the handler turns interrupts on, as a system call does at once.
     - ESR_EL1 and FAR_EL1 are read with nothing able to come between.
     - A fault handler that never turns them on is not NMI-able: a narrower coverage, not a fault.
4. **The way out** (`leaving`): PSTATE.I set first, so nothing comes between this and the `eret`, which takes PSTATE from SPSR. Then PMR as it was at entry.
   - To a program it is always PMR_ON (`exit_pmr`, host-tested): a program must be interruptible.
5. **NMIs nested in an IRQ handler:** ICC_IAR1_EL1 hands over the NMI (above the running priority 0xA0); its EOI drops back to 0xA0 (EOImode 0, in reverse order of acknowledgement); then the outer EOI.
   - An NMI never nests in an NMI: PSTATE.I stays set there.
6. **The context switch** (`context.rs`) saves neither DAIF nor PMR, and needs to save neither. Every switch is made with interrupts masked, by either mask, so the thread switched to finds them masked. It then does one of two things:
   - it turns them on itself (`restore_interrupts(true)`, the new-thread trampoline, the idle loop);
   - or it leaves an exception, whose way out sets both masks from its own saved PMR and SPSR.
   - Not done: normalising the masks after each switch. A thread can resume with PSTATE.I set, inherited from one switched away inside a synchronous exception's handler. It is masked either way, only not NMI-able until it turns interrupts on.
7. **The idle loop's `wfi`** (`halt_masked`): a pending interrupt that PMR holds back is not signalled to the CPU, so it would not end `wfi`, and the idle CPU would sleep through its wake-up (K?-cpu2-idle again).
   - So: PSTATE.I set, PMR opened, `wfi`, both put back - as Linux's `__cpu_do_idle_irqprio`.
   - An interrupt that came meanwhile is taken when the idle loop turns interrupts on.
   - `wait_for_interrupt` (selftests) is `enable_interrupts` then `wfi`.
8. **A program's first entry** (`enter_user`): the `eret` clears PSTATE.I but leaves PMR, which may be "off". So `before_first_entry` sets PSTATE.I, then PMR_ON. `enter_user_frame` then masks everything itself until the `eret`.
9. **`halt_forever`:** PSTATE.I as well. PMR_OFF still lets the NMIs in, and a stopped CPU takes nothing more.
   - It still wakes on a pending NMI and loops: that is the loop's purpose.
10. **Each CPU's start** (`secondary_start`: `daifset #0xf`):
    - `wake_v3` opens PMR (0xFF), then `setup_here` sets BPR1 and PMR_OFF.
    - The idle loop's first `enable_interrupts` opens both.
    - A CPU switched off and on again (K256) goes through the same path; its NMI timer is set again at its first tick.
    - **Before `gic::init_here`** (added by k223-arm-2, from TheJat-WSL's review): a started CPU's ICC_SRE_EL1.SRE may still be clear on real hardware, and there an access to PMR is UNDEFINED or traps to EL2. QEMU and KVM set SRE from the start, so no boot here can show it.
      - A CPU that loses the STARTING race (the boot CPU gave up on it) stops by `halt_unready`: `daifset #0xf` and `wfi`, never PMR. It was `halt_forever`, whose `disable_interrupts` writes PMR.
      - A CPU that wins it sets SRE first (`pnmi::system_registers_here`), before its vectors and before anything that can mask by priority (a panic's console lock, a fault's report, `halt_forever`).
11. **Before `decide`** (the boot CPU, from its first instruction to `gic::init`): PSTATE.I, with `pnmi::on()` false. `decide` runs with PSTATE.I set, so turning the scheme on changes nothing until the first `enable_interrupts`.
12. **The NMI handlers themselves:**
    - The stop: EOI, then `halt_forever`.
    - The dump: lock-free (`dump::record`), as on x86.
    - The watchdog: lock-free up to the report. The report (`hung_in_nmi`) breaks the console lock and never returns, as on x86.
    - A CPU that loses the race to report goes back to its spin, NMIs on again, and answers the reporter's dump.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| AArch64's "interrupts off" | PMR, with PSTATE.I kept for exceptions, `wfi` and the way out (Linux's) | PSTATE.I with FEAT_NMI's PSTATE.ALLINT (Armv8.8): real NMIs, but no core or emulator here has them |
| The watchdog's NMI source | the physical timer | the PMU's cycle counter (Linux's): optional on real cores, and under TCG it counts emulated time anyway |
| GICs with two security states | refused, PSTATE.I kept | Linux's shifted-priority table: correct only with SCR_EL3.FIQ known, which nothing here can boot to check |
| The SGI for the dump | a third SGI (2) | the stop's SGI with a flag (x86 shares one NMI): a stop must never be mistaken for a dump |
| AMD's MSRs | the core counters where CPUID says so, else the legacy K7 pair | always the legacy pair: works too, but Zen's legacy aliases are deprecated |

## Bugs

1. **An IRQ handler that masked by priority first would have acknowledged nothing - for ever.**
   - **Evidence:** read before the first boot, against the GICv3 architecture's ICC_IAR1_EL1: an acknowledgement returns an INTID only for an interrupt of sufficient priority, higher than the running priority *and* PMR; otherwise 1023, spurious. The first draft set PMR_OFF on the way into every IRQ (`irq_handler_takes_nmis`), then `interrupt()` acknowledged.
   - **Cause:** under PMR_OFF the ordinary interrupt that had been taken is not "of sufficient priority". The acknowledgement says "none", the handler returns, the way out opens PMR, and the same interrupt is taken again - a livelock at the first tick.
   - **Fix:** acknowledge first, with PSTATE.I set and PMR open (`before_acknowledge`), then mask by priority and clear PSTATE.I (`after_acknowledge`) - per interrupt in `interrupt`'s loop, as Linux's `__gic_handle_irq_from_irqson` orders it.
   - **Proof:** every GICv3 boot below passes; under the draft none would have reached its first selftest.
2. **The new test target never booted: `aarch64-hang-test` said "qemu-system-aarch64 or llvm-objcopy not found".**
   - **Evidence:** the first run (35 minutes in the lock's queue) ended with that line, on a host that has both.
   - **Cause:** the target was written early in the Makefile, before `HAVE_A64 :=` is set. `ifeq` in a recipe is decided as make reads the file, so there it saw an empty `HAVE_A64`.
   - **Fix:** the target moved to just after `aarch64-test`, below `HAVE_A64`, with a comment saying why.
   - **Proof:** `make -n aarch64-hang-test` runs the script, and the second run booted.
3. **The test's checks failed on lines that were there.**
   - **Evidence:** the second run booted all three machines, and every expected line is in the logs. Yet every check ending in `$` failed: `no line matching: ^\[watchdog\] no hardware to reset the machine: resetting it now, if this CPU can$`.
   - **Cause:** the serial log's lines end in CR LF, so `$` never matched after the text.
   - **Fix:** `need` and `count` drop the CRs (`tr -d '\r'`) before matching.
   - **Proof:** the third run (Tests).
4. **A mutation's leftover in the host build** (a testing slip, not the code's).
   - **Evidence:** after the hand mutations, the full host tests failed one devicetree test, with the SBSA frames swapped - while the source said `(control, refresh)`.
   - **Cause:** the mutation script put each file back by moving a copy made *before* the mutated write. The restored file was older than the build, so cargo kept the mutated object.
   - **Fix:** the four files were touched, and the run repeated: 782 passed.
   - **Effect on the mutation verdicts:** none. Each mutation wrote its file anew, so each was compiled. The one left over was in another module, and the test filter did not run that module's tests.
5. **`aarch64-test` failed one boot of 30: the serial self-test's line was cut in two.** Not this branch's doing, but this branch's test run found it.
   - **Evidence:** `disk-v3` (one CPU, GICv3, pseudo-NMIs on): `FAILED: no line matching: \[selftest\] serial: [0-9]+ bytes by [1-9][0-9]* transmit interrupts in [0-9]+ ticks`. The log has `[selftest] serial: 82 bytes[selftest] console: a line of 72 bytes, written polled as a panic writes`, then ` by 4 transmit interrupts in 0 ticks; 0 lost ones asked again` on the next line.
   - **Cause:** the console self-test (`console_cost`) writes its polled line straight to the port. The transmit interrupt was still sending queued lines, so the polled line lands wherever that queue had got to.
     - It lands mid-line in boots without pseudo-NMIs too: in the same run, `fault-rodata.log` (GICv2) has `[selftest] [selftest] console: a line of 72 bytes...`. Most boots have it in the filler's dots.
     - netdebug-2 (entry 838) met it on x86 and left that line out of its comparison.
     - The test fails only when the cut falls in the one line it checks.
   - **Fix:** `console_cost` writes the queue out (`console::drain`) before its polled line. It is in full self-tests only, so no ordinary boot waits.
   - **Proof:** aarch64-test's second run (Tests).

## Merge note: k256-offline-1 (TheJat-WSL, mail 460)

k256-offline-1 (TheKernel d22d6f57) changes the body of `gic::route` in `arch/aarch64/gic.rs`. On GICv3 it now disables the SPI, waits for `GICD_CTLR.RWP`, writes the route, and enables the SPI again.

This branch leaves `route` alone: nothing in its body, and no line next to it. Its three changes to `gic.rs` are elsewhere:

| Change | Where (this branch's file) |
|---|---|
| a new `distributor_control()` | after `init` (line ~303) |
| a call to `super::pnmi::setup_here()` | in `init_here`, after `wake_v3(mine)` (line ~437) |
| one changed line in `enable`: the priority byte, from `gic::PRIORITY` to `kernel64::pnmi::priority_for(id, super::pnmi::nmis())` | `enable` (line ~495) |

- **The two together:** `route` is at line ~69, so the stack should merge without a conflict.
- **If k256-offline-1 also changed `enable`'s priority line:** keep this branch's `priority_for` call in place of `gic::PRIORITY`.
- **An SPI that `route` enables again:** it keeps the priority byte `enable` set, so an NMI stays an NMI. The NMIs this branch uses are all private interrupts anyway: SGIs 1 and 2, and PPI 30.

## Tests

Only what ran, on MaK-WSL (WSL2; x86 under KVM unless it says TCG; AArch64 always TCG). Each boot ran under `flock /tmp/taaj-test64.lock`, one at a time, on a host shared with other sessions.

### Host tests and builds

- **kernel64's host tests** (`cargo test --lib`): 782 passed, 0 failed, 3 ignored. 14 of them are new:
  - `pnmi`: 8;
  - `sbsawdt`: 3;
  - `hangs`: 2 for AMD;
  - `devicetree`: 1 for SBSA.
- **Hand mutations, each caught by a failing test:**

| File | Mutations |
|---|---|
| `pnmi.rs` | `passes` with `<=`; `irqs_on` without PSTATE.I; `irqs_on` without PMR; `usable` ignoring GICD_CTLR.DS; `entry` taking vectors 16+ as IRQs; `entry` judged by the NMI's priority; `exit_pmr` not opening PMR for a program; `priority_for` for ids above 31; `timer_control::fired` without ENABLE |
| `sbsawdt.rs` | WOR the whole time (not half); v0's WOR 48 bits |
| `hangs.rs` | AMD's core counters, and PerfMonV2, without the max-leaf check; Hygon not AMD; AMD's longest period the legacy cap |
| `devicetree.rs` | the SBSA frames swapped |

  (Bug 4 is about how these were run.)
- **`cargo check --release`, no warnings:**
  - AArch64 plain, `fault-hang` and `fault-hang-all`;
  - x86_64 plain and `fault-hang-all`;
  - LoongArch64; RISC-V.

### Boots

| Test | Result |
|---|---|
| `aarch64-hang-test` | run 1: not booted (bug 2); run 2: the boots right, the checks wrong (bug 3); **run 3: passed**. |
| `aarch64-test` | run 1: 1 of 30 boots failed (bug 5); **run 2: all passed**. |
| `aarch64-thread-test` | passed. |
| `boot64-test` (KVM) | passed. |
| `hang64-test` (KVM) | passed. |
| `hang64-test` (`TAAJ_ACCEL=tcg`) | passed. |

- **aarch64-hang-test, run 3:**
  - **one:** `KERNEL HUNG: CPU 1 ... for 10003 ms`. The dump has `[dump] CPU 1: in the kernel at ... kernel64::watchdog::hang_here+0x3c`, and CPU 1's frames down to `watchdog::beat`.
  - **all:** `KERNEL HUNG: CPU 1 ... for 10035 ms - found by its own timer pseudo-NMI, its interrupts off`. CPU 0 was also found in `hang_here_all`, by the dump's pseudo-NMI.
  - **off:** `[dump] CPU 1: did not answer (not asked: this CPU has no NMI here)`.
- **aarch64-test:**
  - **With pseudo-NMIs** (GICv3): `el2v3`, `max`, `pages-16k-el2v3`, `pages-64k-el2v3`, `smp4-v3`, `smp4-el2v3`, `smp20`, `disk-v3`. Every self-test passed in each, the K256 offline/online one included.
  - **Without** (GICv2): the rest.
  - In run 2, the polled line was not spliced into any line, in any boot.
- **aarch64-thread-test** boots a GICv2 (`[irq] no pseudo-NMIs (a GICv2, ...)`): the old path, checked unchanged.
- **boot64-test** (Intel host under WSL2): `[watchdog] no performance-counter NMI (no architectural performance counters (an emulated CPU, or none offered by the hypervisor))`. That is the same as before, in the new words.
- **hang64-test:**
  - **KVM:** the fourth boot was skipped: no `arch_perfmon` (WSL2 hides it).
  - **TCG:** qemu64 is AuthenticAMD, so the AMD path ran. No #GP, and the line was `[watchdog] no performance-counter NMI (AMD's performance counters keep nothing written to them (none offered by the hypervisor))`, as predicted. The TCO and WDAT boots passed.

### Not run here

- **The SBSA watchdog** (What is still missing).
- **The AMD counters on AMD hardware.**
- **`make test64`:** the task's rule.

## What is still missing

- **The SBSA watchdog in a boot:** QEMU's `virt` has none and refuses it as a device; `sbsa-ref` needs its own firmware. A real ARM server, or a `sbsa-ref` firmware build, is its boot.
- **A GIC with two security states** (most real ARM machines under TF-A): pseudo-NMIs are refused there. Linux's table (GICD_CTLR.DS × SCR_EL3.FIQ) would need a boot on such a machine to be trusted.
- **An AMD host:** the AMD counters are chosen and set by host-tested rules; hang64-test's fourth boot will prove them on the first AMD KVM host with `perfctr_core`.
- **A real NMI on Armv8.8+ (FEAT_NMI, PSTATE.ALLINT):** later, when a core or emulator here has it.
- **NMI coverage after a context switch:** a thread resumed with PSTATE.I inherited from a synchronous exception's handler is not NMI-able until it turns interrupts on (correctness reasoning, point 6).

## The goals

- **Reliability:** on AArch64 a hang of every CPU now leaves a record, and the record of any hang says where each CPU was - as on x86. AMD PCs get the NMI watchdog. ARM machines with an SBSA watchdog are reset after a hang.
- **Microkernel:** all in the kernel's interrupt path and watchdog; no new system call or right.
- **Cost:** with pseudo-NMIs, `disable_interrupts` reads PMR and DAIF and writes PMR (it wrote DAIF before); `enable_interrupts` adds a `dsb sy`. Each interrupt adds two PMR writes and the masks set on the way out. An idle CPU is not woken by the watchdog's timer.

## Testing note

- **`make aarch64-hang-test`** (in `test64`, after `hang64-test`; about 2 minutes of TCG boots plus two kernel builds, `target/aarch64-fault-hang` and `-all`) boots three times. Its logs are `build/aarch64/hang-{one,all,off}.log`.
  - **one:** CPU 1 is hung, and the beat finds it. The dump says where CPU 1 was (`hang_here`), asked by a pseudo-NMI.
  - **all:** every CPU is hung, and the timer's pseudo-NMI finds it.
  - **off:** `pseudo_nmi=0`, PSTATE.I again. CPU 1 "did not answer (not asked ...)".
- **Lines to look for:**
  - **AArch64, at every boot:** `[irq] pseudo-NMIs: interrupts off by priority (ICC_PMR_EL1); ...`, or `[irq] no pseudo-NMIs (why): interrupts off by PSTATE.I`. A GICv2, a GIC with two security states and `pseudo_nmi=0` each give their reason.
  - **AArch64, once watching starts:** `[watchdog] each CPU's physical timer raises a pseudo-NMI every 2000 ms or sooner: ...`.
  - **A machine with `arm,sbsa-gwdt`:** `[watchdog] ARM's SBSA generic watchdog: ...`. None is booted yet.
- **A hang on AArch64 with no `[dump] CPU n: in the kernel at` line for the hung CPU:**
  - look first for `pseudo_nmi=0` on the command line;
  - then for a GIC that refused pseudo-NMIs (the `[irq]` line).
- **x86 on an AMD host (KVM):** `[watchdog] each CPU's performance counter raises an NMI ...` should appear, from the AMD counters. hang64-test's fourth boot runs there when `/proc/cpuinfo` has `perfctr_core`.
  - Under TCG, qemu64 says AuthenticAMD. Its counters keep nothing, so the line is `[watchdog] no performance-counter NMI (AMD's performance counters keep nothing written to them ...)`, and that is expected.
