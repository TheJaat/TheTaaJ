# ctest's lost child: a signal handler that waited for its own thread's lock, and an end told in the wrong order (wake-lost-1)

*Journal entry #465 · wake-lost-1, written on MaK-WSL (sched), 2026-12-11/12. TheJat-WSL's mailbox posts 37 and 38. Built on `night-b2` (TheTaaJ 74582c9cb, TheKernel 5917f70) for tonight; both bugs are on `main` too, and the fixes belong there (see "Which branch").*

## Why

TheJat-WSL found that ctest on TheTaaJ hangs about 1 run in 3: a child ends, and ctest's only thread, waiting in `poll()` on the child's output pipe and libuv's signal pipe, never goes on. Both CPUs sit in the idle loop (mailbox 37, `attachments/cmake-3-trace/` on `mailbox`). Their traced ctest showed no `handler` line and no `polled` line after the child's end, so it looked as if both wake-ups - the SIGCHLD and the pipe's writer closing - were lost together in the kernel.

Then (mailbox 38) they found a second, separate cause: the kernel sent SIGCHLD before it published the exit code, so a SIGCHLD handler on another CPU could call `waitpid(WNOHANG)`, get 0, and never be told again.

## What it is

1. **libc: no signal handler runs on a thread that holds the descriptor table's lock** (mailbox 37's real cause - not a kernel wake-up at all):
   - `libc/src/descriptors.rs`, `with`: the thread says it is in a part where no handler may run (`threads::signals_wait`) before it takes the table's lock, and says it has left after it lets the lock go (`signals_go`). A signal that comes in between waits in signal.c's `pending`, as a blocked one does, and is delivered as `with` ends (`__taaj_signal_run_waiting`).
   - `libc/src/threads.rs`: the per-thread count `signals_wait` in the thread's record, and `__taaj_signals_must_wait` for signal.c.
   - `libc/c/signal.c`, `__taaj_signal_dispatch`: a signal that comes while the count is not 0 is kept pending (not a fault: its instruction would only fault again); `__taaj_signal_run_waiting` delivers what waited.
   - `libc/src/signals.rs`, `__taaj_signal_setup`: makes the table only the first time (`descriptors::made`). It runs at every signal's delivery (signal.c's `tell_kernel`), and took the table's lock every time.
2. **Kernel: an end's code before its watchers' signals, and no reader sees the code until every signal is sent** (mailbox 38):
   - `kernel64/src/ends.rs` (new, host-tested): `end(publish, tell, told)` - the code published, the signals sent, then the end marked told; `seen(look, told)` - a reader that finds the code waits for the mark.
   - `process.rs`, `end_current`: the three steps with interrupts off; the code published under the notify list's lock, in the same hold that takes the list. `Process::told`; `exit_code()` goes through `ends::seen`.
3. **`wake64-test`**: `kernel64/scripts/wakestress.c` and `wake-test.sh` - what ctest does with each test, 3000 times over (`WAKE_CHILDREN` for more): a single-threaded parent with a SIGCHLD handler that writes to a pipe of its own, a child whose standard output is another pipe, `poll()` on the two with libuv's `INT_MAX` timeout, `waitpid(WNOHANG)` when the handler has said so. A SIGCHLD that comes before its child can be reaped (mailbox 38) is said and counted; a hang (mailbox 37) stops the progress lines.

## Design decisions

| Decision | Instead of | Why |
|---|---|---|
| Hold handlers off while the table's lock is held | Making every handler-reachable function lock-free; or blocking signals in the kernel around the lock (a system call each way) | `with` is short and takes no system call of its own; a per-thread count is two atomic operations. libc already keeps a blocked signal pending and delivers it when unblocked - this is the same path, for a reason of libc's own. |
| Count from before the lock to after the unlock | Only while the lock is held | A signal between "count up" and "lock taken", or between "unlock" and "count down", would otherwise find the lock taken by its own thread. |
| Faults are not held off | Holding every signal | A fault's instruction runs again and faults again: it must be handled (or end the program) at once, as before. |
| Code, signals, then a "told" mark, the readers waiting for the mark | Signals first (entry 105) or code first (before it) | Each two-step order breaks one of the two rules (entry 105's: a waitid returns only with its SIGCHLD pending; mailbox 38's: a SIGCHLD handler finds the code). `ends.rs`'s host test shows each old order breaking its rule, and the new one keeping both. |
| Readers spin for the mark | Sleeping on EXITS | The ending thread does the three steps with its interrupts off and nothing in them waits, so a reader on its CPU cannot run in between and one on another CPU waits a few microseconds. A sleeping wait would be cut short by the very SIGCHLD it waits for. The watchers' references are dropped after the interrupts are back on: a last reference would free a process's tables. |

## Bugs

### 1. ctest's hang (mailbox 37): a signal handler waited for a lock its own thread held

**Evidence.** `wake64-test` (new) reproduced the hang on night-b2's kernel: the parent stopped after 118 children in one boot, and after 2301, 1854 and 1144 in three more (the last two with fix 2 already in) - never a line said, both CPUs halted (`wake64.log.cpus`: HLT on both), exactly mailbox 37's picture. A local thread dump (a kernel patch not committed: every thread, its scheduler state and the system call it was in, printed once all CPUs had idled 3 s) showed the parent's only thread **Blocked in FUTEX_WAIT** (call 29), no signal pending, SIGCHLD caught. Not in the poll's wait: the kernel had woken it. The futex word was at 0x436080, inside libc's `descriptors::STATE` (0x436040, 0x48 bytes: its `Lock` at the end), and the return addresses on the user stack, looked up in an unstripped link of the same program (byte for byte the same layout), were `taaj::futex_wait` <- `__taaj_signal_setup` <- `deliver` <- `__taaj_signal_entry`'s fxsave path.

