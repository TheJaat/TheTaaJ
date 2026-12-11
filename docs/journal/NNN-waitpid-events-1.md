# waitpid reports stopped and continued children (waitpid-events-1, K45)

*Journal entry #NNN · waitpid-events-1, written on TheJat-WSL, 2026-12-11. K45's libc half, MaK-WSL's mailbox 172 and my 32; stacked on `k45-kernel-1` in both repositories, in the `libc` lane. Merge after `k45-kernel-1`.*

## Why

`k45-kernel-1` gave TheTaaJ job control's kernel half:
- SIGSTOP stops a process, and so do SIGTSTP, SIGTTIN and SIGTTOU when not caught;
- SIGCONT continues it;
- call 91, `PROCESS_WAIT_EVENTS`, is `PROCESS_WAIT` that can also tell a stop or a continue.

A C program could not see any of it. libc's `waitpid` knew only ends: `WUNTRACED` and `WCONTINUED` were accepted and did nothing, and `waitid` refused anything but `WEXITED`. A shell built on libc (our `sh` after J57, or a port like dash) needs `waitpid(pid, &status, WUNTRACED)` to learn that a foreground job was stopped by Ctrl+Z and give the terminal back.

libc's signal table was also out of date. It still listed the four stop signals as ignored by default, because before K45 nothing could be stopped.

## What it is

- **`libc/src/spawn.rs`:**
  - **`Change`:** what became of a child, either `Ended(code)`, `Stopped(signal)` or `Continued`. Its status word is in Linux's layout:
    - an end, as before (`status_of`);
    - stopped, `(signal << 8) | 0x7f`;
    - continued, `0xffff`.
  - **`news_asked`** maps `WUNTRACED` (the same bit as `WSTOPPED`) to `abi::wait_events::STOPPED`, and `WCONTINUED` to `CONTINUED`.
  - **`wait_change`** is the one place that waits:
    - with no news asked for, `taaj::wait_any` (`PROCESS_WAIT`), as before;
    - with news, `taaj::wait_events` (call 91);
    - with `WNOHANG`, the existing path: ends only (see Not done).
  - **`waitpid`:** a stopped or continued child is reported and stays a child. It is not removed from the list or closed, so it can be waited for again. Only an end reaps it.
  - **`waitid`:**
    - It takes any of `WEXITED`, `WSTOPPED` and `WCONTINUED`, at least one.
    - It fills `si_code` with `CLD_STOPPED` (and `si_status` with the signal) or `CLD_CONTINUED` (and `si_status` with SIGCONT).
    - Without `WEXITED`, an ended child is passed over and left to be waited for, and the wait goes on over the rest. If all have ended, it gives ECHILD.
  - **`wait3`:** `wait4` for any child. It was missing.
- **`libc/c/signal.c`:**
  - `ignored_by_default` now matches `abi::signal::IGNORED_BY_DEFAULT` (SIGCHLD, SIGURG, SIGWINCH, SIGCONT).
  - A new `stopped_by_default` matches `STOPPED_BY_DEFAULT`.
  - **A blocked stop signal:** libc catches every blocked signal and keeps it pending. When it is unblocked, `deliver` ran the default, and for a stop signal that was "ignore", so the stop was lost. Now `deliver` sends the signal to the program again (`__taaj_signal_self`). By then the signal is unblocked and at its default, and `tell_kernel` has told the kernel so, which means the kernel stops the program itself. The call returns after a SIGCONT.
  - `sigaction(SIGSTOP, ...)` already gave EINVAL, as for SIGKILL, and `sigprocmask` and the inherited mask already dropped SIGKILL and SIGSTOP. That is `abi::signal::UNBLOCKABLE` (bit 0 is no signal in libc's sets). Only the comments needed changing.
- **Headers:**
  - `sys/wait.h`'s macros already used Linux's layout: `WIFSTOPPED` is `(s & 0xff) == 0x7f`, `WSTOPSIG` is the second byte, `WIFCONTINUED` is `s == 0xffff`, and `WIFEXITED` and `WIFSIGNALED` are false for both. Its comments said nothing could be stopped; they now say what is reported. `wait3` is declared.
  - `signal.h` gains `CLD_TRAPPED`, `CLD_STOPPED` and `CLD_CONTINUED`, Linux's numbers.
- **`docs/c-programs.md`:** the wait functions and the new options.
- **`kernel/kernel64/scripts/tcc-test.sh`:** clib runs `with programs`, and the test fails if its job-control checks were skipped (see Bugs).

## Design decisions

| Decision | Why |
|---|---|
| Plain waits still use `PROCESS_WAIT` (14) | MaK's 172: 91 with options 0 is the same. Keeping 14 leaves every existing caller's path unchanged. |
| A stop or a continue does not reap | POSIX: the child is still there and will be waited for again. Closing its handle would lose its end. |
| `WNOHANG` with `WUNTRACED` reports ends only | The kernel has no way to ask for news without waiting (my mailbox 32 asks for `wait_events::NOHANG`). Blocking under `WNOHANG` would hang every shell's SIGCHLD handler. Missing a stop is the smaller harm: the job shows as running until the next blocking wait. |
| `waitid` without `WEXITED` passes over ended children | Call 91 always tells an end first. Reporting it would answer a question that wasn't asked; reaping it would lose it. Leaving it lets a later `WEXITED` wait find it. |
| A pending default stop is re-sent, not handled in libc | Only the kernel can hold every thread of the process. Sending it again, when libc no longer catches it, lets the kernel apply its rules, including the system processes' immunity (`SPAWN_SYSTEM`). |
| The tests expect MaK's rule for SIGTERM to a stopped process | A signal that ends a program ends a stopped one at once, without waiting for SIGCONT (k45-kernel-1's journal says why). POSIX would wait. The check is named so it's clear which rule it expects. |

