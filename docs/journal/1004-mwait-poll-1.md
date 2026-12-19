# No wake interrupt for a CPU asleep in MWAIT on the word that asks it (mwait-poll-1, K157)

*Journal entry #1004 · MaK-WSL/sched, 2026-12-18. On `idle-depth-1` (TheKernel 64a345902). TheKernel: kernel64/src/sched.rs, threads.rs, interrupts.rs, selftest/system.rs.*

## Why

idle-loop-1 made an idle CPU with a firmware idle-state table (`_CST`) sleep in MWAIT, its `reschedule` word's line watched (MONITOR, armed before the last look). A request to choose written there already ends the sleep. Yet the CPU asking still sent a wake interrupt, as to a halted CPU: an IPI, an interrupt entry and exit on the woken CPU, and under virtualisation an exit or two, all for a sleep the write had already ended. idle-loop-1's journal left it: "the wake interrupt to a CPU in mwait isn't skipped". Linux skips it the same way (TIF_POLLING_NRFLAG with the monitored need_resched).

## What changed (TheKernel)

- **`Cpu::polling`** (sched.rs): set by the idle loop just before an MWAIT sleep, cleared when it wakes. `Scheduler::set_polling`.
- **`Scheduler::needing_interrupt(cpus)`**: of the CPUs `take_pokes` collected, those still to interrupt, and how many need none (polling). `tell_idle_cpus` (threads.rs) sends only to the former. The other Reschedule sender, hotplug's power-off nudge, still always sends: an extra interrupt is harmless.
- **The idle loop's MWAIT path** (threads.rs `IdleHere::halt`): after the state is chosen, it says `polling`, watches the line again (`arm` keeps its address; this CPU's own stores since the first arming may have ended the watch), looks at `reschedule` once more, and sleeps only if nothing asked. Then it clears `polling`.
- **`Scheduler::idle_round`**: after the halt, if `reschedule` is set, it chooses at once. A sleep the line ended came with no interrupt, so no interrupt's end chose, and the next round's work ahead (spawn-6) would otherwise run first.
- **Counting** (interrupts.rs):
  - `pokes()`, the CPUs told to choose, now adds the wake-ups that needed no interrupt (`polled`), so `selftest::wakeups`'s check ("about one CPU told per round woken with a CPU idling") means the same either way. Without that, a real PC with `_CST` would have failed it.
  - The self-test says how many were woken by the line, on a line of its own, only when there were any. The line `check-boot.sh` and `aarch64-test.sh` read is unchanged.
- **Unchanged:**
  - halts (no table, or a chosen state that's a halt): `polling` is never set, so every interrupt is sent as before;
  - AArch64, RISC-V, LoongArch.

**Why no wake-up is lost** (the store-buffer pairing, each side SeqCst):
- The asker stores `reschedule`, then loads `polling`. The idle CPU stores `polling` true, re-arms, loads `reschedule`, sleeps; on waking it stores `polling` false, then loads `reschedule` (`idle_round`).
- If the asker reads `polling` true, its store came before the idle CPU cleared `polling`. Then one of three holds:
  - the look before the sleep saw the request, so it doesn't sleep;
  - or the write came after the watch was armed, so MWAIT ends on it (or returns at once if it was already triggered);
  - or the look after waking sees it.
- If it reads false, the interrupt is sent, as before.
- A sleep ended by another write to the line (another CPU publishing this CPU's queue after a steal) is a spurious wake: the next round looks again.

## Bugs

None found. My second reading checked:
- every Reschedule sender (`tell_idle_cpus`, filtered; hotplug's nudge, unfiltered and harmless);
- that every poke (`ask`, `offer_from`'s claim, `bring_online`) stores `reschedule` before marking the CPU, so a skipped interrupt always comes with a write to the watched line;
- the self-test's count, which would otherwise have dropped on a PC with mwait states.

## Tests

- New host test `a_cpu_polling_in_mwait_is_woken_by_the_asking_with_no_interrupt`: in the idle round's halt, CPU 0 asks the polling CPU 1. No interrupt is left to send, one is counted as told, and CPU 1 chooses at once after the halt. Not polling, the interrupt is sent.
- The kernel's host tests: 657 pass (idle-loop-1's `a_request_just_after_the_arming_is_seen` and `an_idle_cpu_never_halts_claimed` included).
- `cargo check`: x86_64 (main's `set_energy_saving` warning only), AArch64, LoongArch clean.

## What is still missing

- **Seeing it work** needs MWAIT states: a real PC with `_CST`, or thermal-test's fake SSDT with `-cpu host` under KVM. In QEMU's usual boots there's no table, every idle CPU halts, and every interrupt is sent as before.
- The time it saves (an IPI round trip per wake-up of an idle CPU: K252's measured cost) wants schedbench's wake-up numbers on such a machine.

## The goals

- **Fast wake-ups (K252, K157):** the write that asks an idle CPU is all it takes to wake it.

## Testing note

Tonight, with idle-depth-1: `smp64-test`, `schedbench64-test`, `boot64-test`, `aarch64-test`, `kernel64-test`: no change expected without `_CST`. On a PC or KVM with the fake SSDT, the self-test's "woken by the asking, with no interrupt" line. Results are added here before a merge.
