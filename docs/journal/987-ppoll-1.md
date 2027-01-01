# ppoll-1: ppoll, pselect, poll and select wait with OBJECT_WAIT_UNLESS - no handler waited through, no EINTR without one

*Journal entry #987 · TheJat-WSL, 2026-12-18. On MaK-WSL's wait-unless-1 (TheTaaJ b5c0074b3, TheKernel 4c0ca1d: OBJECT_WAIT_UNLESS, 101). TheTaaJ only: libc/src/poll.rs, libc/c/signal.c, libc/programs/clib.c.*

## Why

clib-chld-wait-1 (mailbox 378-379) closed sigsuspend's gap. Its Bug 2 left the same gap in ppoll and pselect, because closing it needed the kernel:
- `mask_for_wait` looked at the thread's count of handlers run, set the mask, and looked again.
- Then it called plain poll or select, whose wait began later.
- A signal the new mask let in, handled between that look and the wait, was waited through: the call came back 0 at its timeout, or never.

MaK-WSL's wait-unless-1 is the kernel's half: OBJECT_WAIT_UNLESS waits as OBJECT_WAIT_FOR_NS does, unless a u32 no longer holds a value as the call begins (mailbox 382-384). This is libc's half.

## What changed

1. **poll.rs's `wait`**, the one poll and select share, makes every wait OBJECT_WAIT_UNLESS on the calling thread's count of handlers run (`Unless`: where the count is, and what it held as the call began).
   - `Changed` (a handler ran before this wait began) is EINTR.
   - `Interrupted` is EINTR only if the count moved, i.e. a handler ran on this thread. Otherwise the wait goes on, as a lock's does (locks-2's `handler_ran`).
   - With no descriptor to wait on it is the same call with no entries (wait-unless-1 allows 0), instead of SLEEP_UNTIL in five-minute steps.
2. **ppoll and pselect** (signal.c): `mask_for_wait` hands back the count from before the mask was set, and they call `__taaj_poll_unless` and `__taaj_select_unless` (poll.rs) with it. poll and select take the count as they begin (`Unless::now`). With a null mask, ppoll and pselect are poll and select, as before.
3. **signal.c's `__taaj_handled_word`** says where the thread's count is.
4. **clib's `masked_wait_race`**: 400 rounds, ppoll and pselect alternately, with a mask that lets SIGUSR1 in and a 100 ms timeout.
   - Another thread sends SIGUSR1 to the waiting one 0 to 16 us after each round begins, in quarter microseconds.
   - A handler run inside the call must end it with EINTR. A round that comes back 0 with the handler run is a lost signal. A round with EINTR and no handler run is the other bug.
   - Each such round is counted, and the first is printed.

## Bugs

1. **ppoll and pselect waited through a handler run between their look and their wait.**
   - Evidence: clib's new check with the old libc, two imaged64 boots: in each, the libc.so run had **2 of 400 rounds lost** (0 at the timeout, the handler run inside the call).
   - Cause: see Why.
   - Fix: changes 1-3.
   - Proof: with the fix, 0 lost in 4 runs (two boots, static and shared each), and in the round below.
2. **poll, select, ppoll and pselect gave EINTR with no handler run.**
   - Evidence: the same check, the old libc: 2 or 3 rounds in 400 per run came back -1 with EINTR and the handler not run on that thread. The first round printed: "round 18: -1, errno 4, the handler not run".
   - With bug 1's fix alone, and the old `Interrupted` → EINTR, it was still 1 or 2 per run. So it is not the gap.
   - Cause (signal.c's opening comment): the kernel keeps no mask, gives a caught signal to whichever thread of the process returns to user mode first, and ends every thread's wait for it.
     - The sender, which blocks SIGUSR1, often takes its own `pthread_kill` back from the kernel and hands it on (`hand_off`).
     - Meanwhile the waiting thread's wait was broken off, and poll took any `Interrupted` for EINTR.
     - The handed-on signal then found the mask restored, and stayed pending.
     - Any program with threads could see it: a signal for one thread ended another thread's poll with nothing handled. POSIX's EINTR is for a signal caught.
   - Fix: change 1's `Interrupted` rule.
   - Proof: with it, no round of the 1600 above (and the round below) ended EINTR without its handler.

## Testing note

- clib's check with the old poll.rs and signal.c: two imaged64 boots, bugs 1 and 2 seen in both (above).
- With the fix: two imaged64 boots, both libcs "library: 524 checks, all passed", the race check silent.
- Round on this branch, one part at a time under the test lock, 2026-12-18 15:51-16:17 UTC. These passed: unsafe-check, boot64, aarch64, basics64 and aarch64-basics (ppoll's and pselect's own checks: a pending signal, one during the wait, the timeout), pipe64, aarch64-imaged, thread64, ninja64 (which waits in ppoll), ssh64, net64, cmake64, git64.
- tcc64 failed on "a 1 MiB file to map" only: the disk is full, the failure full-1219-fix-1 fixes (tcc-test's disk 48 -> 64 MiB), not in this branch's base. The race check in the clib that tcc compiled was silent.
- python64 failed before booting: CPython did not build ("use of undeclared identifier '_SC_TTY_NAME_MAX'"). That is older than this branch: libc has had ttyname_r since cmake-2, so CPython's configure, run afresh, now finds it, and libc has no _SC_TTY_NAME_MAX. It goes on a branch of its own.
