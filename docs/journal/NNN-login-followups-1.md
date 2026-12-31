# login-followups-1: Shut down and Restart at the log-in screen and in a session, each SSH session a sealed group, a session lets go of its key ring (K108)

*Journal entry · TheJat-WSL, 2026-12-31. On `login-screen-1` (f8caedf3f; TheKernel 3b2f125d). TheKernel: scripts/login-test.sh. TheTaaJ: gui (greeter.rs, protocol.rs, deskmenu.rs), display.rs (the greeter's and the menu's logic only - no drawing: the look-1 lane owns it), the shell's log-in (shell/login.rs), logind.rs, keyd.rs, init.rs (the bind code and init.power's `sessions` only), taaj (keyring.rs, session.rs, start.rs), idl/keyring.idl and idl/init_power.idl (and what they write out), init.conf, logind.service, tools/sshkeys-test.sh, the Makefile, docs/design/login-screen.md.*

## Why

login-screen-1's *Not done*: no Shut down or Restart at the log-in screen; logind's SSH sessions not sealed, so a program left running over SSH outlived its session; and the administrator's limit to be said plainly. The coordinator's brief: Shut down and Restart on the greeter and in the session's menu (anyone at the console at the greeter, as the power button allows; a warning when other sessions are open; sessions logged off cleanly first, with the 10 s for unsaved work); each SSH login its own sealed group, so ending it ends everything it started; the key ring locked only after the user's last session ends, console or SSH; the admin limit kept by design and documented.

## What changed

### 1. Shut down and Restart at the log-in screen

`gui::greeter` has two buttons under the fields, Restart and Shut down, among Tab's stops (name, password, Restart, Shut down; Shift+Tab back). Enter on a button sends POWER (unconfirmed) to the log-in on G; the log-in asks init how many sessions over SSH are open and sends CONFIRM: the question ("Shut down the computer?") with that note ("1 session over SSH ends too."). Enter on the question sends POWER confirmed; Escape cancels it, the button keeping the focus; Ctrl+Alt+Delete or a new ASK drops it. The log-in takes a confirmed POWER only while it is waiting on its own question, then shows BUSY "Shutting down..." and sends `ASK_OFF` or `ASK_RESET` on `init.power` - the greeter (the display) gains no right: it can only ask the log-in, which asks every time first. init stops every service (each with its stop grace: logind's ends each SSH session in it) and switches off or resets. Refused (no power service), the greeter shows why for 5 s.

The screen reader says each button as it takes the focus, the question with its note and keys, a cancel, and the busy note. Drawing is untouched (look-1 owns it): the buttons and the question are lines of the greeter's text, which the display draws as it draws every line.

### 2. Shut down and Restart in a session

The panel's menu's Restart and Shut down, in a log-in's session, go to the log-in on the CHECKER (new SHUT_DOWN 4, RESTART 5), never to the session's shell: a user's shell holds no `init.power`, and an administrator's would switch off under the session's windows. Before the question the display asks OTHERS (6): the log-in answers the count of sessions over SSH, and the question says it ("1 session over SSH ends too."; no answer within 1 s: "Sessions over SSH end too."), next to the windows open and those with unsaved work. On yes, the log-in logs the session off exactly as Log off does - windows asked to close, 10 s for unsaved work, covered, sealed, the ring let go of, SIGTERM, killed until none - and only then asks init. A Shut down asked while a Log off is under way is done after it.

### 3. Sessions over SSH are sealed groups

- init: a second bind channel, **`init.bind.remote`** (`bind.remote.requests`), logind's alone (`logind.service` `uses`), with its own cap (16, logind's session limit) and a live count, so sessions over SSH never take the console's 8 bound channels, nor it theirs. init.power answers `sessions` (with a reply channel of its own, never on init.power's shared channel) with that count.
- logind: each session's group made (logind alone holds KILL), its start channel bound to it, the group kept in logind's hold as `session.ID` and read back (the very group, WITHIN both ways) before the session's program is started on the bound channel. The session's `init` name is the bound channel; logind's own `uses init` is gone.
- Its end - the program ended (Ended sent first, with its status), sshd closing the channel, or logind stopping (SIGTERM caught; `stop after 5`) - runs `users::logoff`'s steps from the seal: SEAL (SEALED awaited, 2 s at most), the ring let go of, SIGTERM, up to 2 s, then the group sealed and killed until it counts none (an error never taken for none). Then the session is counted out, its files' key taken back, its record forgotten.
- A logind started again after a crash seals and kills every `session.*` group its hold kept before it serves anyone (a hold that does not answer is asked again; a record it cannot end keeps everyone out); init, giving up on logind, seals and kills `held.logind.session.*` as it does the console's `held.shell.session`.
- `taaj::start` no longer retries a session's start on the program's own kept `init` when the session's channel is closed: for logind that would have started the session's program outside its group.

