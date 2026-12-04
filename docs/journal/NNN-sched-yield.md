# A yield gives the CPU away again (sched-yield)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. Branch `sched-yield`, from `main`; queued first in the night test, so that every branch after it is tested with it. Found by `dma-noncoherent`'s test64.*

## Why

`dma-noncoherent`'s `make test64` (2026-12-04, early morning) failed 11 parts. Eight were on AArch64, and their boots stopped in the kernel's own self-test:

```
*** KERNEL PANIC: panicked at src/selftest.rs:289:5:
assertion `left != right` failed: yield did not hand over the CPU
  left: [97, 97, 97, 98, 98, 98]
```

The self-test starts two threads, `a` and `b`, that each log their letter and yield, three times. Across that run's logs the two threads ran in these orders:

| Order | Boots |
|---|---|
| `ababab` | 652 |
| `abbbaa` | 523 |
| `abbaab` | 22 |
| `bbbaaa` | 6 |
| `aaabbb` (the panic) | 6 |
| `aabbba` | 4 |
| `baabba` | 4 |
| `abaabb` | 2 |

So in about half the boots one thread yielded and ran again while the other waited. Only `aaabbb` is caught by the assert; `bbbaaa` is the same fault, and it passes.

Five boots panicked this way: `aarch64-basics-test`, `aarch64-keys-test`, `aarch64-screen-test`, `aarch64-pci-test`'s USB machine, and `protect64-test`'s AArch64 half.

The other six failures were not this. They all came within five minutes (04:28-04:33), on many machines at once - the host-wide stall of 2026-12-03 (`sched-5`'s journal) again:

- `aarch64-http-test`, `aarch64-tcp-test`, `aarch64-handles-test` and `aarch64-gui-test`: init stopped 8 to 15 services each for not answering for 2 s;
- `top64-test`: `[clock] CPU 0 had no tick for 650 ms`, and `forever` got 71.7% of a CPU in the second frame, not near 100%;
- `audio64-test`: `[selftest] timer: 10 interrupts in 100 ms (expected 100)`, and a recording whose last tone ran together.

Its cause is not found. Transparent huge pages' compaction is off (`defer+madvise`, since 2026-12-03), and 10 GiB of memory was free just after the run (not measured during it). The host's log shows WSL dropping its page cache (`mini_init: drop_caches: 1`) at 04:25:49, two minutes before. But it does that often - 176 times in the log, during runs that passed too - so it is noted here, not blamed. These parts are judged again by this branch's whole test64. A stall that comes back gets its own hunt (`K?-host-stall`).

## The cause

K99 (entry 315, `sched-contexts-2`) gave fair threads EEVDF's rule: at a choice, the running fair thread keeps the CPU if its virtual deadline is no later than the best waiting one's (`Scheduler::bound`). That is right at a tick: a thread owed time keeps the CPU it is owed. But a yield goes through the same choice (`threads::yield_now` called `schedule`). A thread that has run less than the other - here `a`, which started first and logged one letter - has the earlier deadline, so its yield kept the CPU, and `b` waited.

The scheduler's rules (the top of `sched.rs`) say otherwise: a thread that yields "goes to the back of its queue". Programs' `YIELD` and the kernel's other yields (`ipc.rs`, waiting for room) rely on this. A spin-then-yield loop waiting for another thread of the same priority could keep its CPU until a tick moved its deadline past the other's. On one CPU that is a whole slice of nothing.

Linux's EEVDF has the same question: its `yield_task_fair` moves the yielding task's deadline on by a slice, so that it gives way.

## What changed (TheKernel)

- `Scheduler::pick_next_yielding` (`sched.rs`): the choice for a thread that yields. Its bound is the end of its own level, not its deadline, so any waiting thread of its level, or a more important one, takes the CPU. Alone, or with only less important threads waiting, it keeps the CPU, as before. Its virtual time is not changed, so the next choice is as fair as before: the thread that gave way has the earlier deadline and is chosen when the other yields.
- `threads::yield_now` uses it (`schedule_as(true)`). Every other way of leaving the CPU - a tick, a block, a sleep, an exit - chooses as before.
- The self-test (`selftest::threads`): its two threads take turns only once both have started (each counts itself and yields until the count is 2), and three of one thread's in a row either way (`aaabbb` or `bbbaaa`) fails it. Before, a yield of the first could rightly come back to it - the second did not exist yet (bug 2) - and `bbbaaa`, the same fault as `aaabbb`, passed.
- A host test, `a_yielding_fair_thread_gives_way_whatever_its_deadline`: two fair threads, the running one with the earlier deadline. A tick keeps it; a yield hands over, and the other's yield hands it back. Alone it keeps the CPU, and it never gives the CPU to a background thread.

## How I checked it

- **Host tests:** the scheduler's 62 host tests pass (`cargo test --lib sched::`). The new one fails without the change (`yield did not hand over the CPU: left: None, right: Some(Switch { from: 1, to: 2 })`) and passes with it.
- **Boots:** the AArch64 kernel was booted 300 times, 8 at once (TCG, loaded like a test64), to its self-tests. First with bug 1 fixed alone: 3 panics, from bug 2 (below). Then with both fixed: 300 of 300 passed, as `bababa` 294, `ababab` 2 and `bbabaa` 4 (the boot thread between two of `b`'s, once, before it blocked in `join`). Before either fix, in `dma-noncoherent`'s test64, about half of 1,213 boots had a yield that kept the CPU.
- **The whole `make test64`** on this branch: (filled after the run).

## Bugs

### 1. A yield did not give the CPU away (K99's, entry 315)

- **Evidence:** the panic and the table of orders above, from `dma-noncoherent`'s test64 logs.
- **Cause:** a yield chose as a tick does, and EEVDF's bound let a fair thread with the earlier deadline keep the CPU.
- **Fix:** a yield's choice is bounded by the end of the thread's level.
- **Proof:** the host test fails without the fix and passes with it; the 300 boots and the test64 above.

### 2. The self-test raced its own start (the test's own)

- **Evidence:** with bug 1 fixed, 300 boots of the AArch64 kernel (8 at once) still had 3 panics, `yield did not hand over`, among the orders: `ababab` 260, `aababb` 15, `bababa` 14, `bbabaa` 3, `ababba` 2, `abbaba` 2, `abbbaa` 1.
- **Cause:** the first thread can run, log and yield before the boot thread has spawned the second. Its yield goes to the boot thread, which is still in `spawn` (allocating a stack) and may give the CPU back, so the first thread logs again with nobody waiting for it. That is right, and the assert took it for a fault, about one boot in 100.
- **Fix:** both threads start before taking turns (above).
- **Proof:** the second 300 boots: none failed, and no order had three of one thread in a row.

Found late: K99's own tests checked ticks and wake-ups, not a yield between two fair threads. The self-test that would have caught it passes about half the time with the fault (every order but `aaabbb`).

## Testing note

- `selftest::threads` checks a yield on real CPUs only roughly: after the start barrier, three in a row of one thread fails. The rule itself - a yielding fair thread gives way whatever its deadline - is checked exactly by the host test.
