# K195 measured and closed; K191's several timers

*Journal entry #NNN · MaK-WSL/sched, 2026-12-02. Groups 3 and 4 of the evening's branches (the user's list of 2026-12-02: every open item of MaK-WSL's lanes, grouped into branches; developed first, then night-tested and merged), made one branch: group 3 ended with no code to change, and one night test is cheaper than two. Stacked on `devices-disks`.*

## K195: the join counter, measured - kept as it is

**The question (entry 153):**
- Every CPU that queues a thread adds to one atomic, `joined`, so that the thread that joined first, in any queue, runs first: FIFO across the queues.
- One cache line that every CPU writes might cost on many CPUs. "Measure first, with more than 4 CPUs."

**How it was measured:**
- `schedbench64-test` on 8 and 12 CPUs (KVM). `SCHEDBENCH_CPUS="8 12"` is new for this, and stays.
- A: main.
- B: a counter per CPU (an experiment, not kept).
- Three runs of each, under the test lock, nothing else running.

| | 8 CPUs: A | 8 CPUs: B | 12 CPUs: A | 12 CPUs: B |
|---|---|---|---|---|
| yield (ns, median of runs) | 333 | 339 | 360 | 347 |
| handoff (ns) | 10515 | 9170 | 15298 | 7667 |
| create (us) | 42 | 46 | 46 | 47 |
| wake, median (us) | 28 | 30 | 40 | 35 |
| 4 threads' speed-up | 3.89 | 3.51 | 3.74 | 3.72 |
| 8 threads' speed-up | 4.91 | 4.80 | 4.87 | 5.18 |
| wake with every CPU busy at nice 0, median (us) | 4207 | 30 | 9997 | 47 |

**What it says:**
- **Cost:** yield, create, wake and scaling are the same within the noise between runs of one kernel. Handoff varies 3 to 15 us run to run on both.
- **No gain to have:** the shared counter costs nothing that shows.
- **The one big difference is the last row, and it is not cost.** B's per-CPU numbers are not comparable across queues, so a woken thread can come before threads that have waited longer on other CPUs. It runs at once, unfairly.
- **With exact FIFO (A),** a thread woken while every CPU is busy with threads of its own priority waits its turn: up to a slice, 10 ms.

**Decision:**
- K195 is closed, not built. The counter stays.
- The last row is a real latency: an interactive thread woken on a loaded machine waits up to a slice. It is a scheduling-policy question, which K99's EEVDF (a woken thread's lag lets it run soon, fairly) is the answer to. Written there, not fixed here by giving up fairness.

## K191: several POSIX timers

**Before:**
- A process had one POSIX timer: `timer_create`'s second was EAGAIN.
- It signalled only SIGALRM.
- It was the same alarm as `alarm` and `setitimer`.
- There was no SIGEV_THREAD or SIGEV_NONE.
- `timer_getoverrun` was always 0.

**Now (`libc/src/timers.rs`):**
- **Up to 32 timers a process,** apart from `alarm` and `setitimer`, as on Linux.
- **Each has its own:** clock (CLOCK_MONOTONIC or CLOCK_REALTIME), next time and interval, notification, and overrun count.
- **How they run:** they live in a table, run by one thread of libc's own, started by the first `timer_create`.
  - It sleeps on FUTEX_WAIT_NS (K191's fine timeouts, entry 253) until the earliest is due, exact to the one-shot timer.
  - It also wakes when the table changes, since every change wakes it.
- **SIGEV_SIGNAL:** any signal 1 to 64, sent to the process (as POSIX says for timers). NULL as the event is SIGALRM.
- **SIGEV_THREAD:**
  - The function is called on the timer thread, one call at a time.
  - POSIX says "as if in a new thread". A thread for each call would cost a thread start per ring.
  - So the function must not wait for another timer's call. `time.h` says so.
- **SIGEV_NONE:** nothing rings; `timer_gettime` counts down.
- **Overruns:**
  - A timer the thread comes to late rings once for every interval missed.
  - `timer_getoverrun` says how many more there were, for that ring (POSIX's meaning).
  - The next ring sets it again.
- **What is due, decided in one place:** `due()` works on the table, apart from the thread. It gives each due timer its ring, its next time and its overruns, and says when the next is due.

## K192, K72, K157: looked at, not changed

- **K192 (a wake on another CPU slower under nested KVM):**
  - Entry 181's next step was to count where the wakes run.
  - The cost is the interrupt from one virtual CPU to another: 25-56 us here, nested twice.
  - The fix would be placement: a thread woken by one about to wait goes to the waker's CPU, Linux's "wake-affine".
  - That needs the waker to say it will wait (a sync wake). Without it, the woken thread waits up to a slice behind a waker that keeps running, which is the starvation K72's sleeping CPUs make worse: they would not look.
  - Not done on a guess. It goes with K101's placement work and the scheduling contexts (K97-K99), which know who waits on whom.
- **K72:** done by entry 252; left only CPU 0's own tick when idle (it keeps the time).
- **K157:** QEMU has no C- or P-states. It waits for the real PC, as entry 252 said.

## Also

The item notes of everything built on the 2026-11-30 overnight branches still said "not merged". Those branches were merged as entries 250-267, so 20 notes in `docs/items/` now say "merged".

## How I checked it

- **`clib` (in `boot64-test`, and the AArch64 boots that run it), new checks:**
  - a second timer is its own;
  - a bad signal and a SIGEV_THREAD without a function are EINVAL;
  - three timers at once, each its own way: SIGUSR1 every 4 ms, a function every 5 ms given its value, SIGEV_NONE counting down;
  - all stopped, then no more;
  - a 2 ms timer whose first call holds the timer thread 12 ms reports at least 3 overruns at the next ring;
  - 32 timers, then EAGAIN.
- The old checks (once in 3 ms, a time past rings at once, delete, made again on CLOCK_REALTIME) pass unchanged. `boot64-test`'s clib: `library: 237 checks, all passed`; in 60 ms the 4 ms timer rang 14 times and the 5 ms one called 11 times; the late timer's overrun was 5.
- **K195:** the table above.
- **This branch's night test:** `make test64` with main merged in, passed before the merge (`night-test.py --merge` merges only a branch whose whole test passed, on exactly what is merged).

## Bugs

None found in the running system. One mistake of mine, caught before anything ran: my first overrun check read `timer_getoverrun` after the test's wait. By then the rings after the late one had set it back to 0. The late timer's own second call reads it now: the ring it belongs to.

## What is still missing

- **K191:** `poll` and OBJECT_WAIT_UNTIL to the nanosecond (they wait to the tick).
- **J59's rest:**
  - robust mutexes;
  - cancelling inside a wait;
  - `pthread_kill` to one thread, which needs signals per thread in the kernel;
  - named semaphores.
- **K192:** a sync-wake hint and wake-affine placement.
- **The 10 ms wait of a thread woken on a loaded machine:** K99 (EEVDF).

## Testing note

`clib: in 60 ms, a timer every 4 ms rang N times, one every 5 ms called M times` and `clib: a 2 ms timer held 12 ms: overrun N at its next ring` in the boot logs. `SCHEDBENCH_CPUS="8 12" make schedbench64-test` runs the scheduling benchmark on other machines than 1, 2 and 4 CPUs.
