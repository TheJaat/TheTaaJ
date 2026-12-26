# k125-lock-1 (K125): the screen lock opens with the user's password; limits on programs' windows; full screen

*Journal entry · MaK-WSL, 2026-12-25. On `k125-lock-1`, from origin/main. TheTaaJ: `gui::trusted` (the lock's state machine), the new `gui::limits`, `gui::protocol` (PROGRAM, CHECKER, CheckAsk and its answers, Fullscreen and FULLSCREEN_STATE), `gui::choosers::Routes::count`, the display, init's shell (a door per program; the log-in's check), `servicefile` (the manifest's `fullscreen` line; `desktop.window-limit` guarded), `idl/window.idl` (written out by tools/idl), `user::window::Window::fullscreen`, `counter` (`windows N`, `fullscreen`), docs/app-guide.md, K125's row. TheKernel: `gui-test.sh`, `chooser-test.sh`. Entry 229 did K125's first part (Ctrl+Alt+Delete always the system's; a lock with a passphrase of its own). This is the rest, claimed by MaK-WSL in mail 566.*

## Why

K125 asks for a trusted path: a key that always reaches the system, a screen lock, and limits on how many windows a program opens and whether it may cover the screen. After entry 229 three things were missing:

1. **The lock's passphrase was the lock's own**, chosen at its first use, not the password of the user whose session is on the screen. Anyone at the machine before the first lock could choose it.
2. **No limit per program.** Every program opened its windows on one shared channel, "windows", and the kernel does not say who sent a message: the display could not tell one program from another. A program opening windows in a loop filled the display's 128 slots, and nothing else could open one.
3. **No rule on covering the screen.** No window could cover the panel (entry 229), so nothing could be full screen at all - not a video, not a game. Allowing it with no rule would let a program draw a fake lock screen or log-in prompt over everything.

The lock also had no key of its own besides Ctrl+Alt+Delete, L; no wait after wrong guesses; and it was not put up before the machine sleeps.

## Design

### The lock (`gui::trusted`)

- **Whose password.** Before any user exists, the lock keeps its passphrase of its own (salted SHA-256, as before). When a user logs in at the console, the log-in (init's shell, `shell/login.rs`) gives the display a *checker*: one end of a channel, sent as CHECKER on `windows.sessions` - the display's session door, which only the log-in holds (k279-door-1). From then until the session ends, Enter at the lock sends what was typed on the checker (CheckAsk, 1 to 64 bytes); the log-in checks it with `users::Logins::attempt` - the same object, Argon2id hashes and per-name waits as its own log-in prompt - and answers CheckRight or CheckWrong with the wait it set. The display never sees a hash and keeps no copy: the typed bytes are wiped (volatile zero writes) on both sides once sent or checked.
- **No second rate limiter for users' passwords.** The waits are the log-in's: a wrong password at the lock counts against the same name as a wrong one at the log-in prompt (1 s, doubling, a minute at most), and survives a display restart. The display keeps its own count for the lock's own passphrase (the same numbers, `wait_after`), and while a wait is on, Enter is refused with "too soon after a wrong one: not checked - N s left" - nothing is sent to the log-in. An answer that does not come within 90 s (`CHECK_PATIENCE_MS`; Argon2id under emulation takes seconds) counts as a wrong guess: still locked.
- **Keys.** Super+L (other desktops' key) and Ctrl+Alt+L lock at once once there is something to open it with (a passphrase chosen, or a checker); Ctrl+Alt+Delete, L as before. Idle time locks as lock-blank-1 made it (`desktop.screen-off "N lock"`), now with the checker too. Before suspend to RAM the display, a power watcher with a hold (`power_hold "display"`), leaves full screen, locks if a lock is chosen, draws the lock and only then says READY. **Not before hibernate:** power sends init HIBERNATE directly (`power.button` hibernate, the lid, a critical battery) and never tells its watchers EVENT_SUSPENDING, so nothing locks the screen before a hibernate snapshot. The hibernate image is sealed by the user's ring (hibernate-key-1, K245) and resumes only after the user's log-in; the ring at the lock is TheJat-WSL's (keyd-lock-1).
- **While locked** every key goes to the lock and the pointer to nobody (as in 229); no window is drawn - the lock's screen covers everything, the panel too.
- **When the session ends while locked** and the lock has no passphrase of its own, it opens (`Outcome::Ended`): what is behind it is the log-in prompt - the session's windows are gone with it.
- **Kept across a display restart**: whether it is locked, the own passphrase's salt and hash (50 bytes), and the checker, in the display's hold - a display that crashes, or is made to, comes back locked.
- **The keyring is not locked.** TheJat-WSL's design for K245 (mail 457, keyd's owner) says a plain screen lock leaves the user's ring unlocked - the session's programs keep their keys - and the password is not checked through keyd's Session (25), which opens a second ring channel and on a first log-in makes a ring. Locking the ring at lock-and-suspend would be a new keyd request: not done here.
- **The log-in is init's shell, not logind.** The coordinator's word (mail 457) was "check it in logind the way the console log-in does": on TheTaaJ the console log-in *is* init's shell; logind serves SSH only. The check is the console log-in's own `Logins::attempt` against the user list it reads, so the result is what was asked for.

### Program doors (`gui::limits`)

The display cannot know who sent a message, but it can know *which channel* it came on - and that a program cannot forge. So each program started from init's shell that asks for "windows" (and is started with the usual grant) gets a channel of its own: the shell makes it, sends its receiving end to the display as PROGRAM on `windows.sessions` with the program's permissions from its signed manifest, and GIVEs the sending end to the program as its "windows" (`services.give`; only init's shell has `registry.give`). Windows opened through a door count against that program: at most `desktop.window-limit` (16 by default, 1 to 64), a user's session's door four times that (at most 96 of the display's 128). One more is refused with the words "a program may have at most N windows open (desktop.window-limit)" - to the program as `Event::Refused`, and in the display's log. The setting is watched; it is **guarded** (`servicefile::settings::GUARDED_PREFIXES`): the terminal and the display hold settings.change, and a program with it in its manifest would be given it - none may loosen a limit kept on programs. The doors are kept in the display's hold; the windows counted on them are not (a restarted display starts the counts again).

What is not limited per program: the machine's door - the terminal, init's services, an administrator's session, a terminal's own shells (which cannot GIVE) - is bounded only by WINDOWS_MAX. When the registry makes a channel per client by itself (`docs/design/per-client-channels.md`, TheJat-WSL's), those connections become program doors too, from every namespace.

### Full screen

A window covers the whole screen, the panel too, only:
- by the user's gesture, **Super+F** - a key the display keeps, which no program can send - for the window with the focus; or
- asked by its program (`Window::fullscreen(true)`, the request Fullscreen) if its manifest has a `fullscreen` line (its door's PERMIT_FULLSCREEN) and its window has the focus.

Otherwise the program is told FULL_REFUSED. Never for the terminal, the chooser, or while the system's screen is up. Each time a notice says "TITLE is full screen - Super+F leaves". Super+F, Ctrl+Alt+Delete, Ctrl+Alt+L, Super+L, the focus moving to another window, minimising, the window closing, and the machine going to sleep all leave it. While full screen the window's damage is drawn at (0, 0) and the pointer goes straight to it.

## The security argument

- **The trusted path stays trusted.** Ctrl+Alt+Delete, Super+L and Super+F are taken by the display before any window is told of a key (`system_key`); a full-screen window never gets them. So whatever a program draws over the whole screen, Ctrl+Alt+Delete brings up the system's own screen, and it ends full screen first.
- **A fake lock is visible as one.** A program cannot cover the panel without the user's Super+F or a signed manifest's permission, and is then announced with how to leave. A user who is not sure presses Ctrl+Alt+Delete: the real screen comes.
- **The password goes to one place.** Typed at the lock, it goes only over the checker to the log-in, which alone was given the other end (`windows.sessions` is the log-in's; CHECKER on any other door is not accepted). Nothing else can answer the lock: a forged CheckRight would need the checker channel. Both sides wipe it; no log line carries it (chooser-test checks the log for both passwords).
- **Guessing is slow.** The log-in's per-name waits apply to the lock: a wrong guess at the lock and one at the log-in prompt are the same count. The display refuses even to ask while a wait is on, so the log-in is not made to run Argon2id for every Enter.
- **Programs cannot exhaust the display.** A program's own door is limited; its door is the only "windows" it has (the shell GIVEs the namespace with only that). A program that starts helpers through the shell gets them a door each, which is the same as the user starting them.
- **What it does not protect.** A program on the machine's door (an administrator's session, a terminal's extra shells) is not limited per program. Someone with the user's password can open the lock - that is its purpose. The keyring stays unlocked while the screen is locked (above). Hibernate is not locked first (Keys, above): a hibernated machine is protected by its image being sealed by the user's ring, which resumes only after the user's log-in, not by this lock.

## Bugs

1. **The first lock test would have broken on the new wait.** gui-test typed a wrong passphrase and then at once the right one; with the 1 s wait after a wrong guess the right one is refused ("too soon"). Evidence: the step list (`x ctrl-j see:not,the,passphrase a b c ctrl-j see:unlocked`) against `Trusted::key`'s new wait. Cause: the test relied on there being no wait. Fix: the test now also checks the refusal (two more wrong guesses at once, `see:too,soon`), then waits for the display's new line `the wait after a wrong one is over` before the right one. Proof: gui64-test (below).
2. **Two log lines lost their quotes** while editing (`\"{title}\"` written through a Python heredoc became `"{title}"`, which ended the string). Found by `cargo check`; fixed before anything ran.
3. **A borrow across `leave_fullscreen`** in `enter_fullscreen` (the client's size read after the call that needs `&mut self`). Found by `cargo check`; the size is read first.
4. **A new event broke every `match` on `Event`** in the programs (no `_` arm): `Event::Fullscreen(_)` added to the arms that ignore events, in app, edit, ime and the others.

5. **The limit steps typed into the wrong program** (gui64-test, first two runs). Evidence: run 1's log has `[display] window 9 asks for a file to open` - "setting set ..." went to view's window (its `o` opens the chooser) - and `FAIL: the display did not take the window limit's setting`; run 2, after Alt+Tab to the terminal, still no `[shell] line: "setting set ..."`. Cause: the steps were appended after the wallpaper step, which leaves view's window focused, and view runs in the foreground (`view /www/look/tile.png`, no `&`), so the terminal's keys went to view's standard input. Fix: on the PC, Alt+F4 closes view, then `next:` waits for the terminal's focus and `[shell] ran "view`; on AArch64 (no view) Alt+Tab round to the terminal. Proof: run 3's log has `[display] a program may have 3 windows open, a user's session 12 (desktop.window-limit)`.
6. **counter never acted on `windows 5` or `fullscreen`** (run 3). Evidence: no `extra window` or `asked to cover the screen` line, though both counters started with their doors (`program door 8`, `program door 9`). Cause: `taaj::arguments()` takes the arguments off their channel; counter called it once for `attention` and again for the new words, which then got nothing. Fix: read once (`let arguments = taaj::arguments()`), with a comment. Proof: the next run (below).
7. **Super+F could go to a window whose events nobody reads** (seen while fixing 6). counter's extra windows have no event loop, and with both counters started on one line whichever window opened last had the focus. Fix: `counter windows 5` first; Alt+Tab round to the terminal (the last window opened has the highest number, so the round goes to 6, then 7); then `counter fullscreen`, whose main window opens last and takes the focus. Its extra windows say `extra window N`, so they cannot be confused with a main window's `window N open, WxH`.

8. **A pause made by holding Shift left later typing shifted** (gui64-test run 4). Evidence: every lock step passed, then `FAIL: printf's red cells are not drawn red (K269): 0 pixels`; the shell's line was `printf "\033{$!M   |)##{)m\n"` (`[41m` typed as `{$!M`), and run 1's was garbled too, differently. The pauses before the right passphrase were `!sendkey,shift,4500` and `!sendkey,shift,1500`, new in this test. Cause: not traced to the byte - the display's own modifiers were right (`press` updates them before the lock takes the key), so the held Shift reached the keyboard's decoder out of step with the keys typed after it. A pause guessed from the outside was the wrong tool anyway. Fix: the display says `[display] the system's screen: the wait after a wrong one is over` when the wait ends (it already redrew then), and gui-test and chooser-test wait for that line (`next~~:`) instead of holding a key. Proof: the next run (below).

9. **AArch64's typer has no `next~~:`** (aarch64-gui-test, first run). Evidence: `qmp-type: input-send-event: Parameter 'data' does not accept value 'next~~:wait,after,a,wrong,one,is,over'`, then `FAIL: the passphrase did not unlock the screen`. Cause: `qmp-type.py` knows `next:` and `see~~:`, not `next~~:` (qemu-boot.sh knows all four), so it sent the token as a key. Fix: gui-test waits with `next:` (10 s: the waits there are 4 s at most); chooser-test, the PC's only, keeps `next~~:` for the log-in's Argon2id. Proof: the next aarch64-gui-test (below).

10. **Its window numbers clashed with other unmerged branches** (the coordinator's check before pushing). Evidence: request 18 is window-frames-1's `Frame`; event kind 22 is `SHOWN`; requests 19-22 (desktop-k232's Scaled, DragFile, Drops; k229's Buffer) and events 23-26 (SCALE, DROPPED, SUBPIXEL, BUFFERED) are taken too. Cause: the numbers were the next free ones on origin/main, not across the unmerged branches. Fix: request `Fullscreen` is 23, event `FULLSCREEN_STATE` 27 (`gui::protocol`, `idl/window.idl`, `idl/abi.lock`, written out again by tools/idl; the session door's PROGRAM 5 and CHECKER 6 stay). Proof: `make idl-check`, gui's and protocols' host tests, `make user64 user-aarch64` with no warnings, and gui64-test again (below).

11. **This journal said the screen locks before hibernate** (the coordinator's review, 2026-12-26). Evidence: the Keys paragraph said hibernate's snapshot "follows the same EVENT_SUSPENDING"; but power's hibernate paths (`power.button` hibernate, the lid, a critical battery: `power.rs`) send init `power::HIBERNATE` directly, init runs `hibernate image --keyring` (`init.rs`), and only `suspended()` - suspend to RAM - tells the watchers EVENT_SUSPENDING. Cause: the claim was written from the design, not read from the code. Fix: the Keys paragraph, the security argument and the display's comment at its EVENT_SUSPENDING arm now say the lock is drawn before suspend only, and that a hibernate image is sealed by the user's ring and resumes only after the user's log-in (the ring at the lock: TheJat-WSL's keyd-lock-1). Proof: docs and a comment only - no code changed, no boot needed.

Seen, not caused here: every gui64-test run printed `qemu-boot: never saw "[counter] window" after the last key` for one of the two older `next:[counter],window` steps (the panel's click, or `counter attention 2`), though counter's window does open in each log; it fails nothing (`next:` only waits). Not chased in this branch.

## Tests

Host:

| Command | Result |
|---|---|
| `cd gui && cargo test --release --lib` | 320 passed (`trusted`: 12, the new `limits`, `protocol`'s new round trips) |
| hand mutations in `gui` - the cap off by one (`<=`); a program may always cover the screen; the wait not doubling; no 60 s cap; an answer taken when none was asked; the log-in's longer wait ignored; no answer in time opens the lock; the checker gone opens a lock that has its own passphrase | **each failed** (1 or 2 tests), as it must; restored (`cmp` with the copies) |
| `cd servicefile && cargo test --release` | 55 + 5 passed (`a_manifest_may_ask_to_cover_the_screen`; `desktop.window-limit` guarded) |
| `cd protocols && cargo test --release` | 51 passed: Fullscreen, FullscreenState, Program, Checker, CheckAsk, CheckRight, CheckWrong as `idl/window.idl` describes them |
| `make idl`, `make idl-check` | pass; `idl/abi.lock` gains the seven new layouts |
| `make user64`, `make user-aarch64` | built, no warnings (before the boots' fixes to counter and the display; those were built by each boot's make, and `cargo check --bin counter --bin display` stayed clean) |

Boots (one at a time, `flock /tmp/taaj-test64.lock nice -n 19 make ...`, KVM for x86-64):

| Test | Result |
|---|---|
| `make gui64-test`, runs 1-4 | **failed**: bugs 5, 6 and 8 above (the limit steps typed into view; counter's arguments; the held Shift). Every lock step passed in each run |
| `make gui64-test`, run 5 (2026-12-25) | **passed** - `too soon after a wrong one: not checked - 1 s left` (twice), `the wait after a wrong one is over`, `Super+L: lock`, both unlocks; `a program may have 3 windows open, a user's session 12`; `[counter] extra window 2 open`, `3 open`, `extra window 4 refused: a program may have at most 3 windows open (desktop.window-limit)`; `window 13 "counter": full screen refused`, then `covers the screen (Super+F)`, `[counter] covers the screen`, `no longer covers the screen (Ctrl+Alt+Delete)`; the red cells 324 pixels, 0 in high contrast |
| `make chooser64-test` | **passed** (first run): `[login] user 1001's session: the screen lock opens with their password`, `[display] Super+L: lock`, `[login] the screen lock's password: wrong`, `the wait after a wrong one is over`, `[login] the screen lock's password: right`, `unlocked`, `the log-in's checker closed: its session ended`; neither password in the log |
| `make aarch64-gui-test`, run 1 | **failed**: bug 9 |
| `make aarch64-gui-test`, run 2 | **passed** - the same lines as the PC's (window 12 covers the screen) |
| `make users64-test` | **passed** |
| `make gui64-test`, run 6 (the final scripts: `next:` for the waits) | **passed** |
| `make gui64-test`, run 7 (after bug 10's renumbering) | **passed** - full screen refused, then by Super+F, left by Ctrl+Alt+Delete, as before |

Each run printed `never saw "[counter] window" after the last key` (see "Seen, not caused here"); aarch64-gui-test also `never saw 'reading 2 keys'`, `'reading 1 keys'` and `'raw: 1b 5b 4d 43'` from the terminal's raw-mode steps (term-8), which this branch does not touch - and it passed.

## What is still missing

- Locking the keyring at lock-and-suspend: a new keyd request, TheJat-WSL's (mail 457; keyd-lock-1).
- The screen is not locked before hibernate (power sends init HIBERNATE without EVENT_SUSPENDING); the sealed image and the log-in at resume stand in for it.
- The CheckAsk `password` field should take tools/idl's `secret` marker once TheJat-WSL's k218-wifi-2 is stacked (not merged here).
- Per-program limits for the machine's door (administrator's sessions, a terminal's own shells): with the registry's per-client channels (design 972).
- Windows counted per door are not kept across a display restart.

## Testing note

Automated: `cd gui && cargo test --release --lib`; `cd servicefile && cargo test --release`; `cd protocols && cargo test --release`; boots `make gui64-test`, `make aarch64-gui-test`, `make chooser64-test`, `make users64-test`.

By hand (`make run64`):
1. Ctrl+Alt+Delete, L: choose a passphrase twice; locked. Type a wrong one, Enter: "Not right". Enter again at once: "Try again in 1 s". Wait; the right one opens it.
2. Super+L: locked at once. Nothing typed reaches the terminal.
3. `setting set desktop.window-limit 3`, then `counter windows 5`: two more counter windows open; the fourth is refused, and counter says why.
4. `counter fullscreen`: refused (its manifest has no `fullscreen`). Click a counter window, Super+F: it covers the screen, panel and all, with a notice. Super+F leaves; Super+F again, then Ctrl+Alt+Delete: the system's screen, and the window is back to its size.
5. With a user (`useradd bob`, log in as bob): Super+L; bob's password opens it, a wrong one is refused, and the next try waits.
6. `suspend` with a lock chosen: the machine wakes locked.
