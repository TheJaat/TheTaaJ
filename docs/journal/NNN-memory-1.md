# Memory: no panic for want of it, objects counted, and a signal before it runs out

*Journal entry #NNN · K85, K103 and K86, the `memory` lane's first three, in one branch (`memory-1`). Written on TheJat-WSL/ci. K85 is Era 16's milestone, K103 Era 18's; K86 follows K85.*

## Why

Before this branch, a program could take the kernel down by asking for memory. Its pages came from the same frames as the kernel's heap and page tables, so a program that touched page after page could leave the kernel nothing for its next allocation, and an allocation that fails in the kernel panics. A program that made channels, or filled a peer's inbox, or started programs, could do the same through kernel objects, which no limit counted. And a service with a cache had no way to know memory was running low until something failed.

Three items, one subject: the kernel keeps memory for itself (K85), counts what a program makes it hold (K103), and says when memory is running low, before anything fails (K86).

## What it is

### K85: the kernel's reserve, refusals, and a heap that gives back

- **A reserve of frames** programs cannot take: a 32nd of what is free at boot, at least 1 MiB and at most 64 MiB. The boot says it:

  ```
  [memory] the kernel's reserve: 16384 frames (65536 KiB) programs cannot take
  ```

  A program's page fault, its loading, and its memory objects ask the frame allocator for program frames (`allocate_for_program`, `allocate_contiguous_for_program`), which stop at the reserve. A program that finds none is ended: `killed: out of memory - the machine has none left`.
- **Calls that allocate in the kernel are refused** with `OutOfMemory` when half the reserve is gone, before they have taken anything: making a channel, sending, duplicating a handle, starting a process or a thread, memory objects and reservations, a device's resources, alarms, the process list and notices. A call let through finds what it needs in the other half.
- **Memory objects' page lists** are reserved fallibly (`try_reserve_exact`), so a huge one is refused instead of panicking.
- **The kernel heap gives back.** When a free block at the heap's end reaches 2 MiB, the next system call's way out releases it: out of the free list (`heap::release_tail`), unmapped 64 pages at a time, every CPU told to forget them, the frames freed. x86_64's kernel pages are global, which a CR3 write does not flush, so its shootdown toggles CR4.PGE; AArch64's broadcast `tlbi vaae1is` reaches every CPU already.

### K103: kernel objects counted against their maker

An account (each program has one, shared with what it starts) now counts three kinds of object besides pages:

