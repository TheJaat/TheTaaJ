# aa64-stack-slot-1: an exited thread's stack freed while its CPU was still on it - `reap` read the `leaving` flag before asking whether the thread was off its CPU

*Journal entry · TheJat-WSL, 2026-12-24. TheTaaJ: on origin/main (0b4431645), only this entry and the kernel's pointer. TheKernel: `aa64-stack-slot-1` on TheKernel's main (8fb4aad), `threads.rs` and `sched.rs`.*

## Why

In round 2's `aarch64-libmake`, MaK-WSL saw a new `sh` fault under page tables that were not its own. QEMU's state showed both CPUs running inside the same 64 KiB kernel stack slot (slot 6). Either a thread was running on two CPUs at once, or a stack slot was reused while still in use. The rerun passed.

## What I read

`threads.rs`'s four rules, `schedule`, `switched`, `reap`, `exit`, `thread_entry`. `sched.rs`'s `pick_next` and `removable` (and where `rq` becomes NOWHERE). `mm.rs`'s `allocate_stack`.

- **Rule 1 (load only after save) holds.**
  - `schedule` sets the leaving thread's flag (SeqCst) before `pick_next` can queue it.
  - A CPU that takes it from a queue does so under the queue's lock. That lock's release and acquire order the flag's store before the taker's `while leaving.load(Acquire)`.
  - `switched` clears the flag with Release, after `context::switch` saved the registers onto the thread's stack.
  - A thread switched to through an interrupt, or for the first time (`thread_entry`), runs `switched` too.
  - `rule_1_holds` asserts the mark at every switch.
- **Rule 4 (gone only when no CPU is on it) did not hold**, because of the order of `reap`'s two questions.

  `reap` keeps a thread that is `!leaving && removable`. `removable` means exited and `rq` NOWHERE, and `pick_next` stores NOWHERE when it switches away from an exited thread. But a running thread's `leaving` flag is clear as well: `schedule` sets it only on its way out. So, with thread T on CPU A and the reaper on CPU B:

  | CPU A (T, exiting) | CPU B (`reap`) |
  |---|---|
  | `exit`: `announce(Exited)`, `EXITS += 1` | `EXITS != 0`: into the table |
  | | reads T's `leaving`: **clear** (not yet set) |
  | `schedule`: sets `leaving` | |
  | `pick_next`: the next thread chosen, T's `rq` = NOWHERE | `removable(T)`: waits for the policy, then **yes** |
  | `context::switch`: saving T's registers onto T's stack... | frees T's stack: its slot goes on the free list |
  | ... | a new thread's `allocate_stack` pops that slot (LIFO), and the thread runs there |

  Both CPUs are then in one stack slot. A's save lands on the new thread's stack, and later the new thread, or whatever A switches to, runs with the wrong saved state. A `sh` faulting under another process's tables is one such outcome.

  The window between B's two reads is short, but B can be held exactly there: `removable` reads the policy's records, and `pick_next` on A is busy with the same policy. A program starting and ending many threads on two CPUs (make spawning shells) gives it many chances. It is not AArch64-only: the interleaving is one of time, not of memory ordering. A PC with several CPUs could hit it too, though QEMU's TCG on AArch64 widens the window.

The comment above the filter in `reap` said the flag was read first on purpose ("removable before that, it could still be saving onto that stack"). That concern is real, but checking both covers it in either order. Only the order removable-then-flag also covers a flag that has not been set yet.

## What changed

- **`sched.rs`:** `Scheduler::reapable(id, leaving)`: `removable(id) && !leaving()`. The flag is read only after `removable` says yes. The doc comment gives the argument below.
- **`threads.rs`'s `reap`:** filters with `policy.reapable(id, || thread.leaving.load(Ordering::Acquire))`. The comment is corrected.

### Why the new order is enough, AArch64's ordering included

With `removable` first, B frees T's stack only if:

1. **B read T's `rq` NOWHERE (a SeqCst load).** For an exited thread the only store of NOWHERE is A's `pick_next`, as it switches away from T (SeqCst; `leave_cpu`, for a CPU going offline, the same). B's load reads from that store, so A's earlier stores happen before B's next load. That includes `leaving = true` (SeqCst, earlier in A's program order).
2. **B then read `leaving` clear (Acquire).** By coherence, B's read sees the `true` A stored before `pick_next`, or a later store. The only later store is `switched`'s `false` (Release), made by the thread A runs next, after `context::switch` saved T. B's Acquire read of it orders that save before B's free.

On AArch64 these are `stlr` / `ldar` pairs, and on x86-64 plain moves under TSO with a locked store for SeqCst. No new barrier is needed: the order of the two reads was the hole, not a missing fence.

## Bugs

### 1. A stack slot freed and reused while its CPU was still switching away on it

- **Evidence:** MaK-WSL's round 2, `aarch64-libmake`: both CPUs inside stack slot 6, and a new `sh` faulting under page tables not its own. The rerun passed.
- **Cause:** `reap`'s filter read the `leaving` flag before `removable`. Read first, a clear flag can be the one a running thread has before its `schedule` sets it. The thread's CPU can then set it and switch away (making `removable` true) before the reaper's second read.
- **Fix:** `Scheduler::reapable`, which asks `removable` first and reads the flag only then.
- **Proof:** the host test `an_exited_threads_stack_is_freed_only_after_its_cpu_has_left_it`. It plays the interleaving above with the real `Scheduler`: the flag's read is a closure, and inside it the other CPU sets the flag and calls `pick_next`.
  - With the new order the closure is never reached (`removable` says no) and the stack is not freed.
  - With the old order, `!leaving() && removable(id)` (tried by hand), the test fails: "freed while its CPU was still on its stack".
  - It then checks the rest of the protocol: switched away but not yet saved, not reapable; flag cleared, reapable; forgotten, the flag never read.
  - The boot is MaK's (testing note).

## Tests

- Kernel host tests (`cargo test --lib`, under a 3 GB memory cap): `sched::` 106 passed, the new test among them. The old order fails it.
- Kernels for AArch64, x86-64 and RISC-V built with no warnings.

## Not done

- **No new boot stress test.** The self-test's churn (200 threads, `selftest.rs`) already starts and reaps threads on every CPU of the SMP boots. A canary in a new thread's stack would only catch the overlap by chance, since A's save lands at A's own depth. The deterministic host test covers the interleaving itself.
- **Not looked at:** user-mode thread exit paths beyond `threads::exit`. They all end in it.

## Testing note

Not booted. For MaK-WSL:

1. `make aarch64-libmake-test` (the round that showed it), several times. The fault and the "two CPUs in one stack slot" should not come back.
2. `make smp64-test`, `make aarch64-test` (its SMP boots, `[selftest] threads: ... 200 threads spawned and reaped, nothing leaked`), and `make boot64-test`: they pass as before.
3. `make aarch64-thread-test`, `make thread64-test`, and a full `make test64` as usual. The change only reorders two reads in `reap`; nothing else in the switch path moved.