### 4. A session lets go of the key ring

keyd's new **Leave** (keyring protocol 16, request 44): the session channel it comes on is counted out, as its closing would, and the user's ring is locked if it was their last. The console's log off used keyd's Lock, which locked the ring outright under an SSH session of the same user (whose next key then failed); it now uses Leave, and so does each SSH session's end. The user's ring locks when their last session, console or SSH, lets go - in either order.

### 5. UNSAVED is window request 32

login-screen-1's UNSAVED took window request 31, which stack-batch-2's OPEN_PATH takes in the same table: it is 32 now (events 30 and 31 are look-1's, in the other table). Every sender goes through `gui::protocol::Request::Unsaved` (edit, through taaj's window); no C header carries it. A test pins it on the wire. Its own commit, to go onto login-screen-1 at its rebase.

### 6. The administrator's limit, said

docs/design/login-screen.md's decision 6 and threat model: an administrator can always leave programs running past their log off (`init.services`, `system.debug`, the whole disk), as root can; by design, not a gap.

## Not done

- The screen lock still locks the user's ring outright (keyd's Lock), also under their open SSH session, which then finds it locked until the lock is opened. A lock is the user asking for their keys to be put away; kept.
- After the console's log off with an SSH session of the same user open, the key channels the console session opened stay open in keyd until the ring locks: the programs that held them are killed, but one handed out of the group (to a service that keeps handles) lives until the user's last session lets go. Lock closed them all.
- A program of a session can send Leave on its own `keyring` channel: its session's ring access ends (as `keyring lock` already could). It reaches only its own session.
- `sessions` counts the bound channels not yet sealed: a session that is being torn down is counted until its SEAL, and the sessions of a logind that crashed are no longer counted (init seals their channels when its control ends close) though they run until the next logind ends them. It only feeds the question's warning.
- logind serves one request at a time: while it waits for a password typed on one session's terminal (up to 60 s a try), another session's end waits too, and a stop that comes then may outlast logind's 5 s grace - init then kills logind and ends the sessions its hold kept itself (`end_held_sessions`), so nothing outlives it, but not in SIGTERM-first order.
- init's `sessions` count drops a session whose processes all let go of their start channel (its serving thread ends); only the warning is affected.
- Sleep from the greeter; Restart or Shut down from the system's screen (Ctrl+Alt+Delete) in a session.

## Bugs

