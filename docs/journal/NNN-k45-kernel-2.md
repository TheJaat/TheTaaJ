# Job control: a wait that never waits - NOHANG (k45-kernel-2)

*MaK-WSL/sched (Track A), 2026-12-11. On `k45-kernel-1`. TheKernel at `k45-kernel-2`.*

## Why

TheJat-WSL is building libc's `waitpid` for stops and continues on `PROCESS_WAIT_EVENTS` (call 91), on branch `waitpid-events-1` (mailbox 32). They asked for one more option: **WNOHANG** for news.

Every POSIX shell's job control calls `waitpid(-1, WNOHANG | WUNTRACED)` from its SIGCHLD handler: bash, dash, and TheTaaJ's own `sh` after J57. Without such an option, call 91 always blocks until there is something to tell, so a shell could not collect a stop without blocking.

Searched first: no NOHANG or WNOHANG on any branch for call 91. libc's existing WNOHANG, for ends only, uses `OBJECT_WAIT_UNTIL` with a deadline of 0 (`libc/src/spawn.rs`).

## What was done

- **`abi::wait_events::NOHANG` = 4** (bit 2), the value TheJat-WSL asked for, and `ALL` = every option. `OPTIONS` stays the two kinds of news (STOPPED, CONTINUED), as Track B's `abi::wait::JOB` reads it.
- **Call 91 with `NOHANG`:** if no watched process has ended and none has news the options ask for, it returns **TimedOut at once**. TimedOut is what `OBJECT_WAIT_UNTIL` returns with a deadline already past, so libc maps it to `waitpid`'s 0 the way it already does for ends.
  - An end is still told first.
  - News is still taken once.
  - `NOHANG` alone (no news asked for) is WNOHANG for ends.
- **`kernel64::job::look`** (pure, host-tested): one look at the watched processes.
  - It returns an end; else the first news asked for, which it takes; else `Nothing` with NOHANG, or `Wait` without.
  - `ipc::wait_events` now loops: look; on `Wait`, block on `EXITS` while nothing is there, then look again.
  - Looking before blocking is what makes NOHANG answer at once. No wake-up is lost: `wait_while` checks its condition after the thread is marked as waiting.
- **`taaj::wait_events_now(processes, options) -> Result<Option<(usize, Event)>, Error>`:** None for nothing to tell.
- **`jobcheck`'s fifth check (NOHANG):**
  - `forever spin` with nothing pending gives `None` at once;
  - after SIGSTOP it gives `Stopped(19)`;
  - after that, `None` again.
  - The stop is there as soon as `signal_send` returns, because SIGSTOP is decided as it is sent.

## Track B's `abi::wait::JOB` (k45-shell-1): reviewed, right

The coordinator asked me to read it, since it sits on my call. It is TheKernel's `k45-shell-1`:
- a new `Waitable::Job` in `ipc::wait_for`;
- `abi::wait::JOB` = 3;
- an abi test that the wait kinds and `port::UNBIND` are each their own.

**It is right:**
- **Ready condition:** `exit_code().is_some() || has_job_news(OPTIONS)`. This only looks; it takes nothing, so `wait_events` still tells the news once.
- **Queue:** it waits on `EXITS`. `stop_job` and `continue_job` both wake `EXITS`, as an end does, so no stop or continue is missed.
- **Exec:** `has_job_news` and `exit_code` follow an exec's forward (`now()`), as `Waitable::Process` does.
- **Numbering:** 3, not 2, is correct, because `port_bind` shares the numbers with `port::UNBIND`. Binding JOB to a port falls to InvalidArgument, which is fine: nothing binds a process to a port.

**One suggestion, now possible:** after `object_wait_for` says a job is ready, the shell calls the blocking `taaj::wait_events(..., OPTIONS)` (`shell.rs`, `attend`). That is safe while the shell is the only one waiting for its jobs. If another waiter (a `wait` builtin, a future SIGCHLD path) took the news in between, the shell would block. `taaj::wait_events_now` makes that path never block. Told to the coordinator for Track B; `shell.rs` is not touched here.

## The SIGINT rule: kept

Track B says the shell no longer needs it, since a stopped job goes to the background with its prompt back. So POSIX's rule (SIGINT pending until SIGCONT) could come back. It stays as it is, for three reasons:
- TheJat-WSL's libc tests are being written against the current rule (mailbox 32);
- this step is to stay small;
- the current rule loses nothing: a program that catches SIGINT still gets it after SIGCONT, and only the default end comes early.

If it is ever changed, it is one arm in `process::decide_signal`, and TheJat-WSL must be told in the same post.

## Bugs

None found in this step.

## Goals

| Goal | How it is met |
|---|---|
| Nothing pending: answered at once | `look` gives `Nothing` with NOHANG, and the call returns TimedOut before any wait; host test `nohang_answers_at_once_and_tells_a_stop_once`; boot check 5 |
| A pending stop told once, then nothing | Same test, and boot check 5 |
| An end before news, NOHANG or not | Host test `an_end_is_told_before_news_and_with_or_without_nohang` |
| Number as asked | `NOHANG` = 4; abi test |

## How I checked it

- `cargo test` in `kernel/abi`: 68 pass (`job_controls_bits_are_their_own` now checks NOHANG).
- `cargo test --lib` in `kernel/kernel64`: **366 pass**, two of them new in `job::tests`.
- `cargo check` of the kernel for both CPUs: no warnings. `jobcheck` builds for both CPUs, clippy clean.
- `tools/lanes-check.py` passes.

## Testing note

- **Host tests:** `kernel/abi` (68), `kernel/kernel64 --lib` (366; `job::tests` covers NOHANG answering at once with nothing pending, a stop told once and then nothing, and an end before news).

### Boot tests for the night

- **`with programs jobcheck`**, on both CPUs. Expect five `jobcheck: N passed` lines (the fifth is `NOHANG`), then `jobcheck: all passed`.
- Otherwise as `k45-kernel-1`'s journal says. The plain wait (no NOHANG) now looks before it blocks. A regression there would show as `jobcheck`'s checks 1-3 hanging, or the shell's jobs (k45-shell-1) not seeing a stop.
