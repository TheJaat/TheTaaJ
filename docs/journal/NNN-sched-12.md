# A wait that need not wait answers at once, inside the scheduler's own wait (sched-12, K254 with TheJat-WSL's portwait-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `sched-11` (on `ipc-fast-1`). TheJat-WSL asked for it (their message 14).*

## What was asked

TheJat-WSL's `portwait-1` (TheTaaJ 05faa93a, TheKernel 114a631, on `ipc-fast-1`) makes a wait whose deadline is already gone answer at once. Under KVM it went from ~17 µs to ~0.5 µs, and the file service's poll per request from 18 µs to 1.5 µs. It does this in wrappers in `ipc.rs` (`wait_until_ns`), around `threads::wait_any_until_ns`, with a pure decision in a new `kernel64/src/waits.rs`.

They asked for:
- the same early answer inside `threads::wait_any_until_ns`: no timer armed for a deadline already gone, and readiness checked before queueing. Then `alarms.rs` and the other callers of `sleep_until_ns` stop paying too;
- a review of how `portwait-1` rebuilt the private interruption check from public parts;
- before and after numbers from schedbench.

## What was done

- **`threads::wait_any_until_ns`** first asks `kernel64::waits::before_waiting`, the same pure function, taken from `portwait-1` byte for byte (`waits.rs` and its line in `lib.rs`, so the two branches merge cleanly).
  - What is waited for is already there: Done, at once.
  - The deadline is gone: Interrupted or TimedOut, at once.
  - Only otherwise the waiting path runs, as before: the queues, the mark, the timer.
  - The answers keep the waiting path's order: ready first; then, with the deadline gone, interrupted before timed out. With time left, an interruption stays the waiting path's to find, and to take.
  - Every caller gets it: futexes, receive, OBJECT_WAIT, PORT_WAIT, `alarms.rs`, and every kernel thread's timed wait.
- **`threads::sleep_until_ns`**: a time already gone returns at once, with no timer set. The waiting path would have taken a THREAD_INTERRUPT and still said the time came, so this path takes it too. It is the same rule `portwait-1` wrote into `syscall.rs`'s SLEEP_UNTIL, now for every sleeper.
- **`threads::interrupted`** is `pub(crate)`, so that `portwait-1`'s copy (`ipc::interrupted_now`) can go.
- **schedbench `gone`**: `nanosleep` of no time, 2000 times, median and 99th centile. The kernel sees each as a SLEEP_UNTIL whose time has come. A new row in `schedbench64-test`'s table.

## Review of portwait-1's interruption check (as asked)

`ipc::interrupted_now` and `threads::interrupted` agree:
- the same three tests, in the same order, stopping at the first that holds: the process killed, a caught signal waiting, THREAD_INTERRUPT;
- the last of them takes the interrupt in both.

The process is found differently but means the same: `process::current()` (an Arc, one atomic add and one subtract) against the record read with interrupts off. Its SLEEP_UNTIL rule matches the one here.

After both merge, the early answer is made twice on `portwait-1`'s paths: once in `ipc::wait_until_ns`, then again here. That is harmless (the condition is evaluated twice), but it is no longer needed. **Suggested for `portwait-1`, at the merge:**
- call `threads::wait_any_until_ns` directly;
- drop `ipc::wait_until_ns`, `ipc::wait_until` and `ipc::interrupted_now`, and SLEEP_UNTIL's special case;
- keep `waits.rs` and its tests: they are the one copy now.

## The numbers

`schedbench64-test`, PC under KVM. Two pairs of runs: before then after, and then after then before. The second pair ran while the host was busier: in it, yield on 1 CPU was 1.16-1.24 µs, against 0.73 in the first.

| | before (sched-11) | after |
|---|---|---|
| a sleep already over (`gone`), median, 1 / 2 / 4 CPUs, first pair | 20079 / 20229 / 16810 ns | **1315 / 1318 / 1351 ns** |
| the same, second pair | 25728 / 25847 / 27098 ns | **2009 / 2014 / 1877 ns** |
| its 99th centile, second pair | 68414 / 74377 / 78907 ns | 2337 / 3410 / 5383 ns |
| yield, 1 / 2 / 4 CPUs, second pair | 1161 / 688 / 568 ns | 1239 / 552 / 582 ns |
| hand-off, one way, second pair | 5067 / 22991 / 21359 ns | 5105 / 19500 / 18491 ns |

- A sleep whose time has come now costs **13-15 times less**: 1.3-2.0 µs, against 17-27. What is left is the system call and `nanosleep`'s own work in libc.
- What waits for real (yield, hand-off, wake-ups) is unchanged, within the host's noise. The first pair's hand-off on 1 CPU (3254 then 6427 ns) and its yield (728 then 1206 ns) moved together, and yield touches no wait at all. In the second pair they were 5067 and 5105.

## Merged with sched-10 (2026-12-10)

sched-10 and sched-12 both added checks at the same place in `kernel/kernel64/scripts/schedbench-test.sh` (found by Track D). sched-10 is merged into sched-12 (TheKernel 3e52e39), keeping both:
- sched-12's spawn steps (the "spawn steps: find, read, call" pattern and its failure check, which also covers sched-10's "create|spawn failed");
- sched-10's real-time check (K253) and its topology and NUMA checks (K256).
Nothing else conflicted. After the merge: `cargo test --lib sched` on the host, 66 passed; `cargo check` of the kernel clean but for one warning that sched-10 has alone too (`threads::set_energy_saving` not called yet). The merge brings sched-8, sched-9 and sched-10's journals with it, so this branch now has several NNN files until those are merged (as any stacked branch). sched-13, on sched-12, needs this merged forward.

## Bugs

1. **schedbench's new `gone` row gave "99" for the 99th centile** in the first pair of runs: the script took the second number in "median, 99% N", which is the 99 itself. Fixed: it takes the third. Found by reading the raw lines (`schedbench: gone 1315 ns median, 99% 56931 ns`).

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A wait that need not wait costs no timer, no queue, no mark (numbers above) |
| Reliable | Nothing can be lost: the early answers are given only when the answer is already known. The waiting path's rule 2 (queue, mark, look) is unchanged for every wait that waits |
| Safe | The same three interruption tests, in the same order, taking THREAD_INTERRUPT exactly as the waiting path does |
| Measurable | schedbench's `gone` row |
| Portable | Shared code: both CPUs |

## Not done

- A ready condition is now evaluated once more on a wait that then really waits. That is one extra look; the conditions are loads.

## How it was checked

Under the lock, on this branch:
- the host tests of `waits.rs`: 4 passed;
- `make kernel64-test`, `make smp64-test`, `make thread64-test`, `make aarch64-thread-test` and `make boot64-test`: passed;
- `make schedbench64-test`: four runs, the two pairs above. In each pair, `threads.rs` was put back as `sched-11` has it for the "before" run.

## Testing note

- `make schedbench64-test`: "schedbench64-test passed". In the table, the row "a sleep already over: median/99%" reads about 1-2 µs under KVM, not about 20.
