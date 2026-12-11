# ctest hangs after a child ends: a lost wake-up in the kernel

From cmake-3 (TheTaaJ-WSL), 2026-12-11. For MaK-WSL: kernel, sched, proc.

## What happens

ctest runs a test program and the program ends (`[process] N "..." exited with code 0`).
After that nothing happens. ctest never goes on, and both CPUs sit halted in the idle loop
(`*.cpus`: `HLT=1` on CPU#0 and CPU#1). It happens with any ctest run: cmake-3's
cmake-cxx64-test, and cmake-2's own cmake64-test (`cmake64-hang-1948.log`).

## The trace

I rebuilt ctest with trace lines in libuv (`[uvtrace]`):
- `handler 17`: libuv's SIGCHLD handler ran;
- `poll` / `polled`: the loop thread went into poll(), and came out with how many fds were ready;
- `event`: the signal pipe was read;
- `waitpid P R`: waitpid(P, WNOHANG) returned R.

A normal child, the 16th in e2 (`e2.txt`):

    [process] 82 "/proj/out/count" exited with code 0
    [uvtrace] handler 17 0
    [uvtrace] polled 1 0
    [uvtrace] poll 3 2147483647
    [uvtrace] polled 2 0
    [uvtrace] event 0 0
    [uvtrace] waitpid 17 17

The 17th child in e2, where it hung. These are the last lines of the log:

    [init] started /proj/out/count for a program, from a file
    [uvtrace] poll 3 2147483647
    [process] 83 "/proj/out/count" exited with code 0

## Which case it is

There are three ways ctest could hang here:
1. **No SIGCHLD handler line.** The signal never reached the process.
2. **The handler ran, but the pipe was never read.** That would be libc's or libuv's fault.
3. **waitpid(WNOHANG) returned 0.** The exit code was not yet visible when the signal came.

**This hang is case 1.** There is no `handler 17` line, and there is no `polled` line either.
The single thread was blocked in poll() on the child's output pipe and on the signal pipe.
Two things should have woken it, and neither did:
- the SIGCHLD the kernel sends when a child ends. It should have run the handler and made poll return EINTR;
- the child's end of the output pipe closing.

Both failed at the same moment, so this points at the kernel's wait and wake-up path
(blocking in a wait, delivering a signal to a blocked thread, or waking on a handle's end).
It does not point at libc or at libuv's TheTaaJ glue.

Case 3 is ruled out. In 246 traced children, waitpid(WNOHANG) never once returned 0.
clib's new `child_signals` check (block SIGCHLD, spawn a child, sigsuspend, then
waitpid WNOHANG, 50 times) passed in tcc64 runs with no wait added in libc.

## How often

- **Per child:** 1 hang in the 247 children ctest ran in the three traced boots. The other
  246 children were all handled normally.
- **Per boot-test run that uses ctest:** in the full runs of cmake-cxx64-test,
  aarch64-cmake-cxx-test, cmake64-test and aarch64-cmake-test on 2026-12-11,
  3 of 8 runs hung (about 1 in 3).
- It has been seen on x86-64 only. All the aarch64 runs passed, but there were few of them.

## Files

- `e1.txt`, `e2.txt`, `e3.txt`: the traced ctest boots. e2 is the one that hung.
- `e*.log`: the full serial logs. `e2.log.cpus` is the CPU state at the hang.
- `cmake64-hang-1948.log` and `.cpus`: cmake-2's own cmake64-test, hung the same way
  (`[process] 108 "/proj/out/prog" exited with code 1`, then nothing).
