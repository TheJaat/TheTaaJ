# A start no longer asks the registry for init each time, and taaj::start loses no handles (spawn-10)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (K212, the user's "keep doing next items" and "do next"). From `main` (85e38ce33): libc's spawn.rs and taaj's start.rs.*

## Why

spawn-9 split init's answer to a start. The largest part on 2 and 4 CPUs was "sent → init has it", 58-149 µs, while the kernel's own part of the call is 16-21 µs. The libc side was then taken apart with scratch stamps, never pushed (TheTaaJ commits on `vconsole-2` 22eb94f73, TheKernel 64fe840: spawn-8's scratch schedbench; `TAAJ_CPU=host`, KVM).

| Round | What was stamped | What it found |
|---|---|---|
| 52 | whether each `call_reply` woke init onto the asker's CPU (a kernel counter) | always: 72 of 72, 76 of 76, 82 of 82 - no wake across CPUs |
| 53 | the call, init's wait returning, init having the request | the call to init's wait 16-21 µs, then 3 µs; **libc's own work before the call 35 / 74 / 129 µs** on 1 / 2 / 4 CPUs |
| 54 | each step of `ask_init` before the call | the mounts 3-4 µs, the descriptors' channel 6-7, the group 1, encoding 4-5; **the first step 24 / 109 µs** |
| 55 | wall and CPU time over that first step | 24 wall / 9 CPU on 1 CPU; 106 / 76 on 4: the thread is busy, mostly in the kernel |
| 56 | the `duplicate` call apart | 1 µs |
| 57 | the `Vec` and the heap's free list apart | the `Vec` under 1 µs (3 free blocks); **the rest, 23 / 98 µs: `services.lookup("init")`** |

Every start asked the registry for init's channel - a call to another process, the registry, often on another CPU - and closed it again at the end. On 4 CPUs that one lookup was a third of init's answer.

## What changed

`user/src/start.rs` (taaj) and `libc/src/spawn.rs`:
- **`taaj::start::kept(Kept::Init | Kept::Files)`**: a service a start needs is looked up at a process's first start and kept in a static. Later starts use it. The shell already keeps its own the same way (`shell.rs`, `self.init`). libc's posix_spawn and Rust's `taaj::start` share the kept handles, so a program that starts programs both ways holds one handle each.
  - Two threads starting their first program at once each look one up. A compare-and-swap keeps one, and the other is closed unused.
  - All of a process's threads share the handle: a channel's sending end takes sends from any thread, and each start's answer comes on a channel of its own (`call_reply`'s reply end).
- **`ask_init` no longer closes it** on any of its nine ways out.
- **`kept_again`**: when the call fails with `PeerClosed` and nothing was sent, the kept channel is an init's that has ended (an init started again). It looks up again, keeps the new channel in place of the dead one, and asks once more. The handles are still the caller's, as they are for any send that failed.
  - `taaj::start` does the same for the file service: a size asked of a kept one that has ended (`Unreachable(PeerClosed)`, which a missing file never gives) looks it up again and asks once more.
  - The dead handle is left open, not closed: another thread may be in a call on that number right now, and a closed number may already name a new handle when that thread uses it - a start sent somewhere else. One dead handle per init started again is the cost.

**What a process holds now:** one more handle, from its first start on. Short-lived programs take theirs with them. boot64-test's leak check compares `ps` before and after the programs it runs, and the shell, which starts the first `ps`, holds its own handle in both tables.

- **`taaj::start` asks init with `call_reply`** (one call for the request and its answer), as libc has since call-reply-1: init is woken onto this CPU and the answer back. It sent and then received, waking across CPUs.

## Tried, and taken back: init gives way after its reply

spawn-9 found init keeping the CPU after it replied, on 1 CPU: 86 µs of a start before the asker ran. TheJat-WSL agreed (mailbox 284) to one `yield_now` in init after the `ok` reply, before its log lines. It was written (commit c777c9ae, never pushed) and measured in round 61 against this branch without it, on vconsole-2's base, `TAAJ_CPU=host`, two runs each. Medians of init's answer, µs:

| | without the yield | with it |
|---|---|---|
| 1 CPU | 94, 93 | 91, 98 |
| 4 CPUs | 95, 100 | **128, 130** |

