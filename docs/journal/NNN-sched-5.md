# A call on the caller's CPU both ways (K192, K199), the night's stalls explained, and the firmware that hangs

*Journal entry #NNN · MaK-WSL/sched, 2026-12-03. The user's list of 2026-12-03 (the branches left from 2026-12-02's, in the order the user agreed): `sched-5` is K192, K157, J59's rest, and the machine-wide stall seen in the night tests (K?-blk-stall). K199 came here from `sched-contexts-2`: it is K192's other half.*

## Why

The night test of 2026-12-02 retried a part in most of its 31 runs. The failures looked like one stall: services that stopped answering together, `CPU 0 had no tick for ... ms`, the SMP self-test's `threads did not run on every CPU`. If it was the kernel, it was a bug; if not, it was a cost on every night.

## K192 and K199: a call's request and its answer stay on one CPU

**What was slow:** a `channel_call` between two programs, measured by `ipcbench64-test` under KVM:
- on 1 CPU, 6-9 us;
- on 2 CPUs, 38 and 58 us (main, entry 309, two runs).

**Why:** each call crossed CPUs twice. The request woke the waiting server where it last ran, an idling CPU, which needs an interrupt from one CPU to another. Then the answer woke the client the same way. Under this nested KVM (WSL2) one such interrupt costs 25-56 us (entry 181). The caller's own CPU, meanwhile, was about to have nothing to do: the caller waits for the answer.

