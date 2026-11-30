# Wake-ups without the directory lock

*Journal entry #NNN · a step, MaK-WSL/sched's K194 (after K193, entry 153). Written on MaK-WSL/sched. Wait queues and the sleeper sets now keep each thread's scheduler record, not its number, so neither a wait-queue wake-up nor a timer wake-up looks the thread up in the scheduler's directory, the one lock every CPU's wake-ups shared.*

## Why

K193 (entry 153) gave each CPU's queue its own lock. One lock stayed that every CPU took: the scheduler's **directory**, a `BTreeMap` from thread number to record, under one spin lock. Every wake-up went through it:

- `WaitQueue` kept its waiters as numbers, so `wake_all` called `wake(id)`, which looked each waiter up;
- each CPU's sleeper set kept `(time, number)`, so a tick that woke a sleeper looked it up too.

The look-up is short, but every CPU's every wake-up takes the same lock and writes the same cache line.

## How it works

- **`Waker`** (kernel/kernel64/src/sched.rs) is a public handle that holds the thread's record (`Arc<Rec>`). Cloning it is one atomic add. A thread gets its own with `current_waker(cpu)`, which reads its CPU's current record, not the directory.
- **`wake_by(&Waker, cpu)`** wakes a thread by its record. `wake(id)` now looks the record up and calls the same code.
- **`WaitQueue`** (threads.rs) keeps `Waker`s. A waiter adds its waker when it joins, as it added its number before. `wake_all` wakes them all inside one `with`, so interrupts go off once, not once per waiter.
- **The sleeper sets** are `BTreeMap<(time, number), Arc<Rec>>`: still sorted by time, and a tick takes the record from the entry it removes.
- **Waking by number** remains for a signal or a kill (process.rs, `stop_other_threads` and the signal path): those start from a process's list of thread numbers, and they are rare.

A waker may outlive its thread: a wait queue drops it only when the waiter leaves. Waking it then does nothing: the record says Exited, the same check `wake` made. The `Arc` keeps only the record's memory, not the thread.

## How I checked it

- **`cargo test` of the kernel library:** 265 tests, 2 new:
  - `wakes_by_waker_and_by_the_clock_need_no_directory`: a host-test counter of directory look-ups stays the same across a wake by waker and a sleeper's wake at its tick. With `wake_by` changed to wake by number, it fails ("a wake-up looked a thread up in the directory").
  - `a_waker_outliving_its_thread_wakes_nothing`: a waker kept after its thread exited and was removed queues nothing.
- **`schedbench64-test` under KVM**, main and K194 alternated, three times each: on 1, 2 and 4 CPUs, then on 2 and 8.
  - **No difference outside the spread of the runs.** On 8 CPUs, `scale8` was 4.90, 3.76 and 5.28 against main's 4.21, 4.03 and 4.90; `wake_us` medians 27-30 against 25-50.
  - `yield_ns` on 2 CPUs was 189-196 against 163-175 in the first set. In the second it was 158-191 against 165-181: noise. A yield takes no wake-up path.
  - At these CPU counts the directory lock was not where time went. The change removes a lock every CPU shared on its way, before more CPUs make it matter (K195's item says the same of the join counter: measure with more than 4).
- **`make test64`, under KVM:** all passed but `usb64-test`: "a held key did not repeat" - 3 `a`s where at least 10 should come. Other sessions were busy; the load average was 8.8 when it ended.
  - `usb64-test` alone, six times: all passed, 14 `a`s each.
  - Under load (12 busy loops on the host, inside the test lock), alternated four times each: **main failed once**, K194 passed all four. Main's log was overwritten by the next run, so which check failed there is not known.
  - The check depends on the host's timing (QEMU holds the key for a time of the host's), with K194 or without. It is not counted against K194.
- **`make test64` again, after merging main (J46, entry 245):** all passed but `aarch64-ground-test`. Its second boot panicked in a self-test: "no timer interrupt came within 5 ms of unmasking" (kernel/kernel64/src/arch/aarch64/mod.rs, `selftest_interrupts`).
  - That self-test runs before `threads::init`, with no thread, wait queue or sleeper yet: none of K194's code can run.
  - It allows 5 ms of an emulated CPU's time, which a busy host can stretch. The load average was 7 when the run began. Not seen before in the journal.
  - `make aarch64-ground-test`, three times: all passed.
- **`make test64` a third time, after merging main again (J40, entry 246):** all passed but `gdb64-test`. The kernel was waiting for gdb ("[gdb] waiting for gdb on COM2"); gdb on the host could not reach QEMU's port: "Could not connect: Connection timed out". The load average was 9 when it ended. `make gdb64-test`, three times: all passed.
- **`make test64` a fourth time, after merging main again (K165, entry 247; J68, entry 248):** all passed but `gdb64-test` again, the same way. It is the flake entries 220, 228, 241 and 242 met on main before K194: the stub waits, gdb cannot connect under the load. `make gdb64-test`, three times: all passed.

## What is still missing

- **K195**, the join counter per CPU: the last cache line every queueing CPU writes.
- **Waking by number** (signals, kills) still uses the directory. A process could keep its threads' wakers instead, if those ever matter.

## Testing note

```
make kernel64-test
```

| Look for | You should see |
|---|---|
| the output of `cargo test --lib` in kernel/kernel64 | `wakes_by_waker_and_by_the_clock_need_no_directory ... ok` and `a_waker_outliving_its_thread_wakes_nothing ... ok` |

Automated: `make kernel64-test`, `make test64`.