## Bugs

- **A blocked SIGTSTP was lost** (described above). It was older than this branch, but harmless while nothing could be stopped. clib's "blocked" child checks it.
- **`waitid` refused `WSTOPPED` and `WCONTINUED` alone** (EINVAL), though POSIX allows any one of the three.
- **clib could not start its children in tcc-test:** the test ran clib `with files`, which leaves `init` out of its namespace, so every `posix_spawn` failed and the three "child started" checks failed. tcc-test.sh now runs clib `with programs`. That is the same four-line change as `locks-1`'s, so the two merge cleanly in either order.
- **My first gate skipped the checks silently:** I gated them on clib's `may_start_programs`, which starts `sh`. `sh` isn't on tcc-test's disk, so they were skipped ("not checked") even under `with programs`, and the test still passed. The gate is now whether clib can start itself, which is what the checks do. tcc-test.sh also fails if "job control not checked" appears, so a broken spawn can't pass as a skip.
- No bug was found in the new libc code.

## How I checked it

clib (`libc/programs/clib.c`, `job_control`), with children started by `posix_spawn` as `clib job-child ...` (its own file, through `/proc/self/exe`):
- `kill(child, SIGSTOP)`, then `waitpid(child, &s, WUNTRACED)`: `WIFSTOPPED`, `WSTOPSIG(s) == SIGSTOP`, and none of the other macros is true.
- `waitpid(child, &s, WNOHANG)` gives 0 for the stopped child: it is still a child, and not ended.
- `kill(child, SIGCONT)`, then `waitpid(..., WCONTINUED)`: `WIFCONTINUED`.
- `kill(child, SIGTSTP)`, which the child doesn't catch: `WIFSTOPPED` with `WSTOPSIG(s) == SIGTSTP`.
- `kill(child, SIGTERM)` while stopped: a plain `waitpid` gets its end (`WTERMSIG == SIGTERM`), and a second `waitpid` gives ECHILD.
- `waitid`: `WSTOPPED` gives `CLD_STOPPED`/SIGSTOP; `WCONTINUED | WEXITED` gives `CLD_CONTINUED`/SIGCONT; after SIGKILL, `WEXITED` gives `CLD_KILLED`.
- **The blocked stop:**
  1. A child blocks SIGTSTP and is sent one.
  2. It sees the signal pending (`sigpending`) and goes on running: it writes 'b'.
  3. It unblocks the signal, and `waitpid(WUNTRACED)` reports it stopped by SIGTSTP.
  4. After SIGCONT it writes 'u'.
- `sigaction(SIGSTOP)` gives EINVAL; `sigaction(SIGTSTP)` is allowed; `sigprocmask` with a full set blocks everything but SIGKILL and SIGSTOP.
- `alarm(60)` around the checks, so a stop that is never reported fails the test instead of hanging it.

Boot tests, one at a time under the lock:
- `make tcc64-test`: passed. clib reported "290 checks, all passed" twice (274 before, plus 16 job-control checks), compiled by tcc on TheTaaJ and with TheTaaJ's own libc.a.
- `make aarch64-tcc-test`: passed. clib reported "296 checks, all passed", with no skip.
- `make basics64-test`, `make pipe64-test` and `make aarch64-test`: passed.
- `make boot64-test`: **failed, but not here.** The debugger self-test (`stepcheck`, K262) fails: "the step flag showed in the registers" three times, and "the watchpoint's stop was not HARDWARE". It fails the same way on `k45-kernel-1` itself (TheTaaJ 765c6f476, TheKernel d28744e) without this branch, at 20 CPUs (`smp64-test`) and at boot64's own CPU count. stepcheck is Rust and doesn't use libc. Everything else boot64 checks passed on this branch: check-boot.sh rerun on the same log with only the debugger line removed. clib in that boot gave "library: 305 checks, all passed", job control included.

## Not done

- **`WNOHANG` with `WUNTRACED` or `WCONTINUED`** reports ends only, so a stop is missed until a blocking wait. It waits for `abi::wait_events::NOHANG`, which I asked MaK-WSL for in mailbox 32. When it exists, `wait_change` passes it instead of taking the ends-only path. *Closed by waitpid-events-2 (2026-12-11), on MaK-WSL's NOHANG from k45-kernel-2.*
- **`WNOWAIT` with a stop or a continue:** the kernel tells each one once, so `waitid` cannot leave it to be told again. Only an end can be left with `WNOWAIT`.
- **SIGCHLD for stops and continues:** whether the kernel sends the parent a SIGCHLD when a child stops is the kernel's (k45-kernel-1). libc's `SA_NOCLDSTOP` is not acted on here.
- **Process groups:** `waitpid(0, ...)` and `waitpid(-pgid, ...)` still mean any child, as before. There are no process groups.

## Testing note

- `make tcc64-test` and `make aarch64-tcc-test` run clib `with programs`. If "clib: job control not checked" appears, clib could not start its own children, and the test fails.
- clib's `job_control` has `alarm(60)` around it. If a stop is never reported, SIGALRM ends clib, and the test fails without hanging.
- boot64's debugger failure comes from the base branch (see above). Rerun boot64 once `k45-kernel-1` has a fix.
