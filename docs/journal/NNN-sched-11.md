# A call's switches taken apart: the scheduler entered, the next thread chosen, its address space loaded; 2 KiB less written per choice (sched-11, K254 with K251)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10, at night. **On TheJat-WSL's `ipc-fast-1`** (TheTaaJ e63379a1, TheKernel 3b63b4c): their `ipcparts64-test` measures it, and they asked for both (mailbox; K251's notes). Merge after `ipc-fast-1`.*

## What was asked

TheJat-WSL's `ipc-fast-1` measured a `channel_call` round trip at 5.0 µs under KVM. In it, the two switches between caller and server are 29%. They asked for two things:

1. **A direct switch for a call:** straight to the woken thread, without the run queue, keeping priority lending and budgets.
2. **A trace point after the page-table switch**, to separate the address-space change from the rest.

## What was done

- **The trace point, and one more** (`abi/src/trace.rs`, `threads.rs`):
  - `kind::CHOSEN` (10): the next thread chosen, its process the value (as `SWITCH`'s), traced *before* its address space, kernel stack and I/O ports are loaded. The existing `SWITCH` comes after them.
  - `ipc::SCHEDULING`: a thread entered the scheduler to give up its CPU.
  - So each switch in a round trip is now four steps:
    - the wait's own bookkeeping (WAITING to SCHEDULING);
    - the choosing (SCHEDULING to CHOSEN);
    - the address space (CHOSEN to SWITCH);
    - the arrival.
  - `round_trip` has 20 steps, not 16. The new ones are optional, as the switches were: on two CPUs a thread may never stop.
  - The host test covers both a trace without the new events (as before) and one with them.
  - `trace` counts and keeps `chosen` events. `trace-test.sh` knows the kind. `ipcparts-test.sh` expects 21 lines of medians, not 17.
- **No 2 KiB written per choice** (`sched.rs`, `choose`):
  - Choosing the next thread kept "what each other CPU's queue has" in a word per CPU, all set to "unseen" first. With MAX_CPUS at 256 (K74), that is 2 KiB written on every switch, whatever the machine's CPUs.
  - Now a bit per CPU says which were looked at (32 bytes), and a key is written only once looked at.
- **The direct switch: not built** (see the numbers).

## The numbers

`ipcparts64-test`, medians in ns, PC under KVM, 1 CPU:

| Step | `ipc-fast-1` | + CHOSEN | + no 2 KiB | + SCHEDULING |
|---|---|---|---|---|
| caller: -> waiting for the answer | 65 | 65 | 65 | 64 |
| caller: -> the scheduler entered (the wait's bookkeeping) | - | - | - | **242** |
| the server woken -> its thread chosen | 824 (with the switch) | 542 | 510 | 563 |
| -> its address space loaded (the switch) | - | **297** | 304 | 332 |
| server: -> has the request | 534 | 524 | 522 | 522 |
| server: -> the scheduler entered | - | - | - | **246** |
| the caller woken -> its thread chosen | 1500 (with the switch) | 1214 | 1176 | 1231 |
| -> its address space loaded (the switch back) | - | **308** | 296 | 333 |
| the whole round trip (kernel and programs) | 5338 | 5361 | 5273 | 5452 |
| timed from the program, not traced | 5534 | 5459 | **5150** | 5226 |

What each switch costs, from the last column (1 CPU):

| Part | ns |
|---|---|
| The wait's own bookkeeping (the receive's queueing, marking itself waiting) | ~245 |
| The choosing: `schedule` entered to the next thread chosen. For the server: 563 - 64 - 242; for the caller: 1231 - 108 - 392 - 242 - 246 | ~250 |
| The address space, kernel stack and I/O ports loaded (`CHOSEN` to `SWITCH`) | ~300-330 |
| The arrival: the switch itself and the way back out of `receive` ("has the request") | ~380-520 |

On AArch64 (emulated) the address space is ~6.3 µs of each switch: the emulated TLB.

## Why no direct switch (yet)

A call already does not go through the run queue in any costly way:

- The wake-ups of a request and of its answer are *sync* wake-ups (K192, K199). The woken thread is put on the waker's own CPU, offered to no other, and taken when the waker waits.
- The queue itself is a bitmap of levels with a deque each, so taking that thread is a few instructions.
- A "take the sync-woken thread directly" path would skip one more look at the queue and the other CPUs' published heads: tens of ns of the ~250 of choosing. Of that 250, the queue is a small part. The rest is `schedule`'s own work around it: the leaving thread's time charged, the slice and budget set for the arriving one (`switch_to`), the published current, the idle CPUs told.
- So a direct switch that only skipped the queue would gain little and duplicate `choose`. It was not added.

What would gain is `wake_and_wait` as one step: one scheduler lock for the wake-up, the wait and the choice, instead of three. That attacks the ~245 of bookkeeping and part of the ~250 of choosing. It is the next step, now that each part has its number.

## Bugs

1. **`ipcparts64-test` failed after the steps were split** ("not every step had its median"): the script counted exactly 17 lines of medians, and each new step adds one. Fixed: it counts 21. The failure was the check doing its job.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | 2 KiB fewer bytes written per thread switch on every machine: the untraced round trip measured 5150-5226 ns against 5534 before (KVM, 1 CPU; within the run-to-run spread, but every run after was faster) |
| Measurable | Each switch now in four timed parts; the next change can be aimed and checked |
| Safe | `Seen` reads a key only after writing it (the bit says so); one `unsafe`, with its reason |
| Reliable | Trace events are off unless tracing is on: a disabled trace point is one load |
| Microkernel | No policy moved; the scheduler's choice is the same |
| Portable | Both architectures: the trace points are in the shared switch code |

## Not done

- `wake_and_wait`: the direct switch as one step, keeping lending and budgets (above).
- What `schedule`'s ~250 ns are, part by part: a finer look at `charge`, `switch_to` and `tell_idle_cpus`.
- K140 (the profiler's samples piling up where interrupts come back on; 4M samples lost in 10 s): noted for later.

## How it was checked

Under the lock, on this branch (TheJat-WSL's `ipc-fast-1` under it):
- the abi crate's tests: 63 passed, including the round trip taken apart with and without the new events;
- `make kernel64-test`: passed (the scheduler's 62 host tests among the kernel's 333);
- `make trace64-test`, `make smp64-test`, `make schedbench64-test`: passed;
- `make ipcparts64-test`: four runs, the table above. The first run with `CHOSEN` failed, as it should have: the script counted 17 medians (see Bugs).

## Testing note

- `make ipcparts64-test`: "ipcparts64-test passed". In `build/ipcparts64.log.summary`, each switch has three rows: "-> the scheduler entered", "-> its thread chosen", and "-> its address space loaded".
- `make trace64-test`: passed; `trace -c` counts `chosen` events.
