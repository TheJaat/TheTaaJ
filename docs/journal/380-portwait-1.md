# A wait whose deadline is gone answers at once (portwait-1)

*Journal entry #380 · portwait-1, written on TheJat-WSL, 2026-12-10. A finding of smallfiles-2 (J115), in the `ipc` lane; stacked on ipc-fast-1.*

## Why

smallfiles-2 found that the file service, after each request, asks its port "any more requests?" with a deadline of now. `port_wait` took its full waiting path even for that:

- it joined the port's wait queue;
- it marked the thread as sleeping until the deadline, which sets this CPU's timer for that time - one already past;
- it looked, found nothing, and took it all back.

Under KVM, the timer alone means exits from the guest and an interrupt. smallfiles-2 measured about 18 us per request. A wait that cannot wait should cost about a system call.

## What it is

- **`kernel64::waits::before_waiting`** (new, `kernel64/src/waits.rs`) answers before a wait, when the answer is already known, what the waiting path (`threads::wait_any_until_ns`) would have answered, in its order:
  - **Ready:** what is waited for is there. The wait ends as `Done`.
  - **Interrupted:** the deadline is now or past, nothing is there, and the thread has been asked to stop (a kill, a caught signal, THREAD_INTERRUPT).
  - **TimedOut:** the deadline is now or past and nothing is there.
  - **Wait:** otherwise. Only then does the caller wait as before.
  - It is pure and host-tested. The kernel gives it the condition, the clock (`threads::now_ns`) and an interruption check. "Now or past" is the waiting path's own test, `now >= deadline`.
