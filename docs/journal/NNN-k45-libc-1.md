# k45-libc-1: SA_NOCLDSTOP reaches the kernel - libc's half of K45's SIGCHLD at a child's stop and continue

*Journal entry #NNN · TheJat-WSL, 2026-12-17. On MaK-WSL's k45-chld-1 (7cdd6d093, TheKernel ada76a6). TheTaaJ only: libc/c/signal.c, libc/src/signals.rs, user/src/lib.rs, libc/programs/clib.c.*

## Why

K45's kernel half (k45-chld-1, MaK-WSL) sends SIGCHLD to a process watching a child (PROCESS_NOTIFY with SIGCHLD; libc's spawn registers it for every child) when the child stops or continues, as well as at its end. Call 98, SIGNAL_NOCLDSTOP, turns the stops and continues off for the whole process. POSIX puts that choice in `sigaction(SIGCHLD)`'s `SA_NOCLDSTOP` flag, so libc has to pass it on. waitpid's WUNTRACED/WCONTINUED and waitid's CLD_STOPPED/CLD_CONTINUED were already there (k45-kernel-2).

## What changed

- **signal.c, `sigaction`:** at every setting of SIGCHLD's action, libc tells the kernel the flag (`__taaj_signal_nocldstop`), **before** it stores the action. If the kernel refuses, the old action stays and sigaction returns -1 with EINVAL. The flag is passed as given, for SIG_DFL and SIG_IGN too: with no handler it changes nothing that can be seen, and `sigaction(SIGCHLD, NULL, &old)` still gives back what was set. `signal(SIGCHLD, h)` goes through sigaction with flags 0, so it turns stops back on.
- **libc/src/signals.rs:** `__taaj_signal_nocldstop(on)`, over **user/src/lib.rs**'s new `taaj::signal_nocldstop(bool)` (call 98). A plain wrapper, next to signals_refuse.
- **Not done: si_code for SA_SIGINFO handlers** (CLD_STOPPED or CLD_CONTINUED). The kernel does not say why a SIGCHLD came. libc could only guess by asking (call 91 with NOHANG) inside the handler, which could take another child's news. POSIX lets SIGCHLDs merge, so the handler's si_code is left as it was.

## Bugs

None found in the code. The first version of the test counted SIGCHLDs from absolute numbers, so a failing check made the next one fail too. The two mutations showed it: flag forced to 0 failed checks 3 and 4, flag forced to 1 failed checks 1, 3 and 4. Each check now counts from its own start. MaK-WSL's review found one more: a SIGCHLD still on its way from job_control's last child could land as the first stop's count, so the test now lets it land (300 ms) before counting from 0.

## Testing note

- clib: six new checks, through sigaction and signal only (chldstop.c, in jobcheck64-test, checks call 98 itself):
  1. a stop and a continue each send SIGCHLD;
  2. SA_NOCLDSTOP is kept and given back;
  3. with it, a stop and a continue (both seen by waitpid) send none;
  4. signal() after it turns stops back on;
  5. with it, a child's end still sends SIGCHLD;
  6. the old action comes back without the flag.
  When clib may not start programs, they are counted as skipped (6).
- Mutations, each in a boot of its own:
  - the flag forced to 0 fails check 3 alone;
  - the flag forced to 1 fails checks 1 and 4 alone.
- Boots: boot64-test (`library: 523 checks, all passed`), jobcheck64-test, aarch64-test and aarch64-jobcheck-test passed; smp64-test passed with boot64.
