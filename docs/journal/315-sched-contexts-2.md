# Scheduling contexts, classes and shares between processes (K97-K100)

*Journal entry #315 · MaK-WSL/sched, 2026-12-03. The user's list of 2026-12-03 (the branches left from 2026-12-02's, in the order agreed): the second, after `sched-5`, on which it is stacked.*

## Why

Until now TheTaaJ's scheduler had **strict priorities** and nothing else:
- a busy thread at priority 0 left nothing for one at 5, however long it ran;
- every thread of a priority got the same share, so a program with ten busy threads got ten times what a program with one got;
- a real-time thread that never blocked kept its CPU for ever;
- a server's time, spent on a client's request, was nobody's.

Entry 254 (`sched-contexts`) wrote the rules to replace that as tested bookkeeping (`policy.rs`), not yet used. Entry 308 lent a client's priority to its server (K98's first half). This entry puts the rules under every thread.

## What changed

### K99: three classes (`sched.rs`)

The queue's levels are now classes:

| Priorities | Class | Order |
|---|---|---|
| -20 to -1 | real time | a FIFO per priority, strict, as before: K20's interactive (-5) and watched (-3) services run here |
| 0 to 18 | fair | one level, sorted by **virtual deadline** (EEVDF, as Linux since 6.6) |
| 19 | background | a FIFO, run only when nothing else wants the CPU |