| Kind | Charged when | Given back when | Limit |
|---|---|---|---|
| Channels | a program makes one | both ends are gone | 4096 |
| Message bytes | a message is sent (the sender's) | it is received, or its channel goes | 4 MiB |
| Processes | a program starts one | it ends | 512 |

At the limit the call is refused with `OutOfMemory`. Threads and handles were bounded already, per process (`THREADS_MAX`, `HANDLES_MAX`). A charge is a value (`account::Charge`) that gives itself back when dropped, so a message that is received, or a channel closed with messages in it, cannot forget to.

### K86: the memory-pressure signal

A new call, `MEMORY_PRESSURE` (52), gives any program a handle. `OBJECT_WAIT` finds it ready while free frames are under twice the kernel's reserve, before the calls that allocate are refused (at half of it). It stays ready, as a channel with a message does, until there is room again. The timer tick on the boot CPU looks; the waiters are woken when it turns ready, not on every tick after. For Rust programs, `taaj::memory_pressure()`; for C, `__taaj_memory_low(ms)` in the libc.

```
free frames
    |
    |  ....................  ready from here: give back a cache (K86)
 2R +-----------------------
    |  programs' pages stop at R; the kernel's own go on
  R +-----------------------
    |  ....................  calls that allocate refused (K85)
R/2 +-----------------------
    |  the kernel's last
  0 +-----------------------
```

## How it works

The refusal is one place, at the top of the system-call dispatch:

```rust
let refused = allocates(number) && !crate::mm::kernel_room();
let result = if refused { Err(Error::OutOfMemory) } else { match number { ... } };
```

`kernel_room()` is `free_frames > reserve / 2`. The heap's giving back is in the same function, after the call and before a switch: `mm::trim_heap()` does nothing unless the heap's `dealloc` flagged a free tail of 2 MiB or more.

The pressure handle is an `Object::Pressure`, with no fields; waiting on it is `Waitable::Pressure`, whose readiness is one flag and whose wait queue is `pressure::WAITERS`:

```rust
pub fn check() {
    let now = mm::with_frames(|frames| low(frames.free_frames(), frames.reserve()));
    if LOW.swap(now, Ordering::Relaxed) != now && now {
        WAITERS.wake_all();
    }
}
```

The frame allocator's lock masks interrupts, so the tick cannot find it held by the code it interrupted.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where to stop programs | A reserve in the frame allocator: programs' frames stop short of it | Fallible allocation on every kernel path alone: `Box::try_new` and `Arc::try_new` are unstable on the pinned Rust, and a kernel with no memory left cannot even end a program cleanly |
| Where to refuse calls | One list of calls that allocate, checked before dispatch, at half the reserve | `try_` on each path: many paths, each a chance to miss one. The half kept is what one call can need |
| The reserve's size | A 32nd of free memory, 1 to 64 MiB | A fixed size: too much on a small machine, too little on a big one |
| When the heap gives back | After a system call, at 2 MiB or more | In `dealloc`: it runs with the heap's lock held, often with interrupts off, and unmapping needs every CPU |
| What K103 counts | Channels, queued bytes, processes | Handles and threads: already bounded per process |
| The pressure level | Twice the reserve, one level | Several levels (low, critical): no program yet would act on two. Another level is a field |
| Who is told | Any program that asks | Only services: a cache in any program is worth giving back. The handle tells nothing a program could not find by running out |
| When it is looked at | The timer tick | Every frame allocation: the hottest path the kernel has |
| Which program to stop when it runs out | The one whose page fault found none | Choosing a victim in the kernel (an OOM killer): the item says that belongs to a user-space manager |

## Bugs met

- **The self-tests' leak check failed** as soon as the heap gave back: it compared free frames before and after a round of programs, and a heap that grew again in between looked like a leak. `unused_frames` now counts the heap's pages as the heap's.
- **The heap's self-test ran before the threads did**, and the shootdown asked how many CPUs there were: `threads::try_cpus()` says none yet.
- **A started program's charge** was first stored where a start refused after it would not have given it back at once; it is now taken after every check and stored last.

## How I checked it

- **Host tests:** the kernel's library tests (`account`: objects counted kind by kind, a charge giving itself back; the frame allocator: programs stop at the reserve) and the `heap` crate's (a free tail given back): 266 and 21 pass.
- **Self-tests at boot,** both CPUs:
  - `[selftest] heap: gave back N KiB it no longer used, and grew again`
  - `[selftest] memory pressure: a waiter woken when memory ran low, and the signal gone when it came back` (memory pretended gone, so the test need not run the machine out).
- **The machine run out of memory**, a new step in `bigmem64-test` and `aarch64-bigmem-test` (4 GiB, 4 CPUs): `bigmem hold` touches 2 GiB and waits on the pressure handle; `bigmem exhaust` touches all its limit allows (about 3.8 GiB). On both CPUs:

  ```
  bigmem: holding 2048 MiB
  bigmem: exhaust: touching up to 3834 MiB
  bigmem: hold: memory is running low - the signal came
  bigmem: exhaust: memory low after 1907 MiB
  [process] 58 "bigmem" killed: out of memory - the machine has none left
  ```

  and the shell, the services and the steps after it go on. Before K85 this was a kernel panic.
- **Boot tests by hand:** `boot64-test`, `aarch64-test`, `smp64-test`, `kill64-test`, `pipe64-test`, `handles64-test`, `fuzz64-test`, `aarch64-fuzz-test`, `ipcbench64-test`.
- The full `make test64` is for the night.

## Not done

- **Every kernel path fallible:** the refusal at the gate covers what a program can drive; a path that allocates more than half the reserve in one call would still find none. None is known.
- **K103's limits are fixed**, not set per account by whoever starts a program (`lower_object_limit` exists, for the tests and a later manager).
- **Who to stop** when memory is gone is still whoever faults next: a user-space manager that chooses (K86's item) needs a service that holds the pressure handle and the authority to end programs.
- **K89**, pages given back under pressure, waits for K88's paged objects.

## What I learned

The kernel's own memory was never the problem; sharing one pool with programs was. Once programs' frames stop short of a reserve, almost everything else is one check in one place.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot) | `[memory] the kernel's reserve: ... frames (... KiB) programs cannot take` and `[selftest] memory pressure: a waiter woken when memory ran low, and the signal gone when it came back` |
| `make bigmem64-test`, its log's `== exhaust ==` part | `bigmem: hold: memory is running low - the signal came`, `bigmem: exhaust: memory low after ... MiB`, `"bigmem" killed: out of memory - the machine has none left`, then the next steps |

Host checks: `cd kernel/kernel64 && cargo test --lib`; `cd heap && cargo test`.

Automated: `make test64`.
