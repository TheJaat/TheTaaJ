# sigqueue-1: a signal's info, sigqueue, and queued real-time signals

*Journal entry #NNN · M4's kernel items from the mailbox (sigwait-1's kernel request, entry 780) and K45's last piece (TheJat-WSL's mail 345). Written on MaK-WSL/sched, 2026-12-20. On named-sem-1 (4a95ecece). TheKernel: abi's `signal` module and three calls, kernel64's signals, process, ipc, threads and the new sigqueue.rs. TheTaaJ: the `taaj` crate's wrappers and fuzz (one commit, with the kernel pointer and these docs); libc's signal.c, signal.h, signals.rs, spawn.rs and clib's checks in a separate commit, for TheJat-WSL's review (libc's signal files are theirs).*

## Why

Until now the kernel carried only a signal's number and kept one pending bit per signal. So:
- an SA_SIGINFO handler was told libc's guess: `si_code` 0, `si_pid` this process's own, and 0 for SIGCHLD, whose child libc could not tell;
- `sigqueue` could not exist: there was nowhere for its value to travel;
- there were no real-time signals: `NSIG` was 32, and two sends of one signal became one.

sigwait-1 (entry 780) wrote down what the kernel had to give: a send with a value and a code, the sender's pid filled by the kernel, CLD_* codes with the child's pid for SIGCHLD, and real-time signals queued up to a per-process limit. TheJat-WSL's mail 345 asked for the SIGCHLD part, CLD_STOPPED and CLD_CONTINUED, as K45's last piece: k45-chld-1 (entry 967) sends SIGCHLD at a child's stop and continue, k45-libc-1 (entry 968) passes SA_NOCLDSTOP on, but a handler could not tell a stop from a continue or an end. The other two mailbox items of M4's line were done before this branch: a signal sent to one thread (`pthread_kill`, through `__taaj_signal_thread`) and AArch64's hwcap (hwcap-1).

## What changed

### The ABI (TheKernel's abi)

Additive: three new calls, a new struct, one optional argument. No layout an old program uses changed, and `make idl-check` is untouched (it locks the services' protocols, not the calls).

- **`signal::Info`** (32 bytes): `signal`, `code`, `pid`, `uid`, `status`, `value`. The kernel writes one at every delivery, **right above the `Context`**, at `context + CONTEXT_SIZE`. So libc's entry and the `UserFrame` code of every architecture stay as they were; only the copy to the program's stack is 32 bytes longer.
- **Codes**, Linux's numbers: SI_USER, SI_KERNEL, SI_QUEUE, SI_TIMER, SI_TKILL, CLD_EXITED to CLD_CONTINUED. `signal::may_send(code)` is the rule for a sender: only codes below 0 and not SI_TKILL, as Linux's rt_sigqueueinfo.
- **`signal::RTMIN` 34, `RTMAX` 63, `REALTIME`, `QUEUE_MAX` 64.** 63, not Linux's 64: a mask is 64 bits and bit 0 is no signal.
- **SIGNAL_QUEUE (103)**, `signal_queue(process, info)`: SIGNAL_SEND with an info.
  - To another process, `pid` and `uid` are the kernel's to fill (the sender's) and `status` is 0, whatever the info says; a code `may_send` refuses is AccessDenied. **A program cannot pass its signal off as the kernel's, a child's news, kill's, or one of the target's own threads'.**
  - To itself the info goes as it is (Linux allows the same). A program can only deceive itself, and libc needs this to hand a signal on between its threads with the info it came with.