- **Virtual time:** each fair thread has a virtual run time, in microseconds of a nice-0 thread's running. It grows by the time it runs times 1024 over its nice value's weight (`policy::weight`, Linux's table): a nice-5 thread's grows about three times as fast.
- **Its deadline** is its virtual time plus a slice (20 ms at nice 0, shorter the heavier). The fair level is taken in deadline order, so over time each gets the CPU in proportion to its weight.
- **Accounted by the CPU running it** (`Scheduler::account`), called with the exact nanoseconds at every tick and switch (`threads::charge`, which already counted each process's CPU time).
- **Placed when it comes back** (`place`): a thread woken, or moved into the fair class, is kept within a slice of the least virtual time of the fair threads runnable now (`reference`, from what each CPU publishes). One that slept for an hour comes back owed one slice, not an hour; a new thread starts there too.
- **Wake-up preemption** (`offer_from`, `running_key`): a woken fair thread takes a CPU from a fair thread whose deadline is later - EEVDF's. A running thread's deadline is renewed only when it has used its slice, so a thread woken with the same deadline waits for that. Real-time threads compare by level only, as before.
- **The keys stay one word:** the published key of a queue is its first thread's level and its place - for a FIFO level when it joined, for the fair level its deadline. Choosing across CPUs (K193's peeking) needed no change beyond a key bound (`bound`) instead of a level: a running fair thread keeps its CPU against waiting ones with a later deadline.

### K100: a process's threads share one share

- Each process has a `sched::Group`, counting its runnable threads (kept at every change of a thread's kind, `Rec::set_kind`).
- A fair thread's virtual time grows that many times faster (up to 64): ten busy threads of one program move, together, as one thread does. So the process gets one share, split among them.
- Still work-conserving: a process of one busy thread cannot use more than one CPU, and the other's threads get the rest.

### K97: scheduling contexts, as capabilities

- **`SCHED_CONTEXT_CREATE(level, capacity_ns, period_ns)` (68):** a priority and a budget, as a handle.
  - The priority may be no more important than the maker's ceiling (as SCHED_SET). So a program can make no context that raises it; init, whose ceiling is the highest, makes real-time ones and hands them out over channels, as any handle.
  - At most a 10 s period. A capacity of the whole period is no budget: a priority alone.
- **`SCHED_CONTEXT_BIND(context, leave)` (69):** the calling thread takes the context on - its priority, whatever the thread's own ceiling, and its budget - or leaves it and gets back its own priority.
- **Charged at every tick and switch** (`threads::charge`), the exact nanoseconds. **Spent**, the thread waits for the period that refills it, on its way back to user mode (`throttle_if_spent`, in `signals::on_return` and at the end of a system call) - where it holds nothing, and where a program that never makes a system call still passes at every tick.
- **Owed time (`policy::Budget::owed`):** the kernel finds a budget spent only at a tick or a switch, so a thread runs on up to a tick past it. That time is owed, and paid from the next periods' budget before the thread runs again. Over many periods it gets exactly its share.

### K98's second half: the client pays

- A request that lends its priority (a `channel_call`, K65) now also carries its caller's context (`channel::Message::client`, the one-copy path's `Waiting::client`).
- The server is charged to it while it serves (`Thread::client`, set by `serve_at`, cleared by `served`).
- The server is never held back on a client's budget - it may hold locks other clients wait for. The client owes the time instead, and waits it out at its next return to user mode.

## How I checked it

- **Host tests (`sched.rs`, `policy.rs`):**
  - nice 0 and nice 5 share a CPU about 3 to 1; two at nice 0 equally;
  - a background thread gets nothing beside a fair one, and the CPU at once when that blocks; a woken fair thread takes the CPU from it;
  - a real-time thread keeps the CPU from a fair one;
  - a group of three busy threads gets what a group of one gets, and a group's count follows its threads;
  - a long sleeper comes back owed one slice, not its sleep;
  - a woken fair thread takes the CPU only from a later deadline, and not within the running one's slice;
  - time run past a budget is owed and waited out; over long, a budget of 2 in 10 gets 20%.
- **`threadcheck`, in `thread64-test` and `aarch64-thread-test`, on one CPU the threads compete for:**

| Check | PC (KVM) | AArch64 (TCG) | Expected |
|---|---|---|---|
| nice 0 : nice 5 (K99) | 3.20 : 1 | 3.10 : 1 | 3.06 : 1 (their weights); was all : nothing |
| nice 19 beside nice 0 (K99) | 0 rounds | 0 rounds | 0 |
| a context of 2 ms in 10, beside one with none (K97) | 23% | 22% | about 25% (20 : 80) |
| three calls of 10 ms of a server's work (K98) | 30 ms; 300 ms from a client on 5 ms in 50 | 30; 299 ms | about 300 |
| contexts above the ceiling, of no time, longer than the period; a channel bound as one | refused | refused | |

- **`threadcheck share 3 &` and `threadcheck share 1`** side by side on one CPU (`thread-test.sh`, K100): over 2.3 s, 7157 and 7179 (PC); over 3.3 s, 167979 and 167903 (AArch64). Before, 3 to 1.
- **Unchanged:** `threadcheck`'s lent priority (K65) still answers a call in 7-12 us; `smp64-test`, `boot64-test`, `schedbench64-test` and 314 host tests passed.

## Bugs

**1. My first `threadcheck` class check hung (`thread64-test`, "the steps did not all run").** Its thread for nice 19 lowered itself to the background class *before* saying it was ready; beside the busy nice-0 thread on its one CPU it never ran again to say so, and `compete` waited for it for ever. The class working as meant - the check's own order was wrong. Fixed: ready first, then the class. Proof: both machines' runs above.

**2. Two host tests failed once the fair class came (`among_equals_...`, `busy_threads_share_the_cpus_though_services_keep_one_queue_never_empty`: 2000, 667, 667, 666).** They tick without accounting run time, which the kernel always does: with no time accounted every fair thread keeps one deadline, and a tie goes to a CPU's own queue. Fixed: they account each tick as the kernel does; the first, whose subject is FIFO among equals, uses a real-time priority, whose rule that still is. The second passes as it is meant to: a thread that kept CPU 0 builds up virtual time and waits its turn.

**3. Not this branch's, seen while testing `sched-5`: `aarch64-test`'s 4-CPU boot (`smp4`) panicked "threads did not run on every CPU", `{0, 1, 3}`** - CPU 2 ran none of four spinning kernel threads in 200 ticks. The same as entry 283 noted once, with the same CPU. Not reproduced: 20 boots alone and 40 four at a time, all passed. A lost interrupt to an idle CPU would fit (an idle CPU is claimed before it is interrupted, and passed over by later offers while claimed; its ticks are stopped), but the paths read correct. Kept open as K?-cpu2-idle in `docs/lanes.md`, with what to look at.

## What is still missing

- **Contexts for a whole process, or set at its start:** a context is taken on by a thread for itself. A program started by init gets one by message.
- **A budget enforced to the microsecond:** the budget is found spent at a tick (10 ms) or a switch, and the overrun is owed. A timer set for the moment the budget runs out would end it exactly.
- **Groups of processes** (a user's, a session's): a process is the group.
- **EEVDF's eligibility:** the fair level is taken by deadline alone, not among the threads not ahead of the average.

## Testing note

`threadcheck: on one CPU, nice 0 and nice 5 ...` and the context, client and share lines in `thread64-test` and `aarch64-thread-test`: the classes, budgets and shares (K97-K100) seen working.
