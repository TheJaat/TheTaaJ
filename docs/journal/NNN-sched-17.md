# Groups of processes sharing one share (sched-17, K100)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `main`; touches only `sched.rs`'s `Group`, so it merges beside sched-9 to sched-16 (none of them changes it).*

## Why

K100 asks for fairness between processes, "or groups of them". Entry 315 (`sched-contexts-2`) did processes: each thread's virtual time grows faster by its process's count of runnable threads, so a process of 3 busy threads gets what a process of 1 gets. Groups of processes were left: a user (or a terminal's job, or a service and its helpers) that starts 10 busy processes still takes 10 shares beside someone else's one.

Earlier work, from searching every branch (`git log --all --grep=K100`, `policy::Groups`): `policy::Groups` (entry 254), a two-level model of EEVDF queues, tested on the host but never used; the scheduler took the cheaper way of entry 315 instead (a count that scales virtual time, no second level of queues). This step extends that way, not the model.

## What was done

- **`sched::Group` may sit in another group.** `Group::within(&parent)` makes one; the chain is fixed when the group is made, so it is read with no lock.
- **The parent counts its members that have a runnable thread, not their threads.** `up` and `down` (from `Rec::new` and `set_kind`) carry a change out to the parent only when a count goes from 0 to 1 or from 1 to 0.
- **The scale is the product of the counts, out to the outermost group** (`Group::scale`, used by `account`). Each count is taken as 1 to MOST_IN_GROUP (64), and so is the product.
  - Three processes of two busy threads each, in one group, scale each thread by 2 × 3 = 6. The six threads together move as one thread does, so the group gets what a lone thread beside it gets, and each process a third of that.
- **A race, by design:** a member's 1-to-0 can reach the parent before the 0-to-1 that came first. The parent's count then wraps below zero for a moment and comes back.
  - `scale` reads the wrapped count as MOST_IN_GROUP, so one tick's time is scaled wrongly, no more.
  - The wrapped value never travels further out, because only a change from exactly 0 or 1 does.
  - The comment on `Group::up` says so.

Nothing makes a group of processes yet. A process's group is still `Group::new()` (`process.rs`). How groups are made and handed over is decided (see Not done) and built in `sched-18`.

## Bugs

None found.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | `account` reads one count per level instead of one: a group of processes adds one atomic load per tick. A state change adds an atomic add only when a process's count passes 0 |
| Safe | No locks; counts are exact once racing changes are done, and a moment's wrap is capped (MOST_IN_GROUP) |
| Microkernel | Nothing new in the kernel's interface yet. The design (Not done) makes a group a capability, handed over at spawn; who groups what is init's and the shell's policy |
| Portable | Scheduler code only, the same on both CPUs |

## Not done

- **Making groups of processes: the design** (decided 2026-12-10 by the coordinator, from MaK-WSL's proposal; the user may overturn it). It is built in `sched-18`:
  - **The microkernel way: a capability.** A `SchedGroup` object, made by SCHED_GROUP_CREATE (call 87) inside a parent group. Only whoever holds the parent's handle can make one there; with no parent given, the group goes beside the caller, in the caller's own group.
  - **Handed over at spawn:** startup bit 10 (`GROUP`) with a SchedGroup handle puts the child in that group, and the child keeps the handle. Without the bit, a child goes beside its starter, so a service's helpers stay in the service's share and no program can leave its group.
  - **Exec keeps the group:** the new record goes where the old one was.
  - **The users of it:**
    - init: each service in its own group, under one "services" group, and each session under a "sessions" group;
    - the shell: one group per job.
  - **No per-user default in the kernel:** users are policy, made from these groups by whoever starts a session.
- **A group's own weight.** Today every group, at every level, gets one share. Linux's `cpu.weight` lets a group have more or less; it would multiply into `scale` as nice does.
- **`policy::Groups`** (entry 254's two-level model) stays unused. It could be removed, or kept as the reference the tests compare with.

## Testing note

Host, in the day:
- `cargo test --lib` (kernel64, the host): three new tests.
  - `a_group_of_processes_gets_what_one_thread_gets`: 3 processes × 2 busy threads in one group, against 1 thread, on one CPU for 12000 ticks. The ratio must be within 0.8-1.25, and each process 25-42 % of the group's time.
  - `a_process_counts_in_its_group_while_one_of_its_threads_runs`: the counts and the product, three levels deep, capped.
  - `a_groups_count_is_exact_after_racing_changes`: 8 host threads, 20000 up/downs each on 4 processes of one group; afterwards the group counts exactly the 2 processes left runnable.
- Results: 336 passed, 0 failed (the 65 `sched::` tests included, the three new ones among them); `cargo check --release` of kernel64 for x86_64 and AArch64: clean.

**Boot tests for the night:**
- `thread64-test` (its `share (K100)` line: processes are still in no group of processes, so nothing may change);
- `smp64-test`, `aarch64-smp-test` and `schedbench64-test`: the scheduler's paths, with one more load per tick.
