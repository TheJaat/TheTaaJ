# A thread at pthread_create's gate blocks every signal (threads-sched-2)

*Journal entry #1098 · MaK-WSL/sched, 2026-12-19. On `threads-sched-1` (fc022674e, TheKernel dc35ab2).*

## Why

threads-sched-1 made a thread created with a scheduling attribute wait at a gate until its creator has set its policy (GATE_GO) or found it may not (GATE_DROP), so that "nothing of the program's runs on this thread" before then. TheJat-WSL's review (mail 302):

> "a gated thread starts with its creator's signal mask. So a process-directed signal can run one of the program's handlers on it before GATE_GO or GATE_DROP. Then 'nothing of the program's runs on this thread' in begin's comment is not quite true. Holding every signal while it waits fixes that: give it a full mask in `__taaj_signal_thread_new` when the gate is set, and the creator's at GO."

threads.rs is TheJat-WSL's file; they allowed this change in the same mail.

## What changed

TheTaaJ only (the kernel is unchanged).

libc's signal.c:
- `__taaj_signal_thread_new(sigset_t *hold)`: with `hold` null (every thread without a gate), the slot gets the creator's mask, as before. With `hold` set, the creator's mask is read now - at pthread_create, as POSIX has it - and stored in `*hold`, and the slot starts with every blockable signal blocked (`~UNBLOCKABLE`). No `tell_kernel` is needed: the kernel's list of caught signals depends on what every thread blocks, and a full mask takes nothing away from that.
- `__taaj_signal_thread_go(mask)`: `sigprocmask(SIG_SETMASK, &mask, 0)` on the running thread - its creator's mask becomes its own, the kernel is told, and what waited for it or for the process and is unblocked now runs (`deliver_pending`), before the program's start function.

libc's threads.rs (TheJat-WSL's, under their yes):
- `Thread::start_mask`: a gated thread's mask to be.
- `pthread_create` passes `hold` only when the thread is gated (`level.is_some()`), and stores the mask it gets back in the record before the thread starts.
- `begin`: at GATE_GO it calls `__taaj_signal_thread_go(start_mask)` before the start function; at GATE_DROP it ends with every signal still blocked. A gate of 0 (no gate) goes on as before - plain pthread_create costs nothing more: a null pointer instead of no argument.

clib.c (additions only): `gated_handler`, `gated_sender`, `gated_mask_seen` and two checks in the scheduling part (below).

### Where a signal goes meanwhile

Nothing new: a gated thread is a thread blocking every signal. If the kernel hands it one sent to the process, `route` hands it to a thread that takes it, or keeps it in the process's pending set; any thread that unblocks it later - the gated thread at GO included - delivers it (`deliver_pending`). One sent to the gated thread itself (`pthread_kill` with the pthread_t pthread_create wrote) waits in its own pending set: run at GO, gone with it at DROP, where the thread never was the program's (POSIX leaves `*thread` undefined when pthread_create fails). `takes` and `another_takes` read each slot's mask, so no hand-off ever picks the gated thread.

### The creator's mask, when

Read inside `__taaj_signal_thread_new`, before the thread exists, not at GO: a handler on the creator between the two could change the creator's mask for a moment (handlers restore it, but a program's handler may call sigprocmask), and POSIX says the new thread inherits the mask the creator had at pthread_create.

## Bugs

### A handler could run on a thread waiting at its gate

- Evidence: TheJat-WSL's review of threads-sched-1 (mail 302), from the code: `__taaj_signal_thread_new` copied the creator's mask into every new slot, gated or not; threads-sched-1's own journal said it too ("A signal for the whole process may be handled on a new thread while it waits at its gate").
- Cause: the gate held back only the start function. The kernel gives a caught signal to whichever thread of the process goes back to user mode first, and signal.c runs it there unless that thread blocks it - so a gated thread, with its creator's mask, ran the program's handler on itself before its policy was set, or before ending refused (GATE_DROP), on a thread that never was the program's.
- Fix: the gated thread's slot starts with every signal blocked; the creator's mask, read at pthread_create, is kept in the record and set at GATE_GO.
- Proof: by construction - signal.c runs a handler on a thread only when that thread does not block the signal (`deliver` is reached through `route` and `deliver_pending`, both of which check the thread's mask; faults, the exception, cannot happen in the gate's loop). clib's new check (below) sends SIGUSR1 to the process every half millisecond while 20 refused threads wait at their gates, and fails if the handler runs on any thread but the main one. Not booted here (development only); its test is named in the Testing note.

## Tests

- `make cprogs64` and `make cprogs-aarch64` (under the test lock): libc and every C program, no warning.
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, for x86_64 and `--target aarch64-unknown-none`: clean.
- clippy's two safety lints (unsafe-check's) over libc for x86_64 and AArch64: clean.
- `make libc-test` (libc's host tests): passes. signal.c and threads.rs have no host tests - threads.rs's tests are not built by any target, and signal.c needs the kernel's calls - so the rule is checked in clib, not on the host.
- clib's new checks (they run in the boots, not here):
  - a gated thread (EXPLICIT SCHED_OTHER 0) made while its creator blocks SIGUSR2 starts its function with SIGUSR2 blocked and SIGUSR1 and SIGTERM not - its creator's mask, not the full one it waited with;
  - a sender thread (blocking SIGUSR1 itself) sends SIGUSR1 to the process every 0.5 ms while the main thread makes 20 threads pthread_create refuses (EXPLICIT SCHED_RR 50: EPERM): all 20 refused, the handler ran, only ever on the main thread, and no refused thread ran its start function. Before the fix, a refused thread could take one at its gate and run the handler; with it, it cannot (that is a race, so the check may pass on the old code too - it catches the bug when it shows, and never fails on the fixed code).

## What is still missing

- A kernel THREAD_CREATE taking a priority (threads-sched-1's note) would remove the gate, and this change with it.
- The gated thread still takes signals from the kernel and hands them on (signal.c's `hand_off`), as any thread blocking them does: up to a tick's delay for the thread that takes them. Refusing them in the kernel too (SIGNALS_REFUSE) while gated would save that, at one more system call each side of the gate; not worth it for a wait this short.

## The goals

POSIX's promise kept to the letter: a thread created with scheduling attributes runs none of the program's code - its start function or a signal handler - until its policy is set, and none at all if it is refused; it starts with the mask its creator had at pthread_create; and ordinary pthread_create is as cheap as before.

## Testing note

The boots that run clib: `boot64-test` (clib64) and `aarch64-test` (aarch64-clib) - EXPECT_C's "library: N checks, all passed"; a failed check names itself ("a gated thread starts with its creator's mask", "a process signal sent while threads wait at the gate: handled, never on them").