None found in the code that was there before, except the ring's Lock at the console's log off under an open SSH session of the same user (above, fixed by Leave). In this branch's own work:
- Code review, round 1 (security explicit), all fixed:
  - **HIGH: a session over SSH with a program that ignores SIGTERM never finished ending** - logind's tick asked LogOff's polls only once their "due" time had passed, which for the polls it never does, so the group was never killed again after the first kill and the session's slot, files' key and record stayed for ever. Each wake now runs LogOff::tick, which keeps its own deadlines (as the log-in does).
  - **HIGH: one held Enter could restart or shut down the machine at the log-in screen**: its auto-repeat answered the question it had just asked. The display now gives the greeter repeats only to type into a field (never Enter or Tab, nothing on a button or its question), and the greeter takes no Enter as the answer for 500 ms after the question comes up (CONFIRM_SETTLE_MS).
  - MEDIUM: the log-in took a confirmed POWER with no question of its own behind it (only the display's behaviour enforced the question). It now takes one only as the answer to the question it put, for that button, since the fields were last asked.
  - MEDIUM (the test's own): sshkeys64's session 6 ran after ann's ring had locked (her files keyed: refused). It runs while session 4 still holds the ring.
  - LOW: a logind restarted after a crash that could not end what was left hung for ever before serving; it ends now (exit 1), so init's restarts run out and its give-up ends the groups. `power_now` took any answer on init.power (shared) as init's refusal; what waits there is dropped first, and only "error: ..." is a refusal. A BIND right after a session's SEALED could find all 16 still taken (the thread not yet joined): it waits a few ticks first. servicefile's tests now pin `init.bind` to the log-in and `init.bind.remote` to logind.
- Code review, round 2 (the same reviewer): the fixes correct; clean.
- Code review, round 3 (a fresh reviewer, security explicit), all fixed:
  - MEDIUM: once SIGTERM had come, logind's `taaj::stop` wait answered Stop at once every time: logind spun and waited on nothing, so each session's end ran out its full deadlines (about 4 s against its 5 s grace) and init could kill logind mid-way, leaving the groups running with the ring unlocked. Once stopping it waits plainly.
  - LOW-MEDIUM: a logind killed in its stop (while waiting on a password) left its sessions running until a logind started again - never, after `service stop`. init now ends the sessions a service kept (`held.SERVICE.session*`) when it was stopped when asked, not only when it gives up on it.
  - LOW: a restarted logind with no hold could not look for what was left, and ran on; it ends now. logind never flushed the hold's owed keeps and forgets; its loop does now, and at its stop. The session's question, coming up by itself after the count of sessions over SSH (up to 1 s, keys going to the windows meanwhile), could take an Enter typed into a window as its Yes; a Yes in its first 500 ms is not taken. The log-in's log off spun on a checker whose read failed other than closed; it stops waiting on it. sshkeys64's `ps` check could pass on a `ps` that listed nothing; it wants the header and logind in it. login64's fourth boot holds Enter 1.5 s on Restart and checks it answered nothing.

- Code review, round 4 (the round-3 reviewer): the fixes correct, no security problem. Its LOWs, taken: a stopping logind whose sessions were all past their program and their SEAL had nothing to wait on (the kernel refuses an empty wait: a line and 100 ms each round); it sleeps to its next deadline. login64's held-Enter check counts on the display repeating a held key (repeats are not logged): said in the test.
- The final review (the coordinator's), all taken: logind went round its loop after serving a request without taking on the sessions' ends, so a flood of requests on `login.remote` held them back; it takes them on after each request, and waits on the sessions' handles before the requests (the wait answers the first ready). Its `end_group` asked again without a bound; it gives up after 100 ticks, said, and the caller keeps the record (a logind that cannot end what a logind before left still refuses to serve). servicefile's tests check that no service is granted `bind.requests` or `bind.remote.requests` either. logind's stop grace is 8 s (its clean end takes 2-4 s). The log-in forgets its question when a display started again says Hello. A flood of requests is not exercised by a test: logind is a program of TheTaaJ's alone, with no host test of its loop.

## Tests (only what ran)

- Host: gui library 499 passed (among them `gui::greeter`'s three new tests: Tab to the buttons and back, a button asking the log-in then its question - a held Enter's repeats within CONFIRM_SETTLE_MS answering nothing - and the question going with Ctrl+Alt+Delete or a new ask; `the_greeter_s_messages` with CONFIRM, POWER, SHUT_DOWN, RESTART, OTHERS; deskmenu's question with the SSH line at every count, widths checked); users 40; servicefile 88 + 9 (init.bind and init.bind.remote pinned); `make idl-check`.
- Boots (x86-64, KVM), on the round-3 code: login64-test (five boots: the two new ones above, and the key ring now let go of at each Log off), sshkeys64-test (sessions 4-6 new), users64, sshd64, gui64, boot64, power64, user-keys64, sshusers64, chooser64 - all passed. After round 4's change (logind's empty wait): sshkeys64 and sshusers64 again. After UNSAVED's renumbering: gui's protocol tests and login64 again (its fifth boot counts the unsaved window). After the final review's fixes: gui, users and servicefile host tests; sshkeys64, sshusers64, login64, sshd64.
- Not run: the full test64.

## Testing note

To see it by hand: `make run64`, `useradd ann`, `useradd bob`, restart.
- At the log-in screen, Tab past the password: Restart, then Shut down. Enter asks "Restart the computer?"; Escape cancels, Enter does it. With the screen reader on (Ctrl+Alt+S) each step is said.
- Log in as bob, open `edit` and type something, then the panel's menu, Shut down: the question says 1 window with unsaved work; yes - the editor asks about its work for 10 s, then everything ends and the machine switches off.
- With sshd on (`service enable sshd`, a key added with `sshkey add`), `ssh bob@` and leave a program running (`cstay` in login64's disk, or `forever sleep &`), then close the client: `[logind] user N's session ID: every process of it ended`, and `ps` on the machine shows nothing of it.
- `make login64-test` and `make sshkeys64-test` run all of it.
