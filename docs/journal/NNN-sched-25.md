# An offline CPU switched off by the firmware, and started again (sched-25, K256's rest on AArch64)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `sched-24` (CPUs offline and back in the scheduler), which is on Track C's `k79-a64-its-1`. TheKernel: branch `sched-25`. Merge after `sched-24`. The coordinator's conditions are below, each with where it is kept.*

## Why

`sched-24` took a CPU offline in the scheduler: drained, offered nothing, its interrupts moved. But the CPU stayed on, idling with its ticks stopped. On AArch64 the firmware can switch a CPU off (PSCI's CPU_OFF), and that is what offline is for on a real machine: power and heat. This entry does that, and starts the CPU again when it is brought back.

The search first, every branch of both repositories (`CPU_OFF`, `hotplug`, `offline`, `K256`, `psci`): only CPU_ON (starting CPUs at boot), SYSTEM_OFF and SYSTEM_RESET exist. Nothing switches a single CPU off. Moving the PC's message interrupts off an offline CPU belongs to Track C's devices lane, so it is not here.

**The coordinator's conditions, and where each is kept:**

1. **CPU_OFF is called by the leaving CPU itself,** and only after:
   - its queue is empty (`Scheduler::offline`; checked again in `power_off_here`: offline, and running its idle thread);
   - its interrupts are moved (`gic::cpu_leaving`, called by `cpu_offline` before the CPU is asked);
   - its timer is stopped (`timer::off_here`: no ticks, and the timer disabled);
   - its IRQs are masked (`disable_interrupts`, with its side of the GIC off as well: `gic::interface_off`).
2. **Nobody sends an IPI or a TLB shootdown that waits for an answer from an offline CPU:**
   - `hotplug::Cpus::to_ask` leaves out every CPU that is `Off`. The PC's TLB shootdowns (`tlb.rs`, both) ask only those, and `tell_idle_cpus` pokes none that is off.
   - Host-tested: `a_shootdown_waits_for_no_cpu_that_is_off`.
   - On AArch64 a TLB flush is broadcast by the instruction (`tlbi ...is`) and waits for no answer. A CPU that is off is outside the shared domain, and it starts again with its TLB emptied (`tlbi vmalle1` in `secondary_start`).
3. **Bringing it back re-runs the whole per-CPU start:**
   - `power_on` → CPU_ON → `secondary_start` (its tables, `TPIDR_EL1`, its stack) → `secondary_main`: vectors, PAN, the low half off, `gic::init_here` (the redistributor woken, the CPU interface, LPIs and its ITS collection, its lines home), the timer, the software interrupts, the speculation state.
   - CPU_ON's answers are handled (`psci::on_again`, host-tested):
     - ON_PENDING: wait for it to arrive, as for a start.
     - ALREADY_ON: its CPU_OFF has not finished. Wait until AFFINITY_INFO says off, then ask again, three times at most.
     - Anything else is a refusal, and the CPU stays off.
4. **No CPU_OFF, or DENIED:**
   - The CPU puts back its GIC interface and its timer.
   - It says why: `[smp] CPU n: the firmware would not switch it off (Denied): it idles offline (K256)`.
   - It idles offline, as on the PC.

## What was done

**`kernel64::psci` (host-tested):**
- `CPU_OFF` (0x8400_0002) and `AFFINITY_INFO` (0xC400_0004, the 64-bit form).
- `cpu_off_refusal`: any answer is a refusal, since a CPU_OFF that works does not return.
- `affinity_info` gives `Power::{On, Off, OnPending}` or an error.
- `on_again` gives `OnAgain::{Starting, Pending, NotOffYet, Refused}`.

**`kernel64::hotplug` (new, host-tested):** each CPU's state, moved one compare-and-swap step at a time:
- `Online → Leaving → PoweringOff → Off`, or `Leaving → Idling` (no way to switch it off, or refused);
- `Off/Idling → Coming → Online` (or back to `Off` if it would not start).

Two takers of the same CPU are refused (`Busy`), and so is a bring-back while it is still leaving. Only `Off` answers nobody, and the CPU sets that itself, masked, just before CPU_OFF. `to_ask(candidates, me)` gives the CPUs to interrupt and wait for. `CpuSet::difference` is new.

**`threads.rs`:**
- **`cpu_offline`:**
  1. Takes the hotplug state, then the scheduler's `offline` (from `sched-24`). If the scheduler refuses, the state is undone.
  2. Waits for the CPU to idle, then calls `arch::cpu_leaving`.
  3. Where it can (`arch::can_power_off`), asks the CPU to switch itself off: `PoweringOff`, plus a poke to wake it from its wait.
  4. Waits up to 200 ticks, then confirms by the firmware (`arch::wait_until_off`, AFFINITY_INFO).
  5. Returns `Off` or `Idling`.
- **`idle_loop`:** a CPU asked to switch off does it at its next look (`power_off_here`). It checks it is offline and running its idle thread; masks; calls `arch::cpu_quiet` (timer and GIC interface off); says `Off`; points `ACTIVE_ROOT` at the kernel's tables; then `arch::power_off`. If that returns, all is undone and logged.
- **`cpu_online`:** a CPU that was `Off` is started again by `arch::power_on`, whose start brings its lines home. One that was `Idling` gets `cpu_back`. Then the scheduler's `bring_online`.

**AArch64 (`arch/aarch64/smp.rs`, `gic.rs`, `timer.rs`, `spec.rs`):**
- **What a start again needs is kept from the first start:**
  - each CPU's stack top (`STACK_TOPS`): its idle thread's stack, which nothing uses while it is off;
  - the firmware's instruction, the entry point, and `START`'s physical address.
- **`power_on`:**
  - one start at a time (`STARTING_ONE`: `START` and `STATE` are for one);
  - `START` filled with that CPU's stack and number, and cleaned to the point of coherency (`clean_start`, `dc civac`). A CPU with its MMU off does not look in the caches; QEMU has none, a real machine does. Boot's starts are cleaned too now.
  - CPU_ON and its answers as above, then the same `STATE` hand-shake as at boot. It then waits for `BACK`, set once the CPU's timer and software interrupts are on again.
- **`secondary_main`:** a CPU that has been up before (`UP_BEFORE`) says `[smp] CPU n awake again (K256)`, skips the boot's count and the wait for `release`, and goes to `come_back`. That resets the speculation workaround's last process (`spec::cpu_started_again`), starts the timer, enables the two software interrupts, sets `BACK`, and becomes its idle thread again (`run_idle`, from the top of the same stack).
- **`gic::interface_off/on`:** v2's CPU interface control register; v3's `ICC_IGRPEN1_EL1`. `timer::off_here/on_here`.

**x86-64:** `can_power_off` is false. An offline PC CPU idles, as in `sched-24`, and answers interrupts, so it stays in the shootdown set. Switching it off (INIT, then SIPI again to bring it back) is not built.

**The boot self-test** (`offline_and_back`, from `sched-24`):
- it now says how the CPU went: `switched off by the firmware (PSCI CPU_OFF) and started again`, or `idling offline (not switched off here)`;
- a second `cpu_offline` of the same CPU must be refused (`Busy`).

`aarch64-test.sh` now requires, on every boot with several CPUs:
- the switched-off wording (QEMU's `virt` firmware has CPU_OFF and AFFINITY_INFO);
- `[smp] CPU n awake again (K256)`.

## Bugs

None found in the host tests. None of this has booted yet: the AArch64 start-again path (its stack, the `STATE` hand-shake a second time, `init_here` run twice on one CPU) is proven only by the night's boots.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | One state load in the idle loop's look; one set difference in `tell_idle_cpus` and in each shootdown. Nothing per switch |
| Safe | Off only from the CPU itself, drained, masked, quiet; nobody waits for an answer from a CPU that is off; every step one compare-and-swap, so a second taker or an early bring-back is refused; a refusal or a lost start leaves a CPU in a known state, said in the log |
| Microkernel | The kernel's own business (which CPUs run); no new call for programs |
| Portable | The states and decisions are in the library, the same for both; the firmware calls are AArch64's; the PC says plainly that it idles instead |

## Not done

- **A call for programs**, with a capability, to take CPUs offline: no call number taken.
- **The PC:** switching an offline CPU off (INIT, then SIPI to start it again), and moving its MSI entries and I/O APIC lines away (Track C's lane).
- **GICv3 `GICR_WAKER.ProcessorSleep` before CPU_OFF:** not set. QEMU does not need it. A real GIC-600 whose redistributor loses power with its CPU would also need its LPI tables set up again; `its_cpu_up` skips a CPU whose collection is already mapped.
- **Sleepers on a CPU that is off:** woken by CPU 0's tick (it wakes every CPU's), up to one tick late, not by that CPU's own one-shot timer.
- **A start again that comes too late:** as at boot, the CPU halts where it arrives. `cpu_online` says why, and the CPU is kept `Off`. A later try gets ALREADY_ON, then AFFINITY_INFO says on, and the try is refused.

## Testing note

Host, in the day:
- `cargo test --lib` (kernel64):
  - `psci::tests::answers_of_cpu_off_affinity_info_and_on_again`;
  - `hotplug::tests::a_cpu_goes_off_and_comes_back_one_step_at_a_time`;
  - `hotplug::tests::a_refusal_leaves_it_idling_and_answering`;
  - `hotplug::tests::a_shootdown_waits_for_no_cpu_that_is_off`;
  - `sched-24`'s six offline tests, again.
- `make kernel64-test`: passed, 1583 tests (the kernel library 347).
- `cargo build --release` (x86-64) and `cargo check --target aarch64-unknown-none`: no warnings. Clippy on both: nothing new on the lines changed; the two in `tlb.rs` were there before.

**Boot tests for the night:**
- `aarch64-test` (2 and 4 CPUs, GICv2) and `aarch64-its-test` (GICv3 and the ITS):
  - `[selftest] CPU n taken offline and back (K256): switched off by the firmware (PSCI CPU_OFF) and started again`;
  - `[smp] CPU n awake again (K256)`;
  - and no `[irq] ITS: CPU n takes no LPIs` after it.
- `smp64-test` and every x86-64 boot with several CPUs: `... (K256): idling offline (not switched off here)`.
- Under KVM and TCG on x86. AArch64 is always emulated here.