- **SIGNAL_HOLD (104)**, `signal_hold(mask)`: the real-time signals the kernel keeps pending, undelivered. libc says which: those every thread blocks. Any bit outside `REALTIME` is InvalidArgument.
- **SIGNAL_TAKE (105)**, `signal_take(set, info, wait, expected, deadline)`: sigwaitinfo's take of a held signal, with its info. With `wait`, a FUTEX_WAIT_NS on libc's word that a held signal of `set` also ends.
- **SIGNAL_SEND** now gives SI_USER and the sender's pid. A real-time signal sent with it is queued too.
- **PROCESS_NOTIFY** takes a third argument, `id`: what the watcher calls the process. 0, which every old caller passes, means the pid.

  libc numbers its children itself (spawn.rs's `NEXT_ID`, from 2), not by the kernel's pid. So a SIGCHLD whose `si_pid` was the kernel's pid would match none of the numbers `posix_spawn` gave the program. With `id`, the kernel tells libc's own number back.

### The kernel (TheKernel)

- **`kernel64/src/sigqueue.rs`** (new, host-tested): a process's pending infos. A standard signal keeps its first info, and later sends merge into it. A real-time signal's every send is a record, kept in the order sent, at most `QUEUE_MAX` per process, with `Put::Full` past that. Fixed arrays, so nothing is allocated under the process's IrqLock. Also `awaited`, SIGNAL_TAKE's choice: the lowest signal of the set that is pending and held.
- **process.rs**:
  - `signal_infos` (an IrqLock'd queue) and `signals_blocked` (SIGNAL_HOLD's mask). **Every change to `signals_pending` is now made under that lock**, so a bit and its infos change together:
    - `decide_signal` puts the info, then sets the bit, and returns QueueFull for a full queue;
    - `drop_pending` covers SIGCONT dropping the stop signals and the reverse;
    - `take_signal` chooses and takes under the lock (it was a compare-and-swap loop on the bits alone), clearing a real-time bit only when its last record goes;
    - the exec carries the pending bits and their queue together.
  - `send_signal(target, info)` returns the queue's answer.
  - The kernel's own sends carry their news:
    - a child's end: `Info::child_ended`, CLD_EXITED with the code's low 8 bits, or CLD_KILLED with the signal - SIGSEGV for a fault, SIGKILL for process_kill, SIGPIPE for no reader, as libc's `status_of` says;
    - a stop: CLD_STOPPED with the stopping signal;
    - a continue: CLD_CONTINUED with SIGCONT;
    - the alarm: SI_KERNEL.
  - `signal_waiting` also ends a SIGNAL_TAKE wait when a held signal it waits for is pending (the thread's `awaited_signals`, set only for that wait).
- **signals.rs**: `deliver_with(frame, info, entry)` writes the context and the info in one copy. A fault's `deliver` is SI_KERNEL.
- **ipc.rs**: `signal_queue`, with `signal_target` shared with `signal`; `notify` takes `id`.
- **threads.rs**: a thread's `awaited_signals`.

### TheTaaJ

- **user/src/lib.rs** (`taaj`): `signal_queue`, `signal_hold`, `signal_take`, `process_notify_as`.
- **fuzz**: SIGNAL_QUEUE among the rare calls (it ends its child, as SIGNAL_SEND does), SIGNAL_TAKE among the waiting ones, NUMBERS 108 to 112 (its guard asks for 4 past `call::LAST`).
- **libc** (its own commit, for TheJat-WSL's review):
  - **signal.h**: SIGRTMIN 34, SIGRTMAX 63, NSIG 64; `union sigval` moved up; `siginfo_t` gains `si_value` at its end (`si_int`, `si_ptr`); SI_USER, SI_KERNEL, SI_QUEUE, SI_TIMER, SI_TKILL; `sigqueue`.
  - **signal.c**:
    - `__taaj_signal_dispatch` reads the kernel's info above the context and hands it down: `route`, `deliver`, the hand-off, the deferred set and the pending sets all carry it.
    - A hand-off sends the signal on with SIGNAL_QUEUE to itself, so the thread that runs it sees the first sender's info.
    - The signals libc keeps pending itself have their infos in `kept_infos`, a pool of 64 entries keyed by set and signal. The info goes in before its bit is set and comes out after its bit is cleared, all with atomics, because handlers interrupt anything.
    - `tell_kernel` holds (SIGNAL_HOLD) the real-time signals every thread blocks, **before** the setup, so that a program an exec started keeps them held past its setup.
    - `sigtimedwait` takes those from the kernel (SIGNAL_TAKE), and waits with SIGNAL_TAKE's wait on its `kept` word.
    - `pthread_kill` and `raise` send SI_TKILL.
    - `sigqueue` sends to itself or a child.
    - `strsignal` names the real-time signals.
  - **signals.rs / spawn.rs**: the shims, and `adopt` asks PROCESS_NOTIFY for its child's number. waitid's `SigInfo` has the new `si_value`.

## Bugs

1. **Real-time signals' handlers ran newest first.** The first boot64-test with the new checks failed 2 of its 12: "5 SIGRTMIN delivered, each with its value, in order" and "SIGRTMIN+1 sent before SIGRTMIN: SIGRTMIN delivered first". The kernel's queue was right: the cap check, which takes the same queue with sigtimedwait, passed in order. So the fault was in how the deliveries met libc. It had three parts.
   - **Part 1 (found by reading, fixed first):** `tell_kernel` said the caught set (SIGNAL_SETUP) before the hold (SIGNAL_HOLD).
     - **Cause:** when `deliver` blocked the signal for its handler's run, the setup call returned to user mode while the kernel still held nothing, and the next queued send was delivered there. It was blocked by then, so libc kept it in its own set, merged.
     - **Fix:** the hold first, then the setup.
   - **Part 2 (the test):** the second check's handlers did not block each other.
     - **Cause:** SIGRTMIN+1, not blocked during SIGRTMIN's handler, may be delivered on top of it, and its handler then runs first. That is allowed: Linux delivers the lowest first and stacks the frames the same way. So it is the test that was wrong.
     - **Fix:** each real-time handler blocks both signals while it runs (sa_mask), as POSIX's own conformance tests of the order do.
   - **Part 3 (the real cause):** the second boot failed the same two checks.
     - **Cause:** `__taaj_signal_dispatch` woke `taken[signal]`'s futex at every delivery, for a hand-off that might be waiting. That wake is a system call, made before `deliver` blocks the signal for its handler. Its return to user mode is where the kernel delivers the next pending signal, so each queued send was delivered on top of the one before, before any handler ran. The handlers then ran in reverse: 4, 3, 2, 1, 0. Linux blocks the signal in the same step as it delivers it; here libc blocks it a few instructions later, and nothing in between may return to user mode.
     - **Fix:** a count of the threads waiting on `taken` (`taken_waiters`, raised before a waiter reads `taken`, so a take that does not see the count moved `taken` first). The take wakes only when the count is not 0, so the common delivery makes no system call before the block.
   - **Proof:** the third boot64-test, below.
2. **SIGCHLD's `si_pid` did not match the child's number** (the same boot: "CLD_STOPPED, then CLD_CONTINUED, with the child's pid" and "its end: CLD_KILLED" failed).
   - **Cause:** libc numbers its children itself (`NEXT_ID` from 2, spawn.rs). The kernel's `Info` had the child's kernel pid, which no program call returns.
   - **Fix:** PROCESS_NOTIFY's `id` (above). libc's `adopt` passes its number, and the kernel reports that.
   - **Proof:** the second boot64-test: both checks passed.
3. **Two of TheJat-WSL's checks expected `si_code` 0 from `raise`** (sigwait-1's "a pending SIGUSR1 taken ... SI_USER", sigmask-thread-1's "its siginfo handed on with it"). That was libc's guess. `raise` is a thread's own signal: SI_TKILL, as glibc's `raise` (tgkill) gives. Both checks now expect SI_TKILL from `raise` and SI_USER from `kill`. This is a change to TheJat-WSL's checks, for their review with the rest of the libc commit.

## Tests

- **Kernel host tests** (`cargo test --lib --target x86_64-unknown-linux-gnu`): 727 passed, 0 failed (3 ignored, as before). sigqueue.rs's 8 are new:
  - real-time sends kept in order, the bit staying while more wait;
  - two real-time signals interleaved, each keeping its own order;
  - the cap refuses one more, across signals, and has room again after a take;
  - a standard signal merges, keeping the first info, and is never refused;
  - a child's news kept with its pid;
  - `forget`;
  - numbers out of range;
  - SIGNAL_TAKE's choice (only held signals of the set, lowest first, never SIGKILL).
- **abi's tests**: 99 passed. The 4 new: an Info through bytes and back at C's offsets, the codes a program may send, a child's news, and the real-time range.
- clib's new checks: `signal_infos` 12 and `child_infos` 3, each one `check(...)`:
  - sigqueue to itself: SI_QUEUE, the value, its own pid;
  - kill: SI_USER and the pid;
  - pthread_kill: SI_TKILL; raise: SI_TKILL;
  - 5 SIGRTMIN sent while blocked: none delivered yet; unblocked, 5 deliveries with their values in order, and no more;
  - SIGRTMIN+1 sent before SIGRTMIN: SIGRTMIN first;
  - 5 SIGUSR1 while blocked: one delivery;
  - past the queue's limit: EAGAIN (at least 32 queued first), and sigtimedwait takes every one, in order, with SI_QUEUE, its value and the pid;
  - sigtimedwait woken by a real-time signal another thread queues (held by the kernel, so this is SIGNAL_TAKE's wait), well before its 5 s;
  - a child stopped and continued: SA_SIGINFO SIGCHLD sees CLD_STOPPED (SIGSTOP), then CLD_CONTINUED (SIGCONT), each with the child's number;
  - with SA_NOCLDSTOP, no SIGCHLD at either;
  - its end: CLD_KILLED, SIGKILL, the child's number.
- **`make boot64-test`** (under the test lock, KVM), three runs:
  - the first found Bugs 1 to 3 (`library: 6 of 691 checks failed`);
  - the second, Bug 1's part 3 (`2 of 691`);
  - the third: `library: 691 checks, all passed` (and 6 skipped, 697 in all), with every other program's checks passed (files 48, streams 52, strings 28, memory 20, cexec 23, crypto 111).

  The second and third runs each failed one EXPECT_SERVICE line, `^dev started`: the line came out as `dev started[dev] ready: ...`, the dev service's own log line joined to it on the serial port. open-dir-1's journal met the same join; it is not this branch's.

  A fourth run, the last, after the mutation was undone: **boot64-test passed** whole (`library: 691 checks, all passed`, 697 in all).
- **`make aarch64-keys-test`** (clib on AArch64): passed, `library: 697 checks, all passed`.
- **`make aarch64-test`**: passed (`aarch64-test: all passed`). **`make tcc64-test`** (signal.c and clib built by TCC): passed. **`make jobcheck64-test`**: passed.
- **`make libc-test`** (the C library on the host, with sanitizers): passed. **`make idl-check`**: passed (no protocol changed; the system calls are not in idl/abi.lock).
- **`cargo check --release`** of the kernel for x86_64-unknown-none (`make kernel64`) and aarch64-unknown-none-softfloat (built by aarch64-keys-test): no warnings. **`user`**: `RUSTC_BOOTSTRAP=1 cargo check --release --bins`, and with `--target aarch64-unknown-none`: no warnings. **`make cprogs64`**: 0 warnings.
- **Mutation:** in sigqueue.rs's `put`, a real-time signal already queued merged (`Put::Merged`), then boot64-test: `library: 4 of 691 checks failed`:
  - "unblocked: 5 SIGRTMIN delivered, each with its value, in order";
  - "and no more than 5";
  - "real-time signals past the queue's limit: EAGAIN";
  - "sigtimedwait takes each queued one, in order, with its info".

  Restored: the third run above.

## What is still missing

- **A real-time signal kept by libc itself merges.** This happens to one sent to one thread that blocks it (`pthread_kill`), or one that came while some thread did not block it but none could take it at that moment. Only the kernel's queue, for signals every thread blocks, keeps every send. A thread-directed real-time queue would need the kernel to know threads' masks, or a queue in libc.
- **`sigpending`** does not show the real-time signals the kernel holds (no call reads them yet).
- **`kept_infos` has 64 entries.** Past that, a signal libc keeps pending gets libc's guess for its info.
- **A deferred signal** (one that came inside libc's descriptor lock) keeps its info; a deferred real-time one merges, as before.
- **Timers** (`timer_create` with SIGEV_SIGNAL) still send a plain signal. SI_TIMER with `sigev_value` would be timers.rs sending with SIGNAL_QUEUE to itself.
- **`si_uid` is 0**: processes have no users of their own yet.
- **The order holds while no hand-off waits.** While a thread waits for another to take a signal it handed on, a delivery still wakes `taken`: a system call before the block, where the next signal may be delivered on top (Bugs, 1, part 3). Linux blocks the signal as it delivers it; the kernel doing that here would mean keeping a thread's mask in the kernel.
- **Nested deliveries.** Each of the deliveries let go by an unblock runs inside the previous one's return in libc (deliver, tell_kernel, a call's return), as standard signals already did. 64 queued real-time signals with handlers nest 64 deep on the stack.

## The goals

POSIX's signal information, and queued real-time signals, for the programs that rely on them: shells that tell a stopped child from an ended one, servers that pass a value with a signal, test harnesses that count deliveries. Who sent a signal is the kernel's to say, never the sender's, so a program cannot forge a kill, a child's news, or the kernel's own. The queue is bounded per process, so no program can make another's kernel memory grow. Nothing is allocated under the lock, and blocking stays libc's: the kernel only holds what libc says every thread blocks.

## Testing note

How a person checks it: boot TheTaaJ (`make run64`) and run `clib` in the shell. It ends with `library: N checks, all passed`, and these checks are part of N. A failing one prints its line, e.g. "unblocked: 5 SIGRTMIN delivered, each with its value, in order". By hand, in C on TheTaaJ:
- `sigqueue(getpid(), SIGRTMIN, (union sigval){.sival_int = 7})` with an SA_SIGINFO handler: the handler sees `si_code == SI_QUEUE` and `si_value.sival_int == 7`;
- block SIGRTMIN, `sigqueue` it 3 times, and unblock: the handler runs 3 times;
- `kill -STOP` a child, then `kill -CONT` it: an SA_SIGINFO SIGCHLD handler sees CLD_STOPPED, then CLD_CONTINUED, with the pid `posix_spawn` gave.

The automatic boots that run it: `boot64-test` and `aarch64-keys-test` (both run clib), `tcc64-test` (signal.c and clib built by TCC), `jobcheck64-test` (the kernel's stop notifications).
