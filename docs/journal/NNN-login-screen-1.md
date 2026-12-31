# login-screen-1: the graphical log-in screen, each session a sealed group, Log off (K108)

*Journal entry · TheJat-WSL, 2026-12-30. On `stack-batch-1` (fab70a843; TheKernel dfa23ac). TheKernel: kernel64 (sched.rs, ipc.rs, process.rs), abi (job_terminal SEAL and WITHIN; init BIND, BOUND, SEAL, SEALED; display FORGET), scripts/login-test.sh. TheTaaJ: init (init.rs, init.conf), the shell's log-in (shell/login.rs, shell.rs, shell.service), users (logoff.rs), gui (greeter.rs new, protocol.rs, trusted.rs, apps.rs, deskmenu.rs, choosers.rs), display.rs, term.rs, edit.rs, window.rs, choosecheck.rs, idl/display.idl (and what it writes out), taaj (lib.rs), libc/programs/cstay.c, the Makefile. The design, reviewed before any code: docs/design/login-screen.md.*

## Why

After the speed work, the user's order: the log-in screen and Log off (k180-decision-1, milestones "Later"). Before this branch:
- the log-in at the PC was text in the first pane of the terminal's window;
- a session ended only when its shell did (`exit`), and only the shell ended: every program it had started and left running (`counter &`, a pane, a program's own child) **lived on into the next user's session with the old user's names**, and so did its windows, the clipboard, the notices and pane 0's scrollback;
- there was no Log off.

The brief: a greeter at boot when users exist, by keyboard alone and with every accessibility aid; the session given exactly its user's capabilities; Log off from the menu, Ctrl+Alt+Delete and `exit`, that asks programs to close, then ends every process, gives back the views, locks the keys and returns to the greeter - **nothing may survive, tested**; the lock screen and first boot as before.

## What changed

### 1. The log-in screen is the display's own trusted screen

`gui::greeter` is a screen of `gui::trusted`'s kind, drawn only by the display: every key goes to it, the pointer to nobody, nothing of the windows is drawn, and Ctrl+Alt+Delete always brings up the real one. No program can imitate it or read what is typed. It has a name field and a password field (decision 3: no list of users, so names stay private), the keyboard layout and Alt+Shift to change it, the magnifier, high contrast and the screen reader (which says "star" for each password character and never a byte of it).

The log-in sends GREETER with a channel on `windows.sessions`; the display keeps that channel in its hold (`greeter`), so a display that crashed comes back covered and asks again with HELLO. What is typed goes to the log-in whole (UTF-8, at most 256 bytes, `TYPED_MAX`), every copy wiped with volatile writes; the log-in copies it into a `Secret` of fixed room and wipes the message. No display answering in 10 s, or none at all: the text prompt, as before.

### 2. Each session is a group the kernel can seal (TheKernel)

- `JOB_TERMINAL` SEAL (5): the group is sealed for good, so no process can be started in it or in any group inside it, no group made inside it, and no exec into it; every process in it and the groups inside it (APART ones too) is killed; it answers how many are still counted. As Linux's `cgroup.kill`.
- `JOB_TERMINAL` WITHIN (6): is a group inside another.
- A start racing the seal either lands before it, and is killed with the rest, or is refused: the spawn path sets the group, fences, and checks the seal; `seal()` stores and fences (a Dekker pair). A killed thread stops before its first instruction (`stop_if_killed` at thread entry).

### 3. init: start channels bound to a group

- A new channel, `init.bind`, held only by the log-in (`shell.service` `uses`; never in anybody's names). BIND with a group answers a new start channel bound to it, served on a thread of its own, at most `BOUND_MAX` = 8.
- On a bound channel a start that names no group is put in the bound group; a group it names must be inside it (WITHIN). REPLY is required.
- SEAL on the binder's control end (or that end closing) drops every start still queued, closes the channel, and answers SEALED.
- `build-code.carry` (cargo's, which no handle stands for) now refuses a start with no GROUP, except an exec.
- When init gives up on the log-in and lets go of its hold, it seals and kills the group kept there as `session`, and nothing else a service keeps.

### 4. The log-in: the session started in its group

`session()` makes the group, binds a start channel to it, keeps the group in the hold under `session` (and starts nothing unless that record was really sent: fail closed), and gives the session that channel as its `init`. Every session, an administrator's too, gets its names by Give. A log-in started again after a crash ends the session it finds recorded (`end_left_session`).

### 5. Log off

From the panel's menu (Log off, with a question that counts the open windows and how many have unsaved work: a new window request, UNSAVED, which `edit` sends), from Ctrl+Alt+Delete then O, and from `exit` in the session's first shell. The menu and O go to the log-in on the session's CHECKER (LOG_OFF), which only the display holds. `users::logoff` holds the steps and their deadlines, host-tested:
1. the session's windows asked to close (`GRACE_MS` = 10 s): a program with unsaved work asks first;
2. the screen covered ("Logging off...");
3. the bound start channel sealed;
4. the user's key ring locked;
5. SIGTERM to the group, then up to `TERM_MS` for it to empty;
6. the group sealed and killed, again every 10 ms, until it counts none. Never finished while a process is counted: a WARNING after `KILL_MS`, and the next user is not let in.

Then the display ends the session's windows, clipboard, notices and desk picture; pane 0 gets a full reset (`ESC c`, scrollback cleared) and every key typed and not taken is dropped. Then the terminal forgets what it keeps for a crash (a new display message, FORGET, answered on a channel of its own; the first pane's only): the session's other panes closed, pane 0's screen, history and half line cleared, the shells left with init that no pane names let go of, and its kept memory - init's own object - written at once, so a terminal crash right after the log off brings nothing of the session back. The log-in waits for that answer, asking again a second apart, and lets no one in until it comes (fail closed). Only then does the greeter ask again. Where the terminal cannot answer, it is because nothing is left: the serial line keeps nothing and answers at once, and a terminal init gave up on has had its kept text wiped and its screen closed by init (`term_gone`), which the log-in sees as its FORGET refused.

### 6. login64-test

Two boots on one disk: users ann (an administrator) and bob made; then the greeter (screendump), a wrong password (the wait), bob's session with `cstay` (ignores SIGTERM and SIGHUP; its child moves to a group of its own with setpgid), a pane and a window; Ctrl+Alt+Delete O; every one of them gone (the log's counts; `ps` in ann's session shows nothing of bob's), the greeter again (screendump); ann logs in, locks and unlocks with her password, and logs off from the menu.

## Not done

- **An administrator's session is not contained** (decision 6): it holds `init.services`, `system.debug` and the whole disk, and can leave a program running past its log off, as root can. It is ended as a user's is. In the threat model.
- **init started again during a session** (keeper restarts a hung init): the bound channel's threads die with the old init, and the session can start nothing more until its log off. Nothing escapes; taking bound channels back is for later.
- **SSH sessions** (logind's) are not sealed yet, and a user's own SSH session outlives the console's Log off with its programs and ring, as any SSH session does.
- The machine's file chooser holds the whole disk and is the display's (decision 1): narrowing it is for later.
- FORGET comes on pane 0's screen channel, which the session's shell is given too: a program of a session (or a copy of that channel carried out through the user's SSH session) can make the terminal close its other panes, as CRASH_TERMINAL can crash it. A channel of the log-in's own for it is for later.
- The seventh Give handle fills GIVEN_MAX.
- A list of users, a picture per user, Shut down and Restart from the greeter, Ctrl+Alt+Delete required before log-in, a Caps Lock warning, switching users without logging off.
- A process the kernel cannot finish killing keeps the next log-in out until a restart (fail closed, in the design's failure table).
- If `windows.sessions` is listed but its display never answers (a display that cannot draw), the first text prompt comes after 10 s. Not seen on any boot test.

## Bugs

None found in the code that was there before, except that the session's left-running programs, windows and clipboard outlived it (the reason for the branch). In this branch's own work:
- Design reviews, rounds 1-4 (each answered in the design's "Review" sections), found among others: keys typed during a log off reaching the next session (now dropped until 0.2 s quiet); BIND on `init` letting any SSH session take every bound channel (moved to `init.bind`); init sealing any group a service kept (now only `session`); a race test that could not fail (rewritten; what it cannot prove is said in it); the hold's record failing open; the log-in's start leaking a group copy.
- Boot run 1: Give refused the session's `init` ("registry did not make its names"): init handed the bound start channel back with RECEIVE. It is now duplicated send-only.
- Boot runs 2 and 3 (the test's own): `cstay` used fork (TheTaaJ has posix_spawn) and then `with init`, which is not `with`'s syntax.
- Regression boots: boot64's list of the machine shell's names lacked `init.bind` (the shell holds it now; it is never passed on), and chooser64 expected a window to outlive its session (now it is closed with it, which is the point). Both checks updated.
- Code review, round 1 (security explicit), all fixed:
  - **Log off could spin for ever and never end the session** if the display's end of the hold closed during it: that end, ready at every wait, starved every deadline. It is no longer waited on once closed, and a passed deadline is taken after any event.
  - **A session could fill init's handle table**: init's copy of the bound group leaked on two refusals (a built-in that does not exist, a stopped start without a reply channel), so a loop of bad starts would have stopped init for everybody. Closed on every refusal.
  - The session's hold record could be only owed (init's queue full) and taken as kept. It is waited for, and taken back and the session refused if it never goes.
  - A full channel to the log-in was taken by the display as the log-in gone. Only a closed end is now; and the log-in reads with the kernel's largest buffer, so nothing unreadable stays queued.
  - The fail-closed waits (a process that cannot be killed) were not in the failure table. They are now.
- Code review, round 2: the fixes above checked; two more, fixed:
  - chooser64's check of the old refusal line (a window of an ended session asking for a file) could no longer pass: the window is closed. It checks the display's "1 window closed" now, and the display's comment says so.
  - A keep no longer owed may have failed rather than gone (init's end gone). The log-in now reads the record back before it starts the session.
- Regression boot, chooser64 again: its user part had bob `exit` with his `edit` open, and checked that the edit's next choice, in ann's session, was refused - the old leak itself. bob's `edit` is now asked to close and does; the check says so, and ann's session no longer reaches for it.
- Code review, round 3: clean (no HIGH or MEDIUM). Its LOW hardening, all taken:
  - The record read back must hold exactly the session's own group (WITHIN both ways), not only its name: a full handle table in init or keeper keeps a record without its handle. A record left without its group is never taken for ended: the next user waits.
  - With no hold at all, the session is not started (it could not be recorded).
  - A group that cannot be sealed (an error, not a count) is never taken for an empty one.
  - On a machine with no user made (and its disk open), a hold that does not answer no longer holds the first boot's prompt back: no session can have been left.
  - The Hello wait reads with the kernel's largest buffer too.
- Code review, round 4: clean (no HIGH or MEDIUM). Its LOWs, taken:
  - A group that cannot be sealed was asked again at once, in a loop with a line each time. A left session's is now waited out as one with no group; the session's own is asked again a second apart, its line said once.
  - The first-boot exception asks the disk's state after the list, so an answer that it is open is a fresh one.
  - The log-in ends when the shell is ending while it waits on a left session, instead of going round its loop.
- Code review, round 5: clean. Its nits are on paths that cannot be reached (a SEAL error is static: the handle is not a group, or has no KILL, and the session's own group is the log-in's with KILL).
- After the review rounds, the coordinator: a terminal that crashed within 2 s of a log off would have brought back the other panes' kept text (rewritten every 2 s), so it was a cross-session leak, not a limitation. FORGET (above) closes it; login64 checks that the terminal forgot and wrote it down before the log-in screen asks again, at both log offs.
- The review of FORGET (security explicit) found, all fixed:
  - **HIGH: a machine on the serial terminal would have been locked out at its first log off.** Its screen is the serial driver, which dropped FORGET's channel, so the log-in asked again for ever. The serial driver now answers done (it keeps nothing for a crash).
  - **HIGH: a layout kept in the settings, or a crash's panes still coming back, made every FORGET answer "not done"**: the panes asked of a first shell that is the log-in's never come. FORGET now gives up everything still coming (it is the ended session's) instead of refusing.
  - MEDIUM: the console's layout and pane directories in the machine-wide settings (the last user's paths) were rewritten only after the answer, and a crash between kept them. They are told before the answer now.
  - MEDIUM: the boot test proved only the order. login64 now also crashes the terminal in ann's session and checks that nothing of bob's (his pane, a half line) comes back - a check of the restart's path; the order checks are what test the fix itself, since a crash within the old 2 s cannot be timed from the test.
  - LOW, taken: pane 0's line discipline is made new (its kept keys and special characters too), the keys held for the log-in dropped, the link shown and the screen reader's pending text dropped; the other panes' slots are zeroed, not only no longer counted.
- The second review of FORGET found, fixed:
  - **HIGH: a terminal that init gave up on (five crashes in 30 s - any session program can send CRASH_TERMINAL) would have kept every later log-in out**: no one would ever answer FORGET. Now init, giving up on the terminal, wipes its kept text first and closes the shell's screen at its reading end; the log-in's FORGET is then refused at once (peer closed), which means there is nothing left to forget, and it goes on.
  - MEDIUM: FORGET turned the screen reader off (its pending text was dropped by dropping the reader itself). Only the pending text is dropped now.
  - LOW: a pointer press held in a pane that FORGET closed could index past the panes; the pointer state is reset. The kept memory's mark is cleared before the slots are wiped. The zeroing of whole history rooms was taken out again (it touched up to 3 MiB of pages never written); a let-go room's mark is cleared, as before.
- The third review of FORGET: the fix above held, but only for one way of losing the terminal. Fixed: every way init gives up on it (a start that fails, a restart that fails, too many ends, a file that is wrong at boot) now goes through one `term_gone`, which wipes and lets go of the kept text (freed even where it cannot be mapped) and closes the screen; and `service stop term` is refused (a stopped terminal would have kept everyone out; restart is still allowed). login64 has a third boot for it: bob crashes the terminal until init gives up on it, logs off, and the log-in screen asks again.
- The fourth review of FORGET found, fixed:
  - MEDIUM: `service restart term` whose start failed left the terminal stopped for good without `term_gone` - the lock-out again. init now looks at the terminal on every pass of its loop: given up on, however, and not on its way back, `term_gone` runs (once).
  - MEDIUM: after `term_gone`, `service start term` would have started it with grants whose handle numbers init had closed (a later object could have had them). Refused now until the next boot. (The disk driver's give-up has the same stale grants, from before this branch; noted, not changed.)
  - MEDIUM: the third boot's six crashes had to fall within init's 30 s; on a busy host they might not. The crash is now typed once and taken back from the line's history.
  - LOW: a service started but never told its screen (INFO refused for 2 s) was left running, unwatched, with its grants. It is ended now.
- The fifth review of FORGET: clean. Its LOW taken: `term_gone` lets go of the terminal's hold (the other panes' shells and history rooms) on every way it is reached, not only at too many ends. Its other LOW, said: a `service restart term` that finds no memory for the new terminal now loses it until the next boot (the restart closure would have tried again every second); rare, and it fails toward the log-in going on, not toward a leak.
  - Said, not changed: pane 0's grid is reset, but its old bytes stay in init's memory behind the reset indices, unreadable through the format, as the other panes' rooms' do behind a cleared mark.
  - LOW, not taken: pane 0's screen is delegated to the session's shell, so a program of the session can send FORGET too, closing its own user's other panes - the same reach CRASH_TERMINAL already has on that channel. A copy carried out of the session (through the user's SSH session) could do it during the next user's session; putting FORGET on a channel only the log-in holds is for later (in Not done).

## Tests (only what ran)

- Host:
  - kernel64 library 1403 passed, among them `a_sealed_group_takes_nobody_in_nor_inside` and `a_start_racing_the_seal_lands_before_it_or_is_refused`; abi 165 passed;
  - gui library 496 passed, among them `gui::greeter`'s 13 (every key in every state, nothing typed kept, the reader never saying a password) and `the_greeter_s_messages`, `a_long_password_in_any_script_opens_the_lock`, `o_logs_off_only_with_a_session_on`;
  - users::logoff's 4;
  - servicefile 88 + 9.
- Boots (x86-64, KVM): login64-test (new), users64, gui64, boot64, power64, install64, update64, user-keys64, hibernate-user64, chooser64, crypt-root64, on the round-3 code. After the round-4 fixes (login.rs only): login64, users64, chooser64, boot64, gui64 again.
- speech64-test (the screen reader). The greeter's accessibility is covered by gui::greeter's host tests too (the reader, the keys).
- Not run: the full test64.

## Testing note

To see it by hand: `make run64`, then in the terminal `useradd ann` (the first user is an administrator) and `useradd bob`, and restart.
- The log-in screen comes up over everything: type a name, Tab or Enter, the password, Enter. A wrong one waits (a second, doubling). Alt+Shift changes the layout; the magnifier and the screen reader work on it.
- In bob's session start `counter &`, a pane (Ctrl+Shift+E) and an editor with a changed file. Ctrl+Alt+Delete then O asks first; the editor asks about its work. After it, the log says "every process of it ended" and the greeter is back. Log in as ann: `ps` shows nothing of bob's, and the clipboard is empty.
- The panel's menu has Log off once someone is logged in; `exit` in the session's first shell logs off too.
- With no users made, nothing changes: no greeter, the desktop as before.
- `service stop term` is refused now (`service restart term` is not): the log-in waits for the terminal to forget each session. Crash the terminal five times in 30 s (`display crash terminal`) and init gives up on it; a Log off then still lets the next user in.
- `make login64-test` runs all of it, with screendumps in build/login64.log.greeter.ppm and build/login64.log.off.ppm.
