# The idle loop enters the power service's idle states (idle-loop-1, K157 step 2, the scheduler's half)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `idle-states-1` (Track C's half: the call, the checked table) with `sched-13` merged in, for `idle_round`. Merge after both.*

## What was asked

The coordinator, after Track C pushed `idle-states-1`: build the idle loop's half on it.
- The monitor is armed before the last look.
- The wake-up interrupt to an idle CPU (the IPI) is kept.
- The reschedule flag gets a cache line of its own.
- The idle time comes from K72.
- The choice of state is a host-tested function.
- The halt is unchanged with no table, and on AArch64.

Then, agreed with the coordinator: the idle loop must never spin on a writer of the table, so a non-spinning `try_read` is added to Track C's module. This follows my review of the design (mailbox 96), whose six changes are in `cst-1`'s journal.

## What was done

- **`reschedule` on a cache line of its own** (`sched.rs`, `OwnLine<AtomicBool>`, 64-byte aligned). The other fields of `sched::Cpu` (`head`, `waiting`, `floor_*`, `running_key`) change at every offer, from every CPU. On the same line, each change would wake an mwait for nothing.
- **`IdleCpu::arm(watch)`**, a new step of the idle loop's mechanism, by default nothing. `idle_round` calls it with interrupts masked, after the fence and before the last look, with this CPU's `reschedule`:
  - a request written after the arming ends the sleep (the monitor sees it);
  - a request written before it is seen by the look.

  Armed after the look, a request between the two would be slept through. The poke IPI still comes with every request, and a pending interrupt ends mwait (ECX bit 0), so the order is right without relying on the IPI.
- **The table is read without waiting** (`idle::Published::try_read`, added to Track C's `idle.rs`). It reads once and gives None if a writer is at it. Then the loop halts as with no table and reads again at its next round. With interrupts masked, a spin on a writer preempted half way could last until the writer ran again. Said in both journals.
- **The choice** (`idle::choose(entries, idle_us, cap_us)`, pure, host-tested): the deepest entry (the table is in order of depth, `check`) whose target residency fits the time to this CPU's timer, and whose exit latency is at most `IDLE_LATENCY_MAX_US`, 200 µs. None means a halt.
- **The time** (`arch::time_to_timer_us`, x86): what this CPU's timer is set for (`ARMED`) after K72 has armed it.
  - That is its first sleeper's time, or its next tick: CPU 0 never stops its ticks, so it waits at most 10 ms.
  - u64::MAX if neither, so an idle CPU with no sleepers takes the deepest allowed state.
- **The mechanism** (`threads.rs`'s `IdleHere`, x86):
  - `arm` reads the table, and runs `monitor` on `reschedule` if the table has an mwait state.
  - `halt` chooses. For an mwait state it runs `mwait` with interrupts masked and ECX bit 0, and interrupts are let in after (the trait's AArch64-like case). For a halt state, or no choice, it runs `sti; hlt` as before.
- **Counters:** per CPU and per state, how often each state was chosen and the TSC's steps spent in mwait. They are timed with interrupts still masked, so the sleep alone is counted (`threads::idle_states_on`).
- **Unchanged:** with no table, AArch64 (`wfi`), and every halt state.

## Bugs

None found. The spin in `Published::read`, which a masked idle CPU could not afford, was found in review, before any idle loop called it.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A wake-up costs the chosen state's exit latency at most, capped at 200 µs. A state is taken only if the CPU stays in it long enough to pay for it. A write to `reschedule` wakes an mwait without the interrupt path |
| Safe | Only a table the kernel checked (`check`). The loop never waits on its writer. The order mask, arm, look, sleep is host-tested |
| Microkernel | ACPI stays in the power service. The kernel only takes the checked table and chooses by time |
| Portable | AArch64 unchanged (`wfi`). PSCI's CPU_SUSPEND is a later step |

## Not done

- **The counters in ENERGY_INFO**, for `top` and power: the counters are kept, and the ABI word is the next step (Track C's ABI file).
- **Skipping the IPI** for a CPU in mwait (Linux's polling flag): a later step, with its own race argument (`take_pokes`).
- **Real-time threads:** they wait up to the exit latency after their timer. To measure with `schedbench` under KVM `-cpu host`, at night. Later, halt only while a real-time thread sleeps on this CPU.
- **Placement** (K99) does not know an idle CPU's state yet.

## Testing note

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 375 passed, 5 of them new.
  - `idle::a_read_during_a_write_returns_none`.
  - `idle::try_read_never_sees_a_torn_table`: 200,000 reads against a writer alternating two tables.
  - `idle::the_deepest_state_that_fits_is_chosen`: a timer due now, a time shorter than C1's residency, the boundaries of C2 and C3, no timer, the latency cap, no table, and CPU 0's 10 ms.
  - `sched::a_request_just_after_the_arming_is_seen`: a model whose `arm` sets `reschedule` as another CPU would. The CPU chooses again and never halts.
  - `sched::reschedule_has_a_cache_line_of_its_own`.

  `an_idle_cpu_never_halts_claimed` (sched-13) still passes.
- `cargo check` of the kernel for x86_64 and AArch64: clean, apart from sched-13's own `set_energy_saving` warning.

**Boot tests for the night:**
- `thermal64-test` (Track C's boot 3, its fake `_CST` with C1 halt and C2 mwait 0x10) under KVM with `-cpu host`, once power sends the table (`idle-states-1`'s missing grant).
- `smp64-test`, `smp4-repeat.sh`, `protect64-test` (wake-ups between CPUs) and `schedbench64-test`: under TCG there is no MONITOR, so no table is taken and the idle loop halts as before. Under KVM `-cpu host`, with the table, mwait wake-ups.
- `aarch64-test`, `aarch64-smp-test`: unchanged (`wfi`).
