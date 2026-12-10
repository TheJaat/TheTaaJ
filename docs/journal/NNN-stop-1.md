# Init stops with SIGTERM before SIGKILL; a closed terminal is a hang-up (stop-1)

*MaK-WSL/desktop, 2026-12-10. On a merge of `focus-check-1` (term-4, term-5) with `shell-7`. The coordinator asked for it after shell-7 found that `trap ... TERM` and `trap ... HUP` could run only through `kill`.*

## Why

shell-7 made `trap` work for every signal at the keyboard, and found two gaps:
- Nothing in TheTaaJ sent TERM: init stopped services with `process_kill` (SIGKILL), when asked, at shutdown and from the watchdog.
- Nothing sent HUP: closing a terminal's window or pane just closed the shell's channels.

On Unix, both are how a program learns that it should save its state and go. TheTaaJ's programs had no such chance.

## What it is

- **init, `end_gently`** (one new function; `stop_service` and `shut_down` call it):
  - SIGTERM, then the service's grace, then SIGKILL.
  - It logs which ended it: `[init] NAME ended on SIGTERM, in N ms`, or `[init] NAME needed SIGKILL: still running N s after SIGTERM`.
  - A service that does not catch SIGTERM ends at once, as before: the kernel kills on an uncaught TERM (`process::send_signal`). So no shutdown waits on today's services.
  - The watchdog still kills at once: a service that does not answer would not run a handler either.
- **The grace** is `STOP_GRACE`, 3 s, the same for every service. At shutdown the graces together are bounded by `SHUTDOWN_GRACE`, 10 s. Each service gets 3 s or what is left, whichever is less; once the 10 s are spent, it gets SIGKILL at once (`saturating_sub`, grace 0). The services are still stopped one by one in reverse order (K149), so the disk's driver still goes after the file service.
- **A grace per service** would be a `stop after SECONDS` line in its file (0 to 30, default 3). `servicefile` is TheJat-WSL's, so it is not changed here. The exact parser change is proposed to them in the mailbox; init would then read `service.file.stop_grace` in place of `STOP_GRACE`.
- **The shell's `poweroff` and `reboot`** no longer block in `receive` for init's answer. They wait in 100 ms steps, and return when a caught signal has come, so that its trap runs (traps run between commands). With `trap 'write notes saved; exit' TERM`, init's SIGTERM saves a file and ends the shell within its grace.
- **A hang-up in the shell** (`shell.rs`):
  - **While a foreground job runs** and the terminal goes (its keys channel closes), that job's programs get SIGHUP: the terminal's foreground process group.
  - **At the prompt**, when the keys channel closes: HUP's trap runs if one is set (the signal is marked as come, then the language runs a no-op, which runs the traps). Then every job still running gets SIGHUP. Then the EXIT trap and the end, as before.
  - HUP is not raised for real: uncaught, it would kill the shell before its EXIT trap.
- **Docs:** `docs/using-taaj.md`'s shell paragraph.

**Not changed:** libc's sh files and signal.c (TheJat-WSL's). init.rs is changed only in `stop_service`, `end_gently` and `shut_down`; the hunks were sent to Track D, which edits init's start order, before this was committed.

## Bugs

None found while writing it. The merge it stands on had two conflicts, both resolved by keeping both sides:
- `shell.rs`: term-4's `opener`/`is_marked` beside shell-6's `Completing`;
- the kernel's `gui-test.sh`: term-4/5's checks beside shell-6's EXIT-trap check.

The merged shell, term and init build for x86_64.

## How I checked it

