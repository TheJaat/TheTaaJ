# Each CPU's speed chosen from its load (perf-loop-1, K157's P-states, step 2: the scheduler's half)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On Track C's `pss-2` (TheKernel `pss-2`, 7ce641a), which hands the kernel the checked table (`perf::TABLE`) and keeps each CPU's time at each speed (`perf::RESIDENCY`). The design is in `NNN-pss-1.md` ("Step 2's design"), with my review's five changes (mailbox 109). Merge after `pss-2`.*

## What was asked

The coordinator, after Track C pushed `pss-2`: build the scheduler's half on it.
- Per-CPU busy nanoseconds, counted in `threads::charge`.
- `perf::choose`, using the 1.25 × the current speed rule, host-tested.
- A window of at most 100 ms.
- The boost when an interactive thread is chosen.
- `wrmsr` only when the speed changes.
- `try_read` returning None means no change.

Searched first (mailbox 118): no earlier governor or `perf::choose` on any branch, only `pss-1` and `pss-2`.

## What was done

- **The governor** (`kernel64/src/perf/governor.rs`, new, re-exported as `perf::{choose, Policy, Change, GOVERNOR}`). It is a file of its own beside Track C's `perf.rs`, which only gains the `mod` line.
  - **`choose(busy, current, entries, limit, policy)`** (pure, host-tested):
    - The target is 1.25 × the speed the CPU ran at (`current`) × its busy share (out of 1024). The pick is the slowest entry at least as fast as the target, within `[limit, last]`. If no entry is that fast, it takes the fastest allowed.
    - If `current` is not known (NONE, or past the table), it is taken as `limit`, where firmware usually leaves a CPU.
    - Policies: `Performance` always takes the fastest allowed; `Balanced` uses the rule; `Saver` uses the rule, never faster than the middle of `[limit, last]`, rounded toward the slower.
    - The policy comes from the profile in force (`energies::profile()`, a new accessor in Track C's `energies.rs`). So `profile` and thermal-1's passive cooling, which holds saver, need no call of their own.
  - **`window_ns(entries)`**: 1000 × the longest transition latency, at least 10 ms, at most 100 ms (review point 5).
  - **`Governor`**, one row per CPU, only ever touched by that CPU with interrupts off:
    - busy nanoseconds since boot;
    - the entry last written, and the table version it belongs to;
    - the window's start, the busy count then, and the window's length;
    - `boosted_until`, and the boost request.

    It has three entry points:
    - **`due(cpu, now)`**: a few loads, so a tick reads the table only when a choice can be made.
    - **`decide(cpu, now, table, policy) -> Option<Change>`**:
      - A table of `None` (a write in progress) changes nothing and does not use up the window.
      - A new version starts a fresh window and forgets the old index (`Change::Stop`, so the residency counts no entry until the next choice).
      - An empty table stops the kernel choosing.
      - A boost goes to the fastest allowed entry at once and holds it for one window.
      - Otherwise there is at most one choice per window, and `Change::To { index, control }` only when the index changes.
    - **`busy(cpu, ns)`** and **`boost(cpu)`**: called by the scheduler.
- **The load** (`threads::charge`): `GOVERNOR.busy(cpu, ran)` unless the CPU is running its idle thread (`policy.idling(cpu)`, exact on the CPU itself). It is time, not ticks (review point 1): exact at switches, and it keeps working while K72 has stopped an idle CPU's ticks.
- **Where it runs** (`threads::choose_speed`, review point 3):
  - At every tick (`on_tick`, `on_tick_elsewhere`), after `charge`, with the same `now`.
  - In `schedule_as` when the CPU leaves its idle thread. That is where a boost is taken, and where a window that ran out while the CPU slept without ticks is closed.
  - It reads `TABLE.version()` before `try_read`. A table published in between is then seen as new at the next look; an old table is never taken for a new one.
- **The boost** (`sched.rs`'s `switch_to`): when the thread leaving is the idle thread and the chosen thread's running priority is at most `abi::sched::INTERACTIVE`, `GOVERNOR.boost(cpu)` is called.
  - Running priority means its own priority, or one lent to it.
  - `INTERACTIVE` (-5) is new in `abi::sched`, and init's `INTERACTIVE_PRIORITY` now uses it, so there is one number in one place.
  - This fires on the choice, not the wake-up (review point 4): a woken thread that another CPU takes boosts that CPU.
  - **Not for a periodic waker** (the coordinator, after the first push): the sound services run at the interactive priority and wake every 5-50 ms. A boost per period would hold the CPU at full speed while sound plays, and defeat saver on battery.
    - The rule: a thread chosen out of idle again within `BOOST_GUARD_NS` (100 ms, the longest window) of its last time does not boost. Every such choice restarts the guard, so a thread that keeps waking never boosts again until it has been quiet for a whole guard.
    - Key presses in a quiet spell are further apart than that, and still boost. The sound services keep their priority; only their first wake-up after a quiet spell boosts.
    - Where it is kept: `perf::governor::Recent`, 64 slots of (thread, time), with a thread's number picking its slot. Two threads sharing a slot overwrite each other, so the worst case is a boost too many, never a missed rule.
    - The scheduler has no clock, so `switch_to` only leaves the thread's number (`ask_boost`). `choose_speed` judges it with its `now` (`take_asked`), right after the choice.
    - The coordinator's other suggestion was to boost only for a wake by an input event or a window or terminal message. The kernel does not know what a message means, so that would need a mark on the channel. The time rule needs none.
- **The write** (`arch::energy::set_perf_ctl`):
  - **x86:** read IA32_PERF_CTL (0x199), replace bits 15:0 with the table's control value, and write it back. The rest of the MSR (bit 32, turbo disengage) is kept as the firmware left it, as Linux's acpi-cpufreq does.
  - **AArch64:** nothing, since no table is ever taken there.

  `RESIDENCY.switched(cpu, index, now)` follows each write.
- Where there is no table, nothing runs past `due`'s loads, except one table read per window. That covers QEMU and KVM (no EIST, or a hypervisor), HWP (refused in pss-2, so the CPU chooses), and AArch64.

## Bugs

None found in this step. One of my own test expectations was wrong, and the code was right: at 80 % busy at turbo, the share is 819/1024 after rounding down. The target is then 2600 MHz, so the CPU leaves turbo. Only at 81 % does it stay. The test now says both.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A key press is handled at the fastest allowed speed (the boost), not after the windows the rule takes to climb. A busy CPU climbs by the rule each window: 800 → 1400 → 2000 → 2600 → turbo in 40 ms on a Skylake-like table (host test). The cost is a few loads per tick, one relaxed add per switch, and one `wrmsr` per change, at most one per window: about 0.1 % of a CPU at worst |
| Safe | Only values from the checked table are written. The scheduler never waits on the table's writer. All the choices are host-tested |
| Microkernel | ACPI stays in power. The kernel chooses by load and policy only, as with the idle states |
| Portable | AArch64 is unchanged (no table). CPPC is a later step |

## Not done

- **Frequency invariance** (APERF/MPERF, CPUID.6:ECX.0): the load is plain busy time at the speed the CPU ran, so the rule uses the current speed. Scaling the load would let the rule jump straight to the right speed, not one step of 1.25 at a time from the bottom.
- **A boost marked by the waker** (an input event, a window or terminal message), if the time rule ever proves too coarse: a mark on the channel, a later step.
- **SW_ALL and SW_ANY `_PSD` domains, per-CPU tables:** Track C's later step. The governor's rows are per CPU already.
- **ENERGY_INFO's residency words:** Track C's (`IDLE_VERSION` 2).

## Testing note

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 371 passed, 8 of them new, in `perf::governor`:
  - `a_periodic_waker_never_holds_the_boost`: an INTERACTIVE thread woken every 10 ms for a second, 0.5 ms of work each time, under saver.
    - Only its first wake-up boosts, there are at most 3 writes, and at most 20 ms of the second is spent above the slowest speed.
    - A 50 ms period is inside the guard too, and each wake-up restarts it.
    - A key press after a quiet spell boosts; the same thread again at once does not; another thread is its own.
    - Two threads sharing a slot give a boost too many, never one too few.
  - `the_target_is_a_quarter_over_what_was_used_at_the_speed_it_ran`: idle, fully busy at the slowest (one step up), half busy, fully busy, 80 % and 81 % at turbo, an unknown current entry, and a share over 1024.
  - `the_limit_and_the_policies_bound_the_choice`: `_PPC`, a limit past the end, performance, saver's middle (two entries and one), no table, and each profile's policy.
  - `the_window_is_ten_to_a_hundred_milliseconds`, with `share`'s edges.
  - `one_change_per_window_and_only_when_it_changes`: the climb from 800 MHz to turbo, no write when nothing changed, and the rows per CPU.
  - `a_table_being_written_changes_nothing`: None leaves the window to the next look.
  - `the_boost_goes_to_the_fastest_allowed_for_one_window`: at once, to `_PPC`'s entry and not turbo, held for the window, then the rule; saver's boost goes to saver's fastest.
  - `a_new_table_starts_again_and_none_stops`: Notify 0x80's lower limit, a boost on a new table, and a table taken away (once).

  Track C's `perf::tests` (6) still pass.
- `cargo check --release` of the kernel, x86_64 and AArch64: clean.
- `cargo check --release --bin init` (user): clean.

**Boot tests for the night:**
- QEMU and KVM have no EIST (and under KVM, a hypervisor), so no table is taken and the governor does nothing past `due`. Every boot should be as before. Run `thermal64-test`, `smp64-test`, `schedbench64-test` and `audio64-test` (the interactive boost path, never taken without a table).
- `aarch64-test`, `aarch64-smp-test`: unchanged.
- The real test is a real Intel PC without HWP (K1). `energy` should show time at several speeds, with the speed climbing under `cprimes` and falling back when idle.
