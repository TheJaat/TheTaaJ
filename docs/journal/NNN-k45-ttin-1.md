# A background job that asks for the keyboard is stopped and said (SIGTTIN), and why TheTaaJ needs no kernel process groups (k45-ttin-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `race-1` (the night's stack). The night's list, item 10: K45's open part, "process groups (K44), SIGTTIN/SIGTTOU from the terminal". The user's standing order for the night: develop, test each branch, push, no merges; decide by the OS goals.*

## The case

Since k45-shell-1, Ctrl+Z stops the foreground job and `bg` continues it in the background. Keys go to the foreground job only (`job.number == 0` in the shell's feeding loop), so a background job cannot take them. But a job that was in front when it was stopped keeps its keyboard channel. Ctrl+Z on `cat`, then `bg`, and `cat` is back in the read it was in: it asked for a line, and will wait for ever. `jobs` shows it running, the user sees nothing, and only `fg` would show that it waits.

Unix's answer is SIGTTIN: the terminal driver stops a background process group that reads the terminal, and the shell says `Stopped (tty input)`.

## Process groups: a decision by the OS's goals

On Unix the kernel keeps process groups and sessions: `setpgid`, `kill(-pgid, ...)`, `tcsetpgrp` naming the terminal's foreground group, the terminal driver signalling a group. That is authority by number: any process may name any group it can guess and signal it (within its uid's reach). TheTaaJ is a capability system, so a program reaches another only through a handle it was given.

**The job already is the group.** The shell starts a line's programs, holds a handle to each, and signals exactly those: Ctrl+Z (SIGTSTP), `fg`/`bg` (SIGCONT), `kill %N`, Ctrl+C, SIGHUP when the terminal goes. The terminal (a program, K44/K115) never signals anyone; the shell, which owns the jobs, does.

So SIGTTIN is sent by the shell, through those handles:
- **When a background job asks for the keyboard.** A program asks with `abi::stream::WANT` on its input channel, which the shell already watches (`Source::Asking`). From a background job, the shell sends SIGTTIN to each of its programs still running. The kernel stops each (SIGTTIN is in `STOPPED_BY_DEFAULT`, K45's kernel half), the stop comes back as a wait event, and before the next prompt the shell says `[N] stopped (wants input)  LINE`.
- **When `bg` continues a job still waiting for a line** (it was stopped inside its read, so it will not ask again): stopped again at once, as a Unix job is when its read is retried.
- `jobs` lists it as `stopped (wants input)`. `fg` continues it in front, and its question is still asked (`wanted`), so the next line typed goes to it.

No new kernel object, no number anyone can name. The libc's `getpgrp`/`setpgid`/`getsid` stay as they are: each process its own group and session, which is honest. TheTaaJ has no kernel groups, and no program can signal one.

**SIGTTOU is not built**, and is not missing. POSIX sends it to a background job that writes to the terminal only when `stty tostop` is set, and TheTaaJ's line discipline has no `tostop` (K?-line-discipline). With it off, POSIX lets background output through, which is what TheTaaJ does. If `tostop` comes, the same pattern serves: the shell, which carries a job's output, stops it.

**SIGCHLD on a stop** stays open. The shell learns of stops through wait events (`abi::wait::JOB`), and C programs through `waitpid(WUNTRACED)` (waitpid-events-1). A SIGCHLD to the starter is a separate step.

## What changed

- **`user/src/bin/shell.rs`:**
  - `Job::wants_keyboard`, `Job::stop_for_input` (SIGTTIN to its live programs, with a log line `[shell] job N: asks for the keyboard in the background - stopped (SIGTTIN, K45)`), and `Job::stopped_as` ("stopped (wants input)" for a SIGTTIN stop, else "stopped");
  - the WANT handler stops a background job instead of asking the terminal for keys;
  - `bg` stops again a job still waiting for a line;
  - `report_jobs` and `jobs` say `stopped (wants input)`.
- **Makefile:** boot64's keys `cat > ttinf`, Ctrl+Z, `bg`, `jobs`, `fg`, `ttinword`, Ctrl+D, and three EXPECT_JOBS patterns: the Ctrl+Z stop, the SIGTTIN log line, and `jobs`' `stopped (wants input)  cat > ttinf`.
- **`check-boot.sh` (TheKernel):** after the boot, `ttinf` on the disk must hold `ttinword`. That is the proof that the job stopped for input got the keyboard back with `fg`.

## Bugs

1. **My first version missed the case it was written for.** It stopped a background job when it *asked* for the keyboard. But `cat` stopped by Ctrl+Z had already asked, before the stop. After `bg` it is still in that read and sends no new WANT, so it would never be stopped. Found by reading the code path before any boot. The fix is the `bg` check above (`wants_keyboard`).

2. **`fg` never gave a job its keyboard back** (from k45-shell-1, so already merged).
   - **Evidence:** the first boot64 run. The new part worked: `bg` led to `[shell] job 1: asks for the keyboard in the background - stopped (SIGTTIN, K45)` and `"cat": stopped by SIGTTIN (K45)`, and `jobs` showed `[1]+ stopped (wants input)  cat > ttinf`. Then `fg` continued it in the foreground, but the line typed after it never arrived. `ttinf` was empty (`0  ttinf` in `ls -s`), the check failed, and the keys typed next (the following test lines too) went nowhere until a later step's Ctrl+C ended `cat`.
   - **Cause:** the terminal reads keys only when asked (`abi::display::READ`). The shell asks when a program in front asks for input (its WANT). A job brought back by `fg` asked long before, while it was in front the first time or in the background, so nothing asked the terminal again. This is true of any job stopped inside a read, Ctrl+Z on `cat` then `fg`, with or without SIGTTIN. k45-shell-1's journal says such a job "gets it again when `fg` brings it back", but its boot test brought back only `forever sleep`, which never reads.
   - **Fix:** `fg` asks the terminal to read when the job's question is still open (`wants_keyboard`), as the WANT handler does.
   - **Proof:** the second boot64 run, below: `ttinf` holds `ttinword`.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `boot64-test`, first run | **failed** | The new part worked; `fg` gave no keyboard back (Bug 2) |
| `boot64-test`, after the fix | passed (609 s) | `[1]+ stopped  cat > ttinf` (Ctrl+Z); after `bg`, the SIGTTIN line and the kernel's `stopped by SIGTTIN`; `jobs`: `[1]+ stopped (wants input)  cat > ttinf`; after `fg`, `ttinword` typed reached it: the disk's `ttinf` holds `ttinword` (check-boot.sh). Every other check of the boot (the earlier job-control steps among them) unchanged |

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
