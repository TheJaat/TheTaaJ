# K?-cat-stall: every stall all CPUs idle with interrupts on, and none in 40 boots since 2026-12-06 (cat-stall-4)

## Why

K?-cat-stall (`docs/lanes.md`, `sched`): in the PC's `boot64-test`, after `cat long`, the shell never came back and the serial line said nothing more. It was first seen twice in about twenty boots (entry 317, `devices-irq-dma`).

`cat-stall-1` (entry 596) read the output path and found no race. It ruled out the serial line alone (the screen had no prompt either) and `sched-13`'s claimed idle CPU (CPU 0's tick rescues within 10 ms). It left three hypotheses that reading could not tell apart:
- **(a)** the shell's wake-up on cat's exit lost;
- **(b)** a lock held for good;
- **(c)** the shell blocked on its output.

`cat-stall-1` and `cat-stall-2` (entry 597) made a stalled boot leave its evidence. `cat-stall-3` (entry 598) fixed a real lost typed line in the shell, but showed that it is not what `cat long` hits. The row has stayed open since 2026-12-10.

This entry does what `oom-stall-2` did for its item: counts the night runner's kept logs, and reads the evidence the stalls left.

## What changed

Nothing in the code: a journal entry and its who-does-what row. Lane rows are the user's to edit, so the proposed wording is below and not written into `docs/lanes.md`.

## What the kept logs show

**Where:** `~/.cache/taaj-night/logs` on MaK-WSL, the night runner's kept logs from 2026-11-28 to 2026-12-12. That is 40 runs, with 53 `serial64.log` / `serial64-uefi.log` files from `boot64-test` and `boot64-uefi-test`. Nothing newer is kept on this machine; since 2026-12-13 the night tests run on TheJat-WSL.

**The symptom, as counted:** the log has the shell's `[shell] line: "cat long"`, and no later `[shell] line: "` for another line. Every stall ends the same way:

```
line 299 of 300
line 300 of 300
[process] 284 "cat" exited with code 0
```

| Run date | boot64 logs with `cat long` | Stalled | Stalled logs |
|---|---|---|---|
| 2026-12-03 | 9 | 1 | `boot-3-1` (serial64) |
| 2026-12-04 | 24 | 4 | `sched-yield-2`, `shell-1-3`, `shell-1-6` (serial64), `shell-2-1` (serial64-uefi) |
| 2026-12-05 | 14 | 0 | |
| 2026-12-06 | 18 | 1 | `arch-k205-2` (serial64-uefi, the 17:25 run) |
| 2026-12-07 | 6 | 0 | |
| 2026-12-08 | 4 | 0 | |
| 2026-12-11 | 6 | 0 | |
| 2026-12-12 | 24 | 0 | |

- **Up to and including 2026-12-06:** 6 stalls in 65 boots, about 9 %.
- **After it:** none in 40 boots.
- **At the old rate,** 40 clean boots in a row would happen about 2 % of the time (0.91^40 ≈ 0.023). So something most likely changed, but this falls short of proof. The 16 boots from 2026-12-07 to 2026-12-11 alone would be clean about 22 % of the time even at the old rate.
- One log on 2026-12-03 has no `cat long` at all and is not counted.

## What the stalls left: every CPU idle, interrupts on

Five of the six stalls left `$LOG.cpus` (`qemu-boot.sh`'s two samples, a second apart; `cat-stall-1` added the fuller `$LOG.stall` later, and no stalled boot64 has made one since). In all three read in full (`sched-yield-2`, `shell-1-3`, `arch-k205-2`), both samples show:
- **every CPU (four) at `HLT=1`**, all at the same RIP in each boot (`ffffffff8012ee42`, `…edb2`, `…c752`: one kernel instruction per build, the idle loop's halt by every sign);
- **RFLAGS 0x246 / 0x206, so IF set on every CPU**: interrupts on;
- CPL 0, the kernel's code segment.

What this settles between `cat-stall-1`'s three hypotheses:
- **(b) a lock held for good: ruled out.** A CPU spinning on a lock is not halted, and an `IrqLock` holder has IF clear. Here every CPU halts with interrupts on.
- **(a) a lost wake-up, or (c) the shell blocked on its output, with whatever it waits for also asleep: what is left.** Nothing runs, so nothing is spinning or looping: someone is waiting for an event that already happened, or that nothing will now cause.

## What could have changed by 2026-12-07 (not settled)

- **wake-lost-1 (entry 465) is not the change in time:** it merged on 2026-12-12, and the 16 boots from 2026-12-07 to 2026-12-11 were already clean.
- **Nor does it reach this path by reading.** Its bug 2 was SIGCHLD sent before the exit code was published, found by a handler's `waitpid(WNOHANG)`. The shell has no SIGCHLD handler. It waits on the child's process handle (`wait_for` → `attend` → `taaj::object_wait`, then `taaj::wait_any`; `user/src/bin/shell.rs` on main of 2026-12-06, 0c773949c). In the old `end_current` the code was stored before `link.life.ended()` woke the waiters, which is the right order for that wait.
- **Main's merges between the stalled run (2026-12-06 17:25) and the next clean ones** were entries 349-353 (boot-4, arch-k205, desktop-2, night-checks): bigger pages' boots, the AArch64 thread-locals' placement, `qemu-boot.sh`'s screenshot timing, and test disk room. None touches the shell's wait or the kernel's wake-ups by its description.
- **So the cause is not identified.** It may have been a host effect of those nights (the 2026-12-04 run had four of the six), or a change not yet tied to it. The night runner's host fixes of the time (`thp-defrag.service`, 2026-12-03) came before the 2026-12-04 cluster, so they are not it either.

## Bugs

None found in the code. The finding is about the item:
- **Evidence:** the table above, and the register samples.
- **Cause of the item staying open:** nobody counted after `cat-stall-1` to `-3`; the evidence capture was waiting for a stall that has not come back.
- **Fix:** this count, and the proposed row below.

## Tests

None run (no code changed). The counts can be made again from the kept logs: for each `serial64*.log` holding `[shell] line: "cat long"`, check for a later `[shell] line: "`.

## What is still missing

- **TheJat-WSL's night logs since 2026-12-13** (on their machine) to be counted the same way. If they show no stall either, the item can close.
- **If a stall comes again,** its `$LOG.stall` (all registers, PIC, LAPICs, and the kernel's state dump via SysRq or NMI, `cat-stall-1`) shows which thread waits on what. The dump (K222, `debug-1`) is now merged, so the next stall names the shell's wait and cat's and proc's states.
- **Proposed lane row** (for the user's say): *"K?-cat-stall | 2 | Not seen since 2026-12-06: 6 stalls in 65 kept boot64 runs to then, none in 40 after (cat-stall-4). Each stall had every CPU halted with interrupts on, so a lost wake-up or the shell blocked on its output, not a lock (cat-stall-1's hypotheses a or c). Cause not identified. Close once TheJat-WSL's night logs since 2026-12-13 show none; a stall leaves `$LOG.stall` with the state dump."*

## The goals

- **No hidden failures:** an item is closed by numbers, or stays open with what is known written down, not left reading "20 boots tonight" for a week.
- **Evidence before guessing:** the register samples already there ruled out half the hypotheses; reading them cost nothing.

## Testing note

Nothing to boot for this entry. To count again: the kept boot64 logs (`serial64.log`, `serial64-uefi.log`) of every night run since 2026-12-13 on TheJat-WSL - a stall is `[shell] line: "cat long"` with no later `[shell] line: "`, and leaves `serial64.log.stall`.
