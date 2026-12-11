# CPUs taken offline and back while running (sched-24, K256's third part)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `k79-a64-its-1` (Track C's, which holds `k79-a64-spread-1` and is `main` up to entry 358 in both repositories), because its GIC hooks are what an AArch64 CPU going offline must call. TheKernel: branch `sched-24`. Merge after `k79-a64-spread-1` and `k79-a64-its-1`.*

## Why

K256 is "Hyper-threads, NUMA, CPUs offline" (the user, 2026-12-09, for later). Its row is in `docs/items/era-17.md` on the branches made after d02216e66, not yet on `main`. `sched-9` did its first part (an idle core before an idle sibling). This entry is the third part: **CPUs taken offline and back while the system runs.** The coordinator approved it as Track A's next item, and pointed at Track C's hooks: `gic::cpu_leaving`, `gic::cpu_back` and `gic::before_suspend` had nothing calling them.

The search first (`git log --all -i --grep` for `offline`, `K256`, `cpu_leaving`, `hotplug`, in both repositories): nothing took a CPU offline anywhere. Track C's `k79-a64-spread-1` keeps an `online` set in `kernel64::gic::Homes` and moves shared lines to the boot CPU while their home is away; `k79-a64-its-1` moves ITS events the same way (MOVI). Both wait for a caller. This entry is that caller.

## What was done

