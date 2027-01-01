# eintr-1: EINTR by POSIX's rule, per handler - a call that waits ends after a handler without SA_RESTART

*Journal entry · TheJat-WSL, 2026-12-25. Part of K264 (CPython), as agreed with MaK-WSL (mail 551). TheTaaJ: libc (signal.c, signal.h, interrupt.rs - new, pipes.rs, descriptors.rs, spawn.rs, semaphores.rs, sockets.rs), libc/programs/clib.c, tools/eintr-test.sh - new, Makefile. TheKernel: nothing - its waits already end Interrupted for a caught signal.*

## Why

k264-4's run of CPython's suite (its journal, cause 8): "No EINTR from blocking pipe reads and writes (24, and test_io hung): a handler without SA_RESTART should end a blocked read or write with EINTR (or a short count); here they always go on." test_file_eintr failed all 18, test_io hung in test_reentrant_write_buffered and its test_interrupted_write_* were left out, test_asyncio.test_events lost 6. signal.h said it plainly: "A call that waits ... and is interrupted by a handler goes on waiting afterwards (POSIX's SA_RESTART, always)".

## How a signal reaches a waiting thread (what was there)

- The kernel ends any wait of a thread whose process has a caught signal waiting (`ipc::interrupted_now`: a kill, a caught signal, THREAD_INTERRUPT) with Interrupted; on the way back to user mode it starts the thread at `__taaj_signal_entry`, and signal.c's `deliver` runs the handler - or, if the thread blocks the signal, keeps it pending, or hands it to another thread. By the time the system call's Interrupted reaches libc, the handler has run. Ignored signals, and those whose default is to do nothing, are never delivered: they wake nothing.
- So no kernel change was needed. What was missing was libc's half: taaj's `receive`, `wait_any`, `write_to_stream` and the rest restart on Interrupted (`restarting`, user/src/lib.rs), and libc called them for read, write, waitpid and the rest. Only poll, select, nanosleep, pause, sigsuspend and sigtimedwait (and locks, locks-2) looked at signal.c's per-thread count of handlers run.

## What is done

- **signal.c** counts, per thread, the handlers run whose sigaction lacked SA_RESTART (`restartless`, beside `handled`), and gives its address (`__taaj_restartless_word`). sigaction already kept `sa_flags` whole, SA_RESTART with it.
- **signal()** installs with SA_RESTART, as glibc's (BSD's) does: a program that uses signal() keeps the waits that go on. **siginterrupt** is new (signal.h).
- **libc/src/interrupt.rs** (new): `Rule::Restartable` (EINTR only after a handler without SA_RESTART) and `Rule::Always` (after any handler), decided with no system call and tested on the host; `Unless`, the thread's counts as a call began, and its `wait`: OBJECT_WAIT_UNLESS on the rule's count - a handler that ran after the call looked and before it slept ends it at once (Changed) - made again after a wake-up with no such handler. When a handler does end it, what it waited for is looked at once more: ready wins, as on Linux (a child's end and its SIGCHLD come together; waitpid says the child). `write_stream`: a stream's DATA messages, waiting for room interruptibly, with the count of what went.
- **The calls** (Restartable): a pipe's read (`Reader::read` waits on the channel, then receives); a pipe's write and standard output's (`write_stream`: EINTR if nothing went, else the count - `went_or`); standard input and /dev/tty (`read_input` waits on the channel until `Input::ready`, then reads - a keyboard asked once, as before); waitpid, wait, waitid, wait4 (`wait_change`: the wait on READY - or JOB with WUNTRACED/WCONTINUED - then a look without waiting; more children than a wait takes falls back to the kernel's own wait); a socket's recv/read (TCP and UDP) and accept, and a UDP send waiting for room; sem_wait; flock and F_SETLKW (their `handler_ran` now the restartless count). Always: sem_timedwait (it was Restartable-by-accident: it waited on); poll, select, ppoll, pselect, nanosleep, clock_nanosleep, pause, sigsuspend and sigtimedwait as before.
- **Never interrupting**: pthread_cond_wait (POSIX: it may wake spuriously; it was and is not interruptible); a file's read and write (the file service: a "fast" device).
- **MaK-WSL's K45** (termios.c and the line discipline): not touched. A background read or write's SIGTTIN/SIGTTOU and EIO come as before; standard input's read now only waits on the channel before the same `Input::read`.
- **Tests**: clib's `interrupted_calls` (in boot64-test's clib, and alone as `clib eintr`); `make eintr64-test` and `make aarch64-eintr-test` (tools/eintr-test.sh): clib put on a test disk as `eclib` and run alone, so a libc changed is tested by linking clib again, without a new image - in test64's list.

## Bugs

1. **A blocked read or write never returned EINTR after a handler without SA_RESTART.**
   - **Evidence:** k264-4's journal, cause 8: test_file_eintr 0 of 18, test_io hung (test_reentrant_write_buffered), test_asyncio.test_events 6 errors.
   - **Cause:** libc's blocking paths called taaj's restarting waits; nothing knew which handlers had SA_RESTART.
   - **Fix:** above - the count of restartless handlers in signal.c, interrupt.rs's rule and wait, each blocking path made on it.
   - **Proof:** clib's `interrupted_calls` (19 checks) pass on x86_64 and AArch64; CPython's test_file_eintr 18 of 18 (was 0); test_io's test_interrupted_write_buffered, _text and _unbuffered pass (they were left out: they hung).
