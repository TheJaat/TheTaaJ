# init-giveup-1: quick ends paused before a restart, and a refused start said

*Journal entry #1170 · TheJat-WSL, 2026-12-20. On main (cdb77dd16). init only; no kernel change.*

## Why

Two lines left open at the full-1222 merge, both in init:

- **The give-up rule (MaK-WSL, suspend-lines-1).** After a wake on a 4-CPU machine, vconsole's device was not back yet: vconsole ended five times in 9 ms, and init gave up on it for good. That hit the rule "so many ends in so many seconds" (the service file's `restarts` and `restart_window`, 5 in 30 s by default). Every restart came at once, so five ends fitted in 9 ms. A moment's trouble used up the whole budget meant for a service that is broken.
- **A refused start (spawn-stdin-1).** When the kernel refused a program init was asked to start, the asker got only the error code: libc turned it into EIO, and the log had no line about it. spawn-stdin-1's stdin opened read-write took a while to find for that reason.

## Design

**A pause after quick ends, not a new counting rule.** Counting only the ends of starts that ran at least a second was the first idea. But then a service that dies at once for ever would never be given up on, and init would restart it at full speed for good. Instead, the ends are still counted as before, and restarts that come too fast are slowed down:

- A start that ends within `QUICK_RUN` (1 s) of being started is a quick end. Each service counts its quick ends in a row; a start that ran longer sets the count back to 0.
- **Only a service that has worked here is paused.** One of its processes must have run a second or more since the boot, by itself or until it was stopped (a resume stops the drivers). A service that never has keeps the old behaviour exactly: restarted at once and given up on in milliseconds. For example, an AHCI controller with no disk on it, as power64's q35 has (a PC whose only drive is the CD is the same). The first version paused it too, and fs waited 1.5 s more for the disk's driver, the shell 1.5 s more for fs. That cost a boot and bought nothing.
- The rule is `servicefile::quick` (`Starts::ended`, `Starts::stopped`), host-tested. init keeps one `Starts` a service and asks it at each end.
- The first quick end is restarted at once, as before. So a single crash costs no time, and every boot test that kills a driver once and looks for "restarting it" sees the same line, at the same moment.
- From the second quick end in a row on, the restart waits: 100 ms, then 200, 400, 800, 1600 ms, at most 2 s (`quick_pause`). The wait is the `again_at` tick that memory-manager-1 already gives a service with no memory for its next start. The loop already wakes for it and restarts it there, so no new wake-up path is needed. A `paused` flag tells the two kinds of wait apart: the log says "there is memory for it now" only after a wait for memory, and `service list` says `restarting` rather than `waiting-for-memory`.
- The give-up rule is unchanged, so for vconsole's case the five ends now take 0 + 100 + 200 + 400 ms ≈ 0.7 s rather than 9 ms. A device that comes back within that time is kept. A service that ends at once for ever is still given up on, after about 1.5 s rather than at once.
- A held driver (K14) waiting for its pause is not started a second time when its route's answer comes (`release` skips a service whose `again_at` is set).

**The refused start** is logged after the reply, as the started one is (spawn-3: the asker is not kept waiting for a line to the serial port): "[init] did not start NAME for the shell/a program: ERROR".

## What changed

- `servicefile/src/quick.rs` (new): the rule, `Starts`, and 7 tests.
- `user/src/bin/init.rs`:
  - `Service` gains `paused`, `started_at` and `starts`; `stop_service` tells `starts` how long the process ran; all four start paths (the first start, a restart, `service start`, a resume) set `started_at`;
  - the end path counts quick ends and pauses from the second one on, the pause capped by the file's rule;
  - `serve_services` takes a paused service as on its way (stop works, no second start);
  - `restart` takes the pause off without the memory line;
  - `state()` adds `restarting`; `stop_service` clears `paused`; `release` skips a waiting service;
  - `serve_request` logs a refused start.

## Bugs

The two issues this entry answers were found by others: MaK-WSL's suspend64 analysis (suspend-lines-1) and spawn-stdin-1's EIO. An independent review of the first version found three more, all fixed before the branch was pushed:

1. **A paused service could be started twice, and could not be stopped.** `service start`/`restart`/`stop` (K144) decide by `state()`. Only "running" and "waiting-for-memory" counted as on their way, not the new "restarting". So `service start` during a pause launched a process, and the pause's end then launched a second one over it: the first ran on, unwatched, its handle lost. And `service stop` answered "not running", after which the service came back by itself. Fix: "restarting" counts as on its way, as the wait for memory does.
2. **`started_at` was set on two of four start paths.** A start by `service start` or after a resume (`restart_after_resume`) measured its run from an old tick, so its quick end counted as a long run. Fix: every start sets it, and clears `quick_ends`.
3. **A file's own rule could be out of reach.** A file whose window is short for its count (`restart 8 in 5`, say) could never see its 8 ends within 5 s once pauses reach 2 s, so the service would be restarted for ever. No file sets `restart` today. Fix: the pause is capped so that the pauses before `restarts` ends take at most half the window.

4. **The first version paused services that had never worked.** Evidence: power64 failed four times of four on it, "build/power64.log.q35-reboot: the second boot did not get as far as the shell". The log showed nothing hung: ahci, with no disk on the q35, paused 100, 200, 400 and 800 ms before its fifth end. The shell came 1.5 s later than before, after the keyboard's driver, and the test ends QEMU at the second boot's keyboard. Cause: the pauses held fs, and so the shell, back on a machine whose disk driver can never work. Fix: `proven` (Design). Proof: the boots below.

## Mutations

In `servicefile::quick`, each caught by its tests:
- the `proven` condition dropped: `never_worked_is_restarted_at_once` fails;
- a long run no longer resets the count: `a_long_run_starts_the_count_again` fails.

## Not done

- **No boot reaches the pause itself.** It needs a service that has worked and then ends at once, twice. suspend64 was the case, but on main it fails before that: "the devices were not brought back to D0", the same failure as main's own runs, which MaK-WSL's suspend-lines-1 fixes. With that branch, vconsole no longer ends at the wake. The rule is covered by servicefile::quick's tests, and the code around it by the boots below. A boot check would need a service made to end on purpose (a `service crash`-like request); not made.
- A service whose device needs more than about 1.5 s to come back after a wake is still given up on. Raising its file's `restarts` or `restart_window` is the remedy if a real machine shows one. None is known.

## Testing note

- Host: `cd servicefile && cargo test`, 42 passed (7 new, servicefile::quick); two mutations above. `make user64` builds with no warning.
- **Boots** (e99ebdece on main cdb77dd16, TheKernel 9580f86), under the lock: power64-test passed twice ("power64-test passed"; the q35's ahci given up on as before, the second boot to the shell), boot64-test passed, kill64-test passed ("every disk driver and the network card's recovered from being killed mid-I/O"), aarch64-test passed ("all passed").
- suspend64-test failed as it does on main ("the devices were not brought back to D0"; see Not done).
- The first version (de3aa73d2): boot64, kill64, aarch64 passed; power64 failed (bug 4). The second (6e03b0bbe, the review's fixes): power64 failed three times of three (bug 4).