**The policy (`kernel64::sched`, host-tested):**
- Each CPU has an `offline` flag, set and cleared under that CPU's own lock.
- **`Scheduler::offline(cpu, from)`** takes a CPU offline:
  - **Refused** for CPU 0 (`Offline::KeepsTime`: it keeps the time, and `wake_sleepers` on it wakes every CPU's sleepers, so threads asleep on the leaving CPU are still woken), for a CPU not there (`NoSuchCpu`), for one already offline (`Already`), and for a CPU some thread may run on alone (`Pinned(id)`). The caller must widen that thread first; its affinity is never changed behind its back on purpose.
  - **Drains** the CPU's queue (`Queue::take_any`) under its lock, with the flag set in the same hold. Each thread drained is then enqueued again, its settings lock first (the lock order).
  - **Asks** the CPU to choose again if it runs anything but its idle thread; the poke goes through `take_pokes`, as for any offer.
- **`pick_next_as` on an offline CPU** goes to `leave_cpu`: the idle thread always. A thread still running there is queued on an online CPU after the lock is let go, its virtual time as it was. The mechanism's `leaving` flag (rule 1 in `threads.rs`) keeps another CPU from loading it before it is saved, as for any thread queued while it switches away.
- **Never offered, never queued while offline:**
  - `offer_from` and `home` pass offline CPUs over.
  - `home` with no online CPU allowed falls back to CPU 0, which never goes.
  - `enqueue` checks the flag again under the chosen CPU's lock and chooses again if it was set meanwhile. That closes the window between choosing a queue and pushing into it (the race hook `chosen`).
  - `enqueue_sync` (K192's call on the caller's CPU) returns false on an offline CPU, so the thread is queued as any wake-up.
- **`keep_runnable`:** a thread made, or given an affinity, naming only CPUs offline runs on every CPU online. This is Linux's "no longer affine". It happens only in a race with `offline`, which refuses a CPU some thread needs. It is applied in `add_in_group` (after the thread is in the directory) and in `set_affinity`, and by `offline` to every thread after its flag is set. Each of the two sees the other.
- **`bring_online(cpu)`** clears the flag. If work waits anywhere, it asks the CPU to choose. `online()` and `is_offline()` tell the rest.

**The mechanism (`threads.rs`):**
- **`cpu_offline(cpu)`:** the policy's `offline`, through `with` (so the poke is sent). If the caller is on that very CPU, it leaves at once (`preempt_if_needed`). It then waits, up to 100 ticks, for the CPU to idle, and then calls `arch::cpu_leaving(cpu)`.
- **`cpu_online(cpu)`:** `arch::cpu_back(cpu)` first, so interrupts go home before threads come; then the policy's `bring_online`.
- An offline CPU runs its idle loop as any idle CPU: its ticks stop (`stop_ticks_while_idle`), and it wakes only for interrupts.
- **`online_cpus()`:** the affinity calls (`ipc.rs`'s `cpus_there`) now refuse an affinity naming no CPU online, and report only CPUs online.

**The arch hooks:**
- **AArch64:** `arch::cpu_leaving` and `arch::cpu_back` are Track C's `gic::cpu_leaving` and `gic::cpu_back`. The CPU's shared lines go to the boot CPU (v2m), its ITS events are moved by MOVI and SYNC, and both come home after.
- **x86-64:** they do nothing yet, and say why. An offline PC CPU still takes the interrupts routed to it (MSI entries, I/O APIC lines). It hands any thread they make ready to an online CPU, since it is offered and queued none. Nothing is lost, but that CPU still wakes for them.

**The boot self-test (`selftest::system::offline_and_back`, after `smp`):**
1. CPU 0 is refused.
2. The last CPU is refused while a thread is kept to it alone.
3. With a spinning thread per CPU, the last CPU is taken offline. Then a second set of spinners runs for 50 ticks, and none of them may run on it.
4. The CPU is brought back, and one of them must run there within 200 ticks.

It prints `[selftest] CPU n taken offline and back (K256): ...`. `check-boot.sh` (x86-64's boots) and `aarch64-test.sh` (every AArch64 boot with more than one CPU) look for the line.

## Bugs

Two, both in my own new host tests on the way, none in the kernel's code:

1. **`a_cpu_going_offline_between_choice_and_push_gets_nothing` hung.**
   - Evidence: the test binary at 100% CPU for 3 minutes.
   - Cause: the race hook called all of `offline` inside `enqueue`, on the thread that holds thread 20's settings lock. `offline` takes every thread's settings lock in turn, so it spun on a lock its own thread held. On two real CPUs `offline` simply waits for the push to end, and drains it after.
   - Fix: the hook does `offline`'s first step only (the flag, under the CPU's lock), which is the window being tested.
   - Proof: the test passes, and the push goes elsewhere.
2. **`offline_and_back_while_threads_are_made_ready_on_every_cpu` failed: "CPU 1 runs 7 offline, unasked".**
   - Cause: the check was wrong. A CPU's thread may be taken offline (flag set, CPU asked) and brought back (flag cleared, the request already taken by its last choice) between any two of the test's steps. The "unasked" was a request already answered.
   - Fix: whether an offline CPU runs something is checked by the single-threaded tests, where the steps are known. The concurrent test checks that no thread is lost and that the queues are consistent.
   - Proof: 200 runs in a row passed, and the whole `sched::` suite 50 times.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | One more atomic load where a CPU is offered or a queue chosen, and one in `pick_next_as`, all on lines already read there. Nothing per tick. `offline` itself is slow (every thread's settings once), and is rare |
| Safe | No thread is ever left with nowhere to run: refused when pinned, widened only in a race. Nothing is pushed into a queue being drained (the flag under the queue's lock). CPU 0, which keeps the time and the sleepers, never goes |
| Microkernel | The policy decides; the mechanism switches and calls the arch layer; the interrupt controller's part is Track C's. No new call for programs |
| Portable | The policy is the same everywhere. AArch64 moves its interrupts; x86-64 keeps them on the offline CPU, which hands their work away (written in `arch/x86_64`) |

## Not done

- **No call for programs.** Nothing outside the kernel can take a CPU offline yet. That would be a capability-guarded call (and a `cpu` tool) when there is a reason. So no call number was claimed.
- **Powering the CPU off.** PSCI `CPU_OFF` on AArch64, and INIT/SIPI again on the PC. Here an offline CPU idles with its ticks stopped. Bringing back a CPU that was really off needs its start-up path run again (`secondary_main`).
- **The PC's interrupts moved away** (MSI entries and I/O APIC lines rewritten to an online CPU): the x86 half of what Track C did for the GIC.
- **`before_suspend` / `after_resume`:** a suspend's caller, not this item's.
- **With `sched-22` (the CPU-set affinity, not yet merged):** `set_affinity_set` and `add_on` must pass their set through `keep_runnable` as `set_affinity` and `add_in_group` do. Whichever merges second does it.
- **K256's other parts:** NUMA (SRAT/SLIT), and the rest of the hyper-thread work beyond `sched-9`.

## Testing note

Host, in the day:
- `cargo test --lib` (kernel64), the six new `sched::tests`:
  - `an_offline_cpu_runs_nothing_and_its_threads_run_elsewhere`: eight threads on four CPUs, CPU 2 offline: its queue moved, it was asked, it ran nothing in 20 rounds, all eight ran on the others; back, it ran again;
  - `offline_is_refused_for_cpu_0_a_pinned_thread_and_twice`: CPU 0, no such CPU, pinned (and nothing changed), widened then allowed, twice, the last CPU of a thread's two refused, `bring_online` of CPU 0 and twice;
  - `a_thread_kept_to_offline_cpus_only_is_kept_runnable`: an affinity set, and a thread made, naming only an offline CPU;
  - `a_thread_woken_after_its_cpu_left_is_queued_elsewhere`: not into the offline CPU's queue, no poke to it;
  - `a_cpu_going_offline_between_choice_and_push_gets_nothing`: the race hook `chosen`;
  - `offline_and_back_while_threads_are_made_ready_on_every_cpu`: four real threads choosing, blocking and waking while CPUs 1-3 go offline and back 300 times; no thread lost, consistent. Passed 200 times in a row; the `sched::` suite 50 times.
- `make kernel64-test`: passed, 1579 tests (the kernel library 343). The six offline tests again 100 times on the final code: all passed.
- `cargo build --release` (x86-64) and `cargo check --target aarch64-unknown-none`: no warnings. Clippy: nothing new on the lines changed.

**Boot tests for the night:**
- `smp64-test` and every x86-64 boot with several CPUs (`check-boot.sh`): `[selftest] CPU n taken offline and back (K256)`.
- `aarch64-test`'s boots with 2 and 4 CPUs, and `aarch64-its-test` (GICv3): the same line. The interrupts' moves are Track C's lines, `[irq] ...` (look for none saying a line was lost).
- Under KVM and TCG (`TAAJ_ACCEL=tcg`): the 50 ticks offline and the 200-tick wait to come back are by the tick, not by speed.