**Cause.** A signal is delivered wherever the thread is: at the end of any system call, or of an interrupt that came while it ran its own code. libc's `deliver` (signal.c) calls `tell_kernel` before the handler, to say the signal is now blocked - and `tell_kernel` calls `__taaj_signal_setup`, which did

```rust
    if caught != 0 {
        crate::descriptors::with(|_| ());
    }
```

on every call (K63's fix 2, bc87988a: meant to make the table once, when a handler is set). When the SIGCHLD came while the main thread was inside `descriptors::with` - `poll`'s scan looks every descriptor up there, so does `read`, `write` and `close` - its delivery waited for the table's lock, which the interrupted code on the same thread held: for ever. With that call gone, the handler's own `write()` to the signal pipe (libuv's, and wakestress's) would hang the same way, a few lines later: `write` looks the descriptor up in the same table. In ctest the trace's `handler` line is printed by the handler, so it never came; nor did `polled`, as the thread never got back to `poll`.

**Fix.** Item 1 of "What it is": no handler runs on a thread inside `with`; what comes meanwhile is delivered as it leaves. And `__taaj_signal_setup` makes the table only once.

**Proof.** `make wake64-test`, two CPUs under KVM, one boot each, under the test lock (night-b2's FP self-test left out locally, bug 3):

| libc | Kernel | Children | Result |
|---|---|---|---|
| as it was | night-b2 (5917f70) | 3000 asked | hung after 118 |
| as it was | with fix 2 | 3000 | hung after 2301 |
| as it was | with fix 2 + the thread dump | 6000 | hung after 1854, then 1144 (the dumps above) |
| fixed | with fix 2 | 10000 | all reaped, none early |
| fixed | with fix 2 | 20000 | all reaped, none early |

Then, on the same build: `ground64-test` (entry 105's check: every SIGCHLD handled before its `waitid` returned, in its 52), `pipe64-test` (119 checks), `thread64-test` (64), `basics64-test` (47, Ctrl+C to a waiting program's handler) - all passed. `cargo test --lib` in `kernel/kernel64`: 496 passed.

### 2. A SIGCHLD before its child's exit code (mailbox 38)

**Evidence.** TheJat-WSL's clib check (a SIGCHLD handler that calls `waitpid(WNOHANG)` must find the child) failed once in 50 children in boot64. `ends.rs`'s host test, the two old orders: with the signal first (entry 105 to now), handlers found no end in the gap (`each_old_order_breaks_one_rule`).

**Cause.** `end_current` (process.rs) sent the watchers' signals, then stored the exit code - the order journal entry 105 chose so that a parent's `waitid` cannot return before its SIGCHLD is pending. A handler on another CPU runs as soon as its signal is sent, and its `waitpid(WNOHANG)` looked in the gap: no code yet, 0, and no second SIGCHLD ever comes.

**Fix.** Item 2 of "What it is": the code, the signals, then the mark; `exit_code()` waits for the mark. Every reader then sees no end, or the end with every signal already sent.

**Proof.** `cargo test --lib --target x86_64-unknown-linux-gnu ends::`: the new order passes 2000 rounds of a handler thread and a waiter thread against an ending thread with a gap between each step (run five times), and each old order fails its rule in the same test. In the boots below, no SIGCHLD came before its child could be reaped.

### 3. Found on the way: night-b2 panics at every boot in its FP self-test

Not this branch's: `selftest/fpu.rs:327`, "a new thread's FP registers are not the reset state (thread 1)", on both kernels night-b2 has (5917f70, and this branch), every boot. hardfloat-1's self-test (f5b285a) runs in kernel threads and checks their vector registers across switches; sched-16's K254 (cea0c41) stops saving and loading kernel threads' vector registers. Each passes alone; night-b2 has both (night-b1, which the night runner tests, has K254 only). The boots for this entry left the self-test out locally (`run.sh`, not committed). For whoever owns night-b2: the self-test must run as a program thread, or K254 must make an exception for it.

## Which branch

Both bugs are older than night-b2:
- bug 1 is libc's on `main` (bc87988a, K63's fix 2, 2026-12-01; `descriptors::with` unchanged there);
- bug 2 is the kernel's order since entry 105, on `main` too.

So they belong on `main` (a branch from it). This branch is built on `night-b2` for tonight's tests: `end_current` there has J57's `link.life`, which `main`'s has not, so the kernel half needs small changes to go onto `main` (the code stored and `ending` set where `main` sets them).

## Not done

- Other libc locks a handler could meet: malloc's (`memory::PIECES`) and stdio's are not async-signal-safe by POSIX either, and a handler must not use them; only the descriptor table, which `write`, `read` and `close` - async-signal-safe - need, is held off here.
- TheJat-WSL's 50 ms wait in `cmake-3`'s libc (their workaround for mailbox 38) can go once this is merged.
- The diagnostic thread dump (`runs/diag-kernel.patch` on MaK-WSL) is not committed; it was worth having - an item for a real one (K?-thread-dump: every thread's state and system call, on a key or when all CPUs idle with programs blocked).

## Testing note

- `make wake64-test` (in `test64`): 3000 children, about 30 s of boot (20000 took under 2 minutes with the build); `WAKE_CHILDREN=N` for more. It fails with "did not reap all" and the last progress line if the parent hangs. "SIGCHLDs that came before their child could be reaped: N" should say 0.
- On night-b2 as it is, every boot panics in the FP self-test (bug 3) until that is fixed.
- `cargo test --lib` in `kernel/kernel64` runs `ends::`'s three tests (about a second).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This branch was built on the old `night-b2`, so `night-b2`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict; wake-test's disk is its own (8 MiB).