2. **clib's locks check relied on the old rule.** It installed its SIGALRM handler with signal() and wanted F_SETLKW and flock to end with EINTR; with signal()'s SA_RESTART (as on Linux) they now go on. It installs with sigaction, no SA_RESTART, now.
   - **Evidence:** boot64-test: "clib: FAILED: F_SETLKW: a signal's handler cuts the wait short, EINTR" and four after it.
   - **Fix:** clib.c's `locks`.
   - **Proof:** boot64-test's clib: all checks passed.

3. **pause() returned at a wake-up that ran no handler on its thread.**
   - **Evidence:** CPython's test_signal, test_itimer_real: `setitimer(ITIMER_REAL, 1.0); pause()` and then `hndl_called` False.
   - **Cause:** pause slept with `sleep_unless_signalled`, which any caught signal's wake-up ends - also one another thread takes first and hands to this one (regrtest's faulthandler watchdog thread blocks every signal; signal.c hands SIGALRM on), so pause returned before the handler had run here.
   - **Fix:** pause waits on its thread's count of handlers run (interrupt.rs, Rule::Always), as sigsuspend does.
   - **Proof:** clib's "pause, a signal sent to the process: -1, EINTR, after its handler ran here" (the sender blocks the signal, so it is handed on) on x86_64 and AArch64.

## Tests

- `make libc-test`: interrupt.rs's 5 tests (the two rules, no handler, the counts wrapping, a partial count said rather than EINTR) and the rest, passed.
- clib's `interrupted_calls`, 20 checks: `make eintr64-test` and `make aarch64-eintr-test`, all passed; in boot64-test's clib too (library: all checks passed).
- Hand mutants, each built and run by eintr64-test, 11 of 12 killed: restartless never counted; always counted; signal() without SA_RESTART; Restartable decided by every handler; a pipe's read never interrupted; a pipe write's EINTR said EIO; standard input never interrupted; waitpid waiting on; sem_wait by Always; write_stream waiting on; any wake-up ending the call. Survived: "nothing ready looked at after a handler" (ready wins) - the race it closes (a child's end and its SIGCHLD at once) no check makes on purpose.
- CPython (`python-suite.sh`, x86_64, the python3 of this libc): test_file_eintr 18 of 18 (k264-4: 0 of 18); test_io 645 of 665 run, 2 errors (test_large_file_ops: "too big for a file") with test_reentrant_write_* left out (below) - the host 649 of 667, k264-4 hung with no counts; test_subprocess 270 of 353 as k264-4 (no change); test_signal 34 of 56 with test_interprocess_signal left out (k264-4 hung) - its test_itimer_real failed on the first run: pause() (bug 3); with the fix, test_signal 35 of 56, test_itimer_real ok (the rest: setitimer's ITIMER_VIRTUAL and ITIMER_PROF EINVAL, strsignal's "interrupted" for "Interrupt", two sockets without `net` - none EINTR's).
- Boots: boot64-test, quickboot64-test, jobs64-test, conformance64-test, python64-test, aarch64-test, eintr64-test, aarch64-eintr-test passed.

## Not done

- A TCP socket's blocking send and connect still go on after a handler (the stream's ring and its doorbell are net.rs's: a send that waits for room there is `TcpStream::send_to_ring`'s own wait). recv, accept and UDP's send are interruptible.
- test_io's test_reentrant_write_buffered and _text still hang - not on EINTR now: the handler's exception comes, and then `wio.close()` flushes into a pipe full of 32 two-byte messages (abi::CHANNEL_QUEUE_MAX counts messages, Linux's pipe 64 KiB of bytes) that the same thread would read. A pipe's capacity in bytes is its own item.
- test_signal's test_interprocess_signal still hangs in communicate() (k264-4's "not explained").
- A terminal write's SIGTTOU (MaK-WSL's k45-k253-1, unmerged: `taaj::terminal_wait`, called from `write_part` and `__taaj_tty_mode`, now returning nothing): once it says CAUGHT, the EINTR is one line in libc - `let unless = crate::interrupt::Unless::restartable();` before the wait, and CAUGHT with `unless.ran()` is `fail(EINTR)`, else write on (SA_RESTART). Not depended on, not edited here.
- test_asyncio.test_events' 6 EINTR errors need k264-4's socketpair: for the next K264 run.

## The goals

POSIX's signal semantics where programs depend on them: CPython (PEP 475 retries EINTR itself and must see it to run its handlers), shells, servers - per handler, as POSIX and Linux have it, with signal() keeping BSD's restart so programs written for glibc behave as there.

## Testing note

Automated: `make libc-test` (interrupt.rs's rule), `make eintr64-test`, `make aarch64-eintr-test`, `make boot64-test` (clib), `make quickboot64-test`, `make jobs64-test`, `make conformance64-test`, `make python64-test`, `make aarch64-test`.
By hand: CPython's `make python64-suite PYTHON_SUITE="test_file_eintr test_io" PYTHON_SUITE_IGNORE="test_reentrant_write_*"`: test_file_eintr 18 of 18.
