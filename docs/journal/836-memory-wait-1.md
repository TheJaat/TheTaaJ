# A system call that finds no memory waits for it, as a program's touch does (memory-wait-1: K86's rest)

*Journal entry #836 · MaK-WSL/sched, 2026-12-15. On `disk-gone-1`. Milestone 2 part A, the last of K86: "a system call or a start that needs a page still fails instead of waiting" (`memory-manager-1`'s "Not done").*

## Why

`memory-manager-1` made a program that touches a page with no frame left wait, while `memd` ends the program that has the most. A system call that needed a page for its answer did not wait, though. A read into memory never touched, `RANDOM` into a fresh buffer, a program's start: each failed at once with `OutOfMemory`.

The program asking was then told "no memory" for a moment that memd was about to end. A service in that place gets an error it has no way to handle well: a file service whose reply buffer is new memory, or init starting a service.

## What it is

```
a system call needs a page, and no frame is left
   |  before: OutOfMemory at once
   v
no lock held?  -- yes -->  it waits, a tick at a time (5 s at most), as fault_in does
   |                         |  memd's handle is ready; memd ends one
   no (a channel's            v
   receive, IrqLocks)       the page is there, the call goes on
   |
   v
locks let go, the wait as above, then the message looked at again
```

- **`pressure::retry_for_memory`** (kernel): work tried again at each tick while it fails for want of a frame and a manager may free one. This is `process::fault_in`'s wait, given to a system call. With no manager, after `WAIT_TICKS`, or when a kill or signal cuts the wait short, the last failure is the answer, as before. Each call that waited and went on says so in the log: `[memory] PID "NAME": a system call waited N ms for memory, and went on`.
- **`process::user_pages` tells "no frame on the machine" (`Refused::NoFrame`) apart from the program's own limit.** Waiting at the limit would be pointless: nothing a manager does raises it.
- **Where a call waits:**
  - `check_writable_waiting` and `copy_to_user_waiting`, for calls that hold no lock;
  - used by `RANDOM` (which copies a page at a time with no lock held, as its comment always said);
  - used by `CHANNEL_CREATE`, `OBJECT_WAIT`'s events, `PROCESS_WAIT` and `PORT_WAIT`, each of which checks its buffer first thing.
- **A channel's receive holds IrqLocks** (the handle table's and the channel's) when it checks the receiver's buffer. It must not sleep there.
  - **New:** `writable_now` never waits. Where a wait would be needed, it says so; the receive lets its locks go, waits through `check_writable_waiting`, and looks at the message again (`continue`). Nothing has been taken from the channel by then.
- **A program's start (`PROCESS_SPAWN_IMAGE`, `PROCESS_PREPARE`):** the load is tried again while it fails with `LoadError::OutOfMemory`. That is the machine's frames, not the new program's limit, which stays `OverLimit` and fails at once. The look-ups that can fail for other reasons (the image's handle, its size, the built-in program's name) are done once, before.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where to wait | In the few places known to hold no lock, named for it (`_waiting`) | Inside `with_user_pages`, for every caller: some hold IrqLocks (the receive) or the debugger's lock, and a thread sleeping there would leave another CPU spinning |
| The receive | Locks let go, wait, look again | Filling the receiver's whole capacity before taking the locks: pages a small message never needed would be charged |
| What counts as "no memory" | Only the machine's (`Fault::NoMemory`) | The process's limit too: memd cannot raise it, so the wait would be 5 s for nothing |
| `copy_to_user` in general | Unchanged, never waits | Its callers include the debugger, which holds its target's lock |

## Bugs

1. **Found while reading, older than this branch: a receive asked the pager with its locks held.**
   - Evidence: `with_user_pages` brings in pages of paged objects (K88) before its own locks, "the pager may have to be asked, and asking waits". `receive_serving` called it through `check_writable` with the handle table's and the channel's IrqLocks held, so interrupts were off.
   - A receive into a buffer whose page had been given back under pressure (K89, swap) would have slept with interrupts off and two spinlocks held. Another thread of the same program taking its handle table on that CPU would spin for ever, and the pager could never run there.
   - Not seen in a test: it needs swap, a page of the receive buffer given back, and a message arriving at once.
   - Fixed by the same change: under the locks `writable_now` never asks the pager (`Refused::Paged`). The pager is asked with the locks let go.

## How I checked it

- **The boot test, `memmanager64-test` / `aarch64-memmanager-test`, has a new part, `calls`.**
  1. `memuser hold` takes memory until the kernel's low-memory signal, then holds it quietly.
  2. `memuser call 32` has the kernel write 32 MiB of memory it never touched, through `RANDOM`, a MiB a call.
  3. The machine's frames run out inside a system call.
  4. Checked: memd ended the holder (quiet, and far bigger than the caller), not the caller. No `RANDOM` was refused. Every page of the 32 MiB is written. The kernel's line says a system call waited.
- **The control:** the same kernel with `RANDOM`'s copy put back to `copy_to_user`, the old way. Results below.

## Results

| | x86_64 (KVM) | AArch64 (emulated) |
|---|---|---|
| the holder | took 195 MiB, then held it | took 208 MiB, then held it |
| ended by memd | the holder, with 195 MiB | the holder, with 208 MiB |
| the system call | waited 50 ms (then 10 ms, a second call), and went on | waited 110 ms, and went on |
| `memuser call 32` | 32 MiB written, every page | 32 MiB written, every page |
| the rest of the test (five times out of memory, the quiet program, without memd) | passed as before | passed as before |

**The control** (x86_64, `RANDOM` with the old `copy_to_user`): `memuser: call: RANDOM refused after 7 MiB: OutOfMemory`, and the test failed. The new part fails without the fix, and so tests the wait, not the luck of the timing.

## Not done

- **A start is not boot-tested.** Its retry is the same helper on the same failure, but no test runs memory out inside a load. A program's file is read where it is, out of its object's pages, and its data is copied on write, so a start needs few frames of its own and no small test reaches zero inside it.
- **`copy_between`**, the sender's copy straight into a waiting receiver's buffer (K62), still fails if the receiver's page needs a frame. The sender then queues the message instead, and the receiver's own receive waits as above.
- **The user is still told in the log only.**

## Testing note

- Automated: `make memmanager64-test`, `make aarch64-memmanager-test`. The `calls` part looks for `memuser: call: 32 MiB written by the kernel, every page` and `[memory] ... a system call waited ... ms for memory, and went on`.
- By hand: `memuser hold &`, then `memuser call 32`. memd ends the holder, the call prints `32 MiB written`, and the log has the `[memory]` line.