**What changed:**
- **A sync wake-up** (`sched.rs`, `wake_by_sync`, Linux's name; it is also "wake-affine"):
  - the woken thread is queued on the waker's CPU, and no other CPU is interrupted;
  - when the waker waits, that CPU runs it: no interrupt, the same cache.
- **Its safety net** (`sync_release`): a waker that does not wait after all would keep the woken thread a whole slice. So the scheduler keeps the thread a sync wake-up queued. If it still waits in a queue at the release, it is offered exactly as `enqueue` would have: to an idling CPU, or to one running somebody less important. A thread already run, or blocked again, needs nothing.
- **The request (K192):** a call's request (it lends, K65) wakes its first waiter sync. The release is at the end of that same system call: the caller waits for the answer within it.
- **The answer (K199):** a thread serving a call (`Thread::serving`, set when it takes a call's request, cleared when it waits with none left) sends most likely the answer its caller waits for. That send wakes its first waiter sync too.
  - The server's next step is to wait for its next request, but in its *next* system call: there is no "answer and wait" call.
  - So that release comes at the end of the next system call, or at the next tick. A server that answers and then computes holds its caller up a slice at most.
- Only the first waiter: a pool's other threads, which will find the message taken, are woken as before.

**Measured** (`ipcbench64-test`, KVM, two runs each):

| `channel_call`, 2 CPUs | median | 99% |
|---|---|---|
| main (entry 309) | 38 305 ns, 58 199 ns | 136 278 ns, 160 740 ns |
| the request only (K192) | 36 130 ns, 34 500 ns | 121 696 ns, 114 491 ns |
| request and answer (K192, K199) | 9 438 ns, 7 109 ns | 34 200 ns, 20 579 ns |
| 1 CPU, for comparison | 7 735 ns, 8 002 ns | |

- With the request alone, one crossing was left, and the gain was small.
- With both, a call between two programs on 2 CPUs costs what it costs on one.
- Four clients and a pool: 9 788 -> 12 489 requests/s (one server thread), 22 931 -> 28 504 (four).
- The plain `send` and `receive` round trips (ipcbench's first column) are unchanged, 44-51 us: they are not calls, and nothing says that their sender will wait.

**Host tests** (`sched.rs`): a sync wake-up queues the thread on the waker's CPU and interrupts nobody, and the waker's wait runs it; a waker that does not wait releases it to the idling CPU, which takes it from the waker's queue; a thread that may not run on the waker's CPU is woken as any.

## J59: a cancel reaches a thread already waiting, and cleanup handlers

**Before:** `pthread_cancel` only set a flag. A thread was cancelled at the *start* of `pthread_cond_wait`, `sem_wait` or `pthread_join`, never inside one: TheTaaJ could not interrupt one thread's wait without a signal to the whole process. And there was no `pthread_cleanup_push`, so a thread cancelled in `pthread_cond_wait` would have ended holding the mutex, with nothing to let it go.

**What changed:**
- **A new system call, THREAD_INTERRUPT (67):** a thread of this process (its kernel number) stops its wait - a futex wait, a sleep, a wait on handles end with Interrupted.
  - A thread waiting for nothing yet has its *next* wait ended so, once: a request kept on the process (`ask_interrupt`, `take_interrupt`) and looked at where every wait already looks for a signal (`threads::interrupted`). That closes the race of a wake-up that comes just before the wait begins.
  - Asked, then woken: a wait already asleep wakes and finds the request.
  - Only the caller's own threads; a request never taken goes with its thread at its end.
- **libc `pthread_cancel`:** sets the flag, then interrupts the thread - unless it has cancelling disabled, when it would only look, find itself not to end, and wait again.
- **The three waits** (`pthread_cond_wait`, `sem_wait`, `pthread_join`) wait with `taaj::futex_wait_ns_once` and look (`pthread_testcancel`) after each wake-up. A cancelled `pthread_cond_wait` ends with the mutex taken again, as POSIX has it.
- **`pthread_cleanup_push` and `pthread_cleanup_pop`:** a macro pair around a record on the caller's stack (`struct __taaj_cleanup`), as musl does. `pthread_exit` - and so a cancel - runs the handlers, the last pushed first, before the thread-specific data's destructors.

**Checks** (`threads.c`, in `thread64-test` and `aarch64-thread-test`; 44 -> 51):
- a thread in `pthread_cond_wait`, cancelled: it ends with PTHREAD_CANCELED, its cleanup handler runs, and the mutex it took back is let go by the handler;
- in `sem_wait`: it ends, its handler runs;
- in `pthread_join` of a thread that waits for ever: it ends, and that thread can still be joined;
- with cancelling disabled: the wait is not cut short; the cancel comes at the next cancellation point after;
- `pthread_cleanup_pop(0)` runs nothing, `pop(1)` runs the handler.

## J59: robust mutexes

**What they are:** a robust mutex whose owner ends holding it is not lost.
- The next to lock it gets it, with EOWNERDEAD.
- It then says it consistent (`pthread_mutex_consistent`) once it has put right what the mutex guards. Or it unlocks without that, and every later lock fails with ENOTRECOVERABLE.

**How, in libc, for one program's threads:**
- `pthread_mutexattr_setrobust`, `getrobust`, `pthread_mutex_consistent`.
- A robust mutex taken goes on its thread's list. At the thread's end (`pthread_exit`: a return, a cancel, an exit), each one still held is marked OWNER_DEAD and every waiter is woken.
- The lock, the trylock and a condition's wait take an OWNER_DEAD mutex with EOWNERDEAD, and refuse a NOT_RECOVERABLE one. A condition's wait keeps an inconsistent mutex inconsistent across the wait.
- Flags in the state word, above the owner's id: OWNER_DEAD, INCONSISTENT, NOT_RECOVERABLE. The robust bit sits in the kind, beside the type.

**Not between programs:** a robust mutex in memory two programs share would need the kernel to know who holds it, as Linux's robust futex list does. TheTaaJ's futexes are each program's own (keyed by process), so a mutex shared between programs is not there yet either.

**Checks** (`threads.c`; 51 -> 59, both machines):
- a robust mutex's owner ends while another thread waits on it: that thread is woken with EOWNERDEAD;
- it ends holding it too: the next lock is EOWNERDEAD again;
- made consistent, it is an ordinary mutex: unlocked, locked;
- `pthread_mutex_trylock` on one whose owner ended: EOWNERDEAD; unlocked without being made consistent: ENOTRECOVERABLE;
- `pthread_mutex_consistent` on a mutex that is not robust: EINVAL.

## The stall: the host, not the kernel

**It is not in TheTaaJ's kernel:**
- 280 boots of main (entry 309) to the SMP self-test passed: 80 at 2 CPUs and 80 at 4 under KVM; 80 under KVM and 40 under TCG with every host CPU kept busy.
- The night logs put the stalls of *different* machines in the same second. In `sched-4`'s try 11, at 14:47 into the run, eight machines (separate QEMUs, separate tests) each said `CPU 0 had no tick` for 260 to 1010 ms; four services were stopped by init in that second. Machines do not share a kernel bug; they share the host.

**The host:** MaK-WSL is a WSL2 machine with 11.5 GiB, and `/tmp` is a 5.8 GiB tmpfs in that memory.
- Since it started (5 days), its processes were all stalled for memory 214 s in all (`/proc/pressure/memory`, "full"), with 380 000 compaction stalls and 154 000 direct reclaims. Swap was 2.4 of 3 GiB used.
- Transparent huge pages are `madvise` for both use and defrag, and QEMU asks for them on guest memory: a vCPU touching new guest memory compacts host memory itself, and stands still meanwhile.
- One `make test64`, sampled every second (`scratchpad/psi-sample.sh`): at 07:52-07:54, free memory went down to 90 MiB, with up to 629 compactions and 250 ms of full stall in a second; `aarch64-gui-test` was running then and failed (a resize typed by keys that did not happen in time).

**What to change** is the host's, not the repository's: see "What is still missing".

## The firmware that hangs

`aarch64-uefi-test`'s boot at level 2 failed in that same run, and in `sched-4`'s try 12: the firmware's banner, then nothing for 60 s.
- Alone, the boot takes 15 s, with 5 s at most without output (3 boots).
- 16 boots, 8 at once, each with its own copy of the ESP: 3 hung after the banner (60 s limit), and 2 of 16 again with a 240 s limit - hung, not slow. Where they stopped: after the banner, before `BdsDxe` starts any loader. Nothing of TheTaaJ has run then.
- With QEMU's single thread for all CPUs (`-accel tcg,thread=single`), 16 of 16 got past the firmware: the hang is in AAVMF or QEMU under multi-threaded TCG.
- **Fix:** `aarch64-uefi-test.sh`'s three boots through the firmware go through `uefi_boot`, which boots once more - and says so - when the firmware never started the loader. A hang after `BdsDxe: starting` still fails.
- **Proof:** a stand-in for `aarch64-boot.sh`: a firmware hang then a boot passes after 2 boots; a hang after the loader started fails after 1. `aarch64-uefi-test` passed 3 times with 12 host CPUs kept busy.

## What changed

- `sched.rs`: `wake_by_sync`, `enqueue_sync`, `sync_release`, `Cpu::sync_woken`; three host tests.
- `threads.rs`: `WaitQueue::wake_all_lending` wakes its first waiter sync; `wake_all_answering`; `Thread::serving`, `answering`; `SYNC_WOKEN` (released at the end of a system call, or the next, or at a tick).
- `abi`: THREAD_INTERRUPT (67). `process.rs`: `ask_interrupt`, `take_interrupt`, dropped at a thread's end. `threads.rs`: `interrupted` looks at it too. `ipc.rs`: `thread_interrupt`.
- libc: robust mutexes (`pthread_mutexattr_setrobust`/`getrobust`, `pthread_mutex_consistent`; the state's flags; each thread's list).
- `user/src/lib.rs`: `thread_interrupt`, `futex_wait_ns_once`. libc: `pthread_cancel` interrupts; the three waits look after each wake-up; `pthread_cleanup_push`/`pop` (`pthread.h`, `__taaj_cleanup_push`/`pop`).
- `ipc.rs`: a sent message wakes as an answer when its sender serves a call (`readable_after_send`), in both the queued and the one-copy path.
- `aarch64-uefi-test.sh`: `uefi_boot`, above.

## How I checked it

As above, per part.

## Bugs

**J59's first try hung `thread64-test`.** The cancelled thread took the interrupt (a kernel trace said so), but its `pthread_cond_wait` never returned and its cleanup handler never ran. Cause: `taaj::futex_wait_ns` makes a wait again whenever it ends Interrupted - right for a signal, whose handler has already run (POSIX's SA_RESTART), and what every other caller expects. The cancellable waits now use `futex_wait_ns_once`, which returns Interrupted, look for a cancel, and wait again themselves. Proof: the five checks above, on both machines.

**1. A test lesson: a loop of boots shared one ESP image.** My first loop of 32 boots gave 28 "hangs": QEMU refused the ESP to all but one (`Failed to get "write" lock`). Each boot now gets its own copy; and 64 MiB of firmware variables per boot filled `/tmp` (tmpfs, memory) - loops of firmware boots there are kept to 16.

## What is still missing

- **Named semaphores, and robust mutexes between programs** (J59's rest): both need futexes in memory two programs share - keyed by the memory object, not by the process, their page kept while waited on (K88's pager may drop pages now). That is K?-shared-futex, new; `sem_open` still says ENOSYS.
- **K157** (CPU idle states and frequency): the C-states are ACPI's `_CST`, so it follows K13's AML interpreter (`devices-acpi-2`); QEMU still has none.
- **A call switched inside one system call** (seL4's "reply and receive"): K199 is done as the same CPU, not one call. A server's answer and its wait for the next request are two calls, so the answer's wake-up is released one call later.

- **The host's memory: done on MaK-WSL, outside the repository.** The user chose (2026-12-03) huge-page defrag `defer+madvise`: compaction is left to `kcompactd`, never done by the faulting thread, so a QEMU vCPU no longer stands still for it. Set at every start by a systemd unit (`thp-defrag.service`), written in MaK-WSL's local notes. Not KVM's and not the repository's: The-Jat's machines keep their own settings. Whether the stalls are gone is for this branch's night test to show (`CPU 0 had no tick` and `has not answered` lines past the 8 that tests cause on purpose).

## Testing note

`threads: N checks` in `thread64-test` and `aarch64-thread-test`: 59 since this entry (cancels inside waits, cleanup handlers, robust mutexes). `ipcbench`'s `channel_call` line on 2 CPUs: about what it is on 1 since this entry (K192, K199); the plain send-and-receive round trips are not calls, and cross CPUs as before.

`the firmware stopped before starting the loader: booted again` in `aarch64-uefi-test`'s output: AAVMF hung after its banner under multi-threaded TCG (this entry); the boot was made again.