- **`ipc::wait_until_ns` and `wait_until`** (ticks) ask `before_waiting` first, then call `threads::wait_any_until_ns`. The scheduler's files are not touched.
- **`ipc::interrupted_now`** makes the waiting path's own test (`threads::interrupted`, which is private to the scheduler) from what is public: `kill_requested`, `signal_waiting` and `take_interrupt`. Like the waiting path, it takes a THREAD_INTERRUPT it finds, so that the interruption ends this wait and not the next.
- **Every wait with a deadline outside the scheduler now goes through it:**
  - `port_wait`;
  - a receive or `channel_call` with a deadline (`receive_serving`'s timed branch);
  - `object_wait_until`, `object_wait_for` and `object_wait_for_ns` (`wait_for`), and with them `taaj::receive_until`;
  - futex waits, both by tick and by nanosecond (`futex.rs`).
- **SLEEP_UNTIL a time already gone** returns `Ok(0)` at once in `syscall.rs`. Before, `sleep_until_ns` would also have taken a waiting THREAD_INTERRUPT and still said the time came, so the fast return takes it too.
- **Checked on TheTaaJ:** `ipcbench calls` checks that, with the deadline gone, an empty port times out, an empty channel times out, a ready port gives its key, and a ready channel is named. It then times `port_wait`, `object_wait_until` and `sleep_until` with the deadline gone, 100 at a time. `ipcparts64-test` requires the line `ipcbench: with its deadline gone, a ready port gave its key, an empty one and an empty channel timed out` twice, traced and untraced, on all four machines, and puts the times in its table.

## Before and after

`make ipcparts64-test`, before (TheKernel's ipc-fast-1, `3b63b4c`) and after, run alternately B A B A on TheJat-WSL. The PC is under KVM. Medians in ns, with tracing off, 100 waits at a time:

| A wait with its deadline gone, nothing ready | PC 1 CPU, before | PC 1 CPU, after | PC 2 CPUs, before | PC 2 CPUs, after | AArch64 1 CPU, before | AArch64 1 CPU, after |
|---|---|---|---|---|---|---|
| `port_wait` | 16765, 16527 | 582, 560 | 14438, 13896 | 578, 611 | 21630, 23107 | 2487, 2515 |
| `object_wait_until` | 16557, 16807 | 780, 779 | 14462, 14021 | 752, 762 | 25583, 27520 | 4194, 4395 |
| `sleep_until` | 17171, 17523 | 446, 429 | 18199, 15224 | 430, 453 | 59853, 60409 | 1756, 1763 |

On the PC, a wait whose deadline is gone went from 14-18 us to 0.4-0.8 us, 20 to 40 times less. smallfiles-2's 18 us is the `port_wait` row's 16.5-16.8 us plus the program's side. The empty system call in the same runs was 362-364 ns, so `port_wait` is now about one system call and a lock. `object_wait_until` costs about 200 ns more, because `wait_for` allocates its two `Vec`s before it asks.

What did not move, in the same runs:

| | Before | After |
|---|---|---|
| Whole round trip, traced (PC 1 CPU) | 5060, 5099 | 5016, 5048 |
| Round trip from the program, not traced (PC 1 CPU) | 4907, 4926 | 4900, 4924 |
| Empty system call, not traced (PC 1 CPU) | 362, 363 | 364, 362 |

A wait that does wait still goes the same way.

**The file service** (smallfiles-2's harness on a local merge with origin/smallfiles-2, not pushed: `QUICK=1 TIMES=1 make smallfiles64-test`, PC under KVM, 1000 files):

| 1000 files, 0 bytes, us each | Before | After |
|---|---|---|
| The file service's *poll* step (the "any more requests?" `port_wait`), on OPEN | 18.4, (WRITE 18.9, TRUNCATE 18.2) | 1.5, (WRITE 1.6, TRUNCATE 1.5) |
| A request's floor: STAT of dev/null | 28.4, 28.6 | 12.3, 12.5 |
| A request's floor: STAT on an open file | 32.9, 33.4 | 33.4, 34.6 |
| Looked up | 33.4, 33.5 | 33.3, 34.9 |
| Made | 576.9, 592.1 | 562.9, 606.0 |
| Removed | 413.6, 426.3 | 405.7, 418.1 |

Every request after which the file service polls lost the 17 us it paid there:

- In the service's own times (TIMES=1), *poll* went from 18.2-18.9 us to 1.5-1.6 us on OPEN, WRITE and TRUNCATE.
- The floor of a request that polls, STAT of dev/null, went from 28.4 us to 12.3 us.

Requests after which it does not poll, such as STAT of a file and lookups (*poll* 0.0 in its times), did not move. The rows of whole operations moved within their own noise, because they are dominated by *commit* (300-450 us of a made file) and by the disk. smallfiles-2's other findings are not this branch's.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the early answer lives | `ipc.rs` and a pure `waits.rs`, in front of `threads::wait_any_until_ns` | Inside `wait_any_until_ns`: that is `threads.rs`, MaK-WSL's (and the better place: see Not done) |
| What "gone" means | `now >= deadline`, the waiting path's own test | `deadline == 0` only: a file service passing "now" in ticks would still have paid |
| Order of the answers | Ready, then Interrupted, then TimedOut, as the waiting path | TimedOut first: a killed or signalled thread would get TimedOut where it got Interrupted |
| THREAD_INTERRUPT | Taken by the early answer, as the waiting path takes it | Left: it would end the thread's next wait instead, which is a change of behaviour |
| Interruption looked at | Only when the deadline is gone | Always: when there is time, the waiting path looks anyway |
| Ready answered before waiting, for any deadline | Yes, `Done` at once | Only for a deadline gone: a wait with time left and something ready would still have set its timer and taken it back |
| SLEEP_UNTIL | The same fast return in `syscall.rs` | Leaving it: `sleep(0)` and its kind in ports pay the same 17 us |

## Bugs

1. **The finding itself** (smallfiles-2): about 18 us per request for a wait that could not wait. The cause is `announce(State::Sleeping(deadline))`, which arms this CPU's timer for `deadline` even when it is past, and then `stay()` takes it back. Fix: answer before announcing. Proof: the table above.
2. **A first draft would have returned TimedOut to a thread with a THREAD_INTERRUPT waiting,** leaving the interruption to end its next wait. `threads::interrupted` is private, so the early answer makes the same test from public parts, and takes the THREAD_INTERRUPT the same way. Proof: the host test `an_interruption_comes_before_the_time_out_as_it_did`; the order is read from `wait_any_until_ns`.
3. **`futex.rs` imported `threads` only for the waits** it now makes through `ipc`. The unused import was a warning, now removed.

### Merge notes (night-b3, MaK-WSL/sched Track B)

- **`kernel64/src/lib.rs`** (TheKernel): night-b1's `pub mod xstate;` and this branch's `pub mod waits;` were added in the same place. Both were kept.
- **`kernel64/src/futex.rs` met `sched-23`; found by `cargo check`.**
  - This branch's `wait_at` stopped using `threads::`, so its import dropped `self`: `use crate::threads::{WaitQueue, Waited};`.
  - `sched-23` (night-b1) uses `threads::set_robust_list`, `take_robust_list` and `current` in the same file, for the robust futex lists.
  - git merged the import line without a conflict, and both kernels failed to compile (E0433 `threads`, four places).
  - Fix: `use crate::threads::{self, WaitQueue, Waited};`, in a TheKernel commit on `night-b3`.
  - Proof: `cargo check --release` for x86-64 and AArch64 is clean.

## How I checked it

- **Host tests:** `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` gave 337 passed, 4 of them new:
  - `ready_with_a_deadline_gone_gives_what_is_ready` (and no interruption taken);
  - `empty_with_a_deadline_gone_times_out_without_waiting` (deadlines 0, 1, just before now, and exactly now);
  - `an_interruption_comes_before_the_time_out_as_it_did`;
  - `with_time_left_or_no_deadline_it_waits`.
- **On TheTaaJ:** `make ipcparts64-test`, 4 runs alternating before and after, on a PC and on AArch64, 1 and 2 CPUs, with the answers checked as above.
- **The file service:** smallfiles-2's harness, 4 runs alternating, on a temporary local merge.
- **Boot tests,** one at a time under `flock /tmp/taaj-test64.lock`: those `tools/touched-parts.py origin/ipc-fast-1` picks (`boot64-test`, `aarch64-test`), and the ones with waits that have deadlines (`ipcparts64-test`, `thread64-test`, `pipe64-test`, `aarch64-pipe-test`, `kill64-test`, `smp64-test`, `fsbench64-test`). Results in the Testing note.

## Not done

- **A request for MaK-WSL (`threads.rs`):** `wait_any_until_ns` itself could make the same early answers. `announce` would not arm the timer for a deadline already gone, and a ready condition would be looked at before joining the queues. Then waits that do not go through `ipc.rs` would not pay either: `alarms.rs`, and `sleep_until_ns`'s other callers. Mine stay correct if it does; they would then only save the call.
- **`wait_for`'s two `Vec`s** are made before the early answer. A wait on one or two handles could keep them on the stack (about 200 ns, by the table).
- **A deadline that passes while the thread waits** still goes the waiting path's way, rightly. Only a deadline already gone is answered early.

## Testing note

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: "337 passed", including the four `waits::tests`.
- `make boot64-test aarch64-test` (from `tools/touched-parts.py origin/ipc-fast-1`): "boot64-test passed", "aarch64-test: all passed". At boot, `echoc` checks `port_wait` with the deadline now: "a port with nothing ready", "bound again, still ready, named again", "an empty channel named".
- `make ipcparts64-test`: "ipcparts64-test passed", with `ipcbench: with its deadline gone, a ready port gave its key, an empty one and an empty channel timed out` on all four machines, traced and untraced.
- `make thread64-test` (futex waits, with and without deadlines): "thread64-test passed".
- `make pipe64-test aarch64-pipe-test kill64-test smp64-test fsbench64-test`: each "... passed".
- Each test was run alone under `flock /tmp/taaj-test64.lock`, after the kernel's commit `114a631`.