**No gain on 1 CPU, and 30 µs lost on 4, so it was taken out.** Round 61's tests of it (boot64, aarch64, crash64, log64) passed, but a change that costs is not kept. Why no gain on 1 CPU: with the lookup gone, init's answer there is now ~94 µs in all, much less than spawn-9's 195 (a busier host that day). On 4 CPUs the yield is a system call and a trip through the scheduler with the asker usually already on another CPU. The rest of the 1-CPU answer (its p75 is ~250 µs: about one start in four waits longer) is still open.

## Bugs

### Bug 1: `taaj::start` lost two handles at every start (found in review, before this change)

- **Evidence:** `start_with_environment` looked up "init" and "files" at every start and closed neither: no `close(init)` on any path, and `Files` has no `Drop`.
- **Effect:** every program that starts programs with it - sshd (a `sh` per command), debugserver, `debug`, git's credential helper, ipcbench - lost two handles per start, for as long as it ran. sshd serving many commands would run out of handle slots.
- **Cause:** the lookups were written in K60's ipcbench (0699f5911), whose two starts did not matter, and the function was used more widely later.
- **Fix:** the kept handles above: looked up once, never lost.
- **Proof:** the code has no lookup per start any more. Round 59 runs ssh64-test, debug64-test and ipcbench64-test on it.

Review of the rest, no bug found: every way out of `ask_init` (nine closes removed, the handles still closed by `close_given` where they were); the retry only when not sent (`sent: false`); the lookup race (the loser's handle closed unused); a dead handle never closed (above).

## Tests

- `cargo check` of libc, and of ipcbench, sshd and debug (taaj's `start` users); clippy has no warning of its own.
- **Round 58, libc's part alone** (the first commit, 7b9922ab7, on main's kernel de6d596): crash64-test and inithang64-test (init started again), kill64-test, boot64-test (its `ps` leak check) and aarch64-test all passed.
- **Round 58, before and after** (the same change on `vconsole-2`, so the log goes through the virtio console: TheTaaJ 22eb94f73 against e9d70539 (scratch), TheKernel 64fe840 (scratch timings), `TAAJ_CPU=host`, two runs each). Medians in µs:

| | before | after |
|---|---|---|
| init's answer, 4 CPUs | 374, 363 | **174, 178** |
| init's answer, 4 CPUs, p90 | 542, 596 | 348, 392 |
| schedbench's "init and kernel at least", 4 CPUs | 712, 711 | **499, 464** |
| init's answer, 1 CPU | 210, 270 | 204, 234 |
| schedbench's "init and kernel at least", 1 CPU | 868, 1178 | 899, 1062 |

  On 4 CPUs init's answer halved, about 200 µs less per start. On 1 CPU the gain (one lookup, ~23 µs) is smaller than the runs' spread; schedbench's whole spawn there read 1251, 1292 before and 1578, 1448 after, while its step medians did not move the same way. Round 60 ran 1 CPU three more times each way, on a quieter host (every number about half of round 58's):

| 1 CPU, µs | before | after |
|---|---|---|
| schedbench's whole spawn | 704, 1362, 730 | 643, 610, 695 |
| schedbench's "init and kernel at least" | 448, 1102, 471 | 426, 432, 553 |
| init's answer, median | 106, 333, 109 | 94, 94, 138 |

  The second before-run (1362) met a busy host. Leaving it out, 1 CPU gains a little (about 10 µs, near the lookup saved there) and loses nothing: round 58's worse 1-CPU numbers were the host, not the change.
- **Round 59, the whole of `taaj::start`'s part** (fd38d1580, main's kernel): ssh64-test (sshd starts `sh` for each command through it), ipcbench64-test, debug64-test (both start programs through it), crash64-test, inithang64-test, kill64-test, boot64-test and aarch64-test all passed.

## Testing note

The branch is libc's and taaj's part (fd38d1580); init.rs is as on main. Passed on it or its first commit (main's kernel de6d596):
- round 58: crash64, inithang64, kill64, boot64, aarch64;
- round 59: ssh64, ipcbench64, debug64, crash64, inithang64, kill64, boot64, aarch64.

Measured on vconsole-2's base: rounds 58 and 60. Round 61 measured a yield in init, taken back.

Still to do before a merge: a full test64. The kept handle is one more in every program that has started another, and only the whole suite says whether some other check counts handles.