- The proposed `stop after` parser was written and host-tested in `servicefile` (its 11 tests pass, with new cases: 0, 10 and the default read, 31 and `soon` refused), then taken out of this branch: the diff is in the mailbox proposal.
- `cargo build --release` of `shell`, `term` and `init`, for x86_64 and AArch64: clean.
- **Boot tests: for the night** (the user's rule):
  - **`power64-test`:** pc-off sets `trap 'write termsaved on-term; exit' TERM`, then `poweroff`. It checks `[init] shell ended on SIGTERM, in N ms`, and that `termsaved` holds `on-term` on the disk afterwards (`tfstool get`). Its other checks (the disk shut down before blk is stopped, the services stopped in order) see whether the graces changed anything.
  - **`gui64-test` and `aarch64-gui-test`:** in tab 2's last pane, `trap 'notify hup in the pane' HUP` and `forever`, then Ctrl+Shift+W. They check `the terminal is gone: SIGHUP to the foreground job (1 programs)`, `a hang-up: HUP's trap ran`, and the notification `hup in the pane`.
  - **`boot64-test` and `aarch64-test`:** `service stop dev` (EXPECT_SERVICE) now goes through SIGTERM; dev does not catch it and ends at once.
  - **`kill64-test`, `stall64-test`, `nvme64-test`, `ahci64-test`, `usb64-test`, `net64-test`:** their watchdog restarts (`ended with code -1001`) must be unchanged.

## Not done

- **Programs started for the shell** (not services) are not stopped by init at shutdown: init does not keep their handles. They end with the machine. Giving them TERM too would need init to remember what it started for the shell.
- **A terminal that crashes** is not a hang-up for its panes' shells: term-4 brings the panes back with new shells, and the old ones end as their channels close, so they do get the hang-up. But the first terminal's shell is init's, and it survives.
- **`stop after SECONDS`** waits for TheJat-WSL's `servicefile`. Then a service that saves state (logd, settingsd, keyd) could catch SIGTERM and set its own grace; that is each service's step.
- **Ctrl+C at the prompt** is unchanged (INT, shell-6).

## For the coordinator

- No work item names TERM or HUP. It is shell-7's gap: J120's `trap` (TheJat-WSL's item) now gets real signals at the keyboard, and K45's job control gets the hang-up. Rows to touch: none of MaK-WSL's.
- **Track D:** the init.rs hunks are `stop_service` (two lines), the new `end_gently` after it, and `shut_down` (a deadline, and its kill and wait replaced by `end_gently`). They are self-contained, and away from the start order.

## Afterwards: `stop after SECONDS` (TheJat-WSL's yes, mailbox 15)

TheJat-WSL agreed to the servicefile change proposed in mailbox 59, so it is now part of this branch, as a new commit on `stop-1`. It is merged forward through the branches stacked on it, never rebased.

- **`servicefile`:**
  - `stop after SECONDS`, 0 to 30;
  - `Service::stop_grace`, `STOP_GRACE_DEFAULT` (3) when the file does not say;
  - 0 means SIGKILL at once;
  - the errors `stop never, or stop after SECONDS` and `stop after: 0 to 30 seconds`.
- **init** reads `service.file.stop_grace` where it had `STOP_GRACE`, in `stop_service` and `shut_down`, and that constant is gone. At shutdown each grace is still cut to what is left of `SHUTDOWN_GRACE` (10 s).
- **No service file says it yet**, so every service keeps 3 s.
- **The shell** (stop-2) gives its children 2 s. That is under the 3 s default, and a `stop after` for the shell must stay above 2 s.
- **Checked:** `servicefile`'s host tests (11 pass), with the proposal's own cases. `init` builds for x86_64. The boot tests for the night are unchanged: power-test's pc-off and pc-button read init's lines, which do not change.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- The proposed `stop after` parser was written and host-tested in `servicefile` (its 11 tests pass, with new cases: 0, 10 and the default read, 31 and `soon` refused), then taken out of this branch: the diff is in the mailbox proposal.
- `cargo build --release` of `shell`, `term` and `init`, for x86_64 and AArch64: clean.
- **Boot tests: for the night** (the user's rule):
  - **`power64-test`:** pc-off sets `trap 'write termsaved on-term; exit' TERM`, then `poweroff`. It checks `[init] shell ended on SIGTERM, in N ms`, and that `termsaved` holds `on-term` on the disk afterwards (`tfstool get`). Its other checks (the disk shut down before blk is stopped, the services stopped in order) see whether the graces changed anything.
  - **`gui64-test` and `aarch64-gui-test`:** in tab 2's last pane, `trap 'notify hup in the pane' HUP` and `forever`, then Ctrl+Shift+W. They check `the terminal is gone: SIGHUP to the foreground job (1 programs)`, `a hang-up: HUP's trap ran`, and the notification `hup in the pane`.
  - **`boot64-test` and `aarch64-test`:** `service stop dev` (EXPECT_SERVICE) now goes through SIGTERM; dev does not catch it and ends at once.
  - **`kill64-test`, `stall64-test`, `nvme64-test`, `ahci64-test`, `usb64-test`, `net64-test`:** their watchdog restarts (`ended with code -1001`) must be unchanged.
- `stop after SECONDS` (added afterwards): `servicefile`'s host tests, 11 pass; `init` builds for x86_64.
