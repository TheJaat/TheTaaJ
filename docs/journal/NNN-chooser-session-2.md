# One file chooser per session: the design, and the display's routing host-tested (chooser-session-2)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-19. On `mak-1222` (45eba882d). K279's last open part, from chooser-session-1's "Not done here" (entry 862). A security change. Step 1 was the design, and the part that decides (the routing, `gui::choosers`), host-tested and mutation-checked. **Step 2** (below, "Step 2") made the wire change TheJat-WSL agreed to in mail 321 (`SESSION`, in `gui::protocol` and `idl/window.idl`), the display's side of it (a session's door, hold and chooser waited on; the routing used; a session's end; kept across a restart), and the chooser's session mode, boot-tested in `chooser64-test` with a program playing the log-in. **The log-in's side is not in:** starting a chooser for a session through init needs one line in init's `RUNNABLE` (TheJat-WSL's file), which the design wrongly said was not needed (Bug 2).*

## Why

chooser-session-1 kept the one machine-wide chooser to the view of the person at the keyboard. Its "Not done here" said:

> **Two sessions at once** (a log-in on two terminals) share the one chooser. The file says the last one to start. That fails safe while a user's session is the latest, and over-grants in one case: an administrator logs in after a user, and the user's still-open programs choose through the whole disk. A chooser per session (started by the log-in, holding the session's `files`) would end that; it needs the display to route choices by session. Written up as a follow-up for the desktop lane.

The cause is that "whose session" was a fact about the machine (one file, `/var/session`, the latest log-in), not about the window that asked. Any rule of that shape - the latest session, the first one, the one at the keyboard - is wrong for some window as soon as two sessions are open. The fix has to tie each request to the session of the window that made it, with something that window's program cannot forge.

## The design

**Which process holds what:**

| Process | Holds | Does not hold |
|---|---|---|
| The log-in (`shell/login.rs`, the machine's first shell) | For each user's session: the session's door's sending end (handed to the session as its `windows`), the chooser's requests' receiving end (handed to the chooser it starts), one end of the session's *hold* | - |
| The display | The machine's door (the registry's `windows`) and each session's door (receiving ends); the machine chooser's requests (startup handle 11) and each session chooser's (sending ends); the other end of each session's hold; for each window, the door it came through (`gui::choosers::Routes`) | Any view of the disk |
| A session's chooser (a `chooser` process the log-in starts through init for that session) | Its requests' receiving end (its standard input); the session's own `files` - the user's view, exactly what their shell has (`open::VIEW` on their home) - and nothing else (its manifest: `uses files`) | The whole disk, another session's view, `/var/session` |
| The machine's chooser (`chooser.service`, as today) | The whole disk | - |
| A user's programs | Their session's door's sending end, as `windows` (the registry's Give, in place of the machine's `windows`) | The machine's door, any other session's door, any chooser's requests |

**Which handle proves which session a window belongs to: the door its OPEN came through.** The display waits on each door itself, so it knows which channel a message came on; nothing the program sends says or changes it. A window opened through session A's door is A's for its whole life. A user's program has no other door: its session's `windows` is its own door, and it cannot reach the machine's (USER_NAMES gives `windows` from the session's Give, not the registry's). A window opened through the machine's door - init's programs, an administrator's session, which has every name - is the machine's, and its choices go to the machine's chooser with the whole disk, as an administrator's shell has.

**A session is registered by the log-in, through the machine's door only.** One message (`SESSION`, proposed below) with the three handles: the session's door (receiving end), its chooser's requests (sending end), its hold. Sent on a session's door it is refused: a user cannot register a session of their own, or nest one. The display answers on the hold (registered, or why not); with no "registered", the log-in does not start the user's session - failing closed, as chooser-session-1's `mark_session` does.

**When a session ends while its chooser is open:** the log-in closes its end of the hold when the session's shell ends (and the kernel closes it if the log-in crashes). The display sees the hold closed and ends the session in `Routes::end`:
- every choice of its windows not yet answered is answered `Cancelled` to the window, and its channel is told `ABANDONED` and closed - the chooser gives up, a `NAME.saving` is removed, and nothing is handed out;
- an answer the chooser had already sent but the display had not yet read is dropped, its file closed (`Routes::deliver` is false once the session ended);
- the session's door, chooser channel and hold are closed: the chooser sees its requests closed and exits;
- its windows may stay open (a program that outlives its session), but a choice from them is refused (`Refusal::Ended`) - never sent to the machine's chooser.

**A window whose session is not known is refused.** A display started again brings windows back from the hold (K204). A window brought back without a door kept with it is refused (`Refusal::Unknown`), never given the machine's chooser. The display's hold is to keep each window's door, and each session's three handles, so that choices keep working across a restart. That is the display's own hold format, MaK-WSL's.

**Two choosers never share state.** Each session has its own chooser process. Its starting folder, the last folder used and its waiting saves are in that process only. `Routes::register` refuses a door, chooser or hold handle that is already another session's or the machine's. Ending one session touches no other session's choices. Session numbers are never used again, so the windows of an ended session never become a later session's.

**Administrators.** An administrator's session keeps the machine's door and the machine's chooser, because it has every name and the whole disk already. Once user sessions have their own choosers, the machine's chooser no longer needs `/var/session`: only machine and administrator windows reach it. The second step stops it reading the file. Until then, the file keeps its present fail-safe meaning. Before that step, an administrator logged in after a user would still be kept to the user's view in the machine's chooser: that fails safe, it never over-grants.

**Budgets.** `SESSIONS_MAX` is 4: each session adds two waits (its door and its hold) to the display's list, so the list is 15 + 128 + 4 + 8 = 155, within `WAIT_HANDLES_MAX` (256). A user's Give hands six names (`files`, `files.look`, `tmp`, `tmp.look`, `keyring`, `windows`); the registry's `GIVEN_MAX` is 7. The chooser's own Give hands one (`files`).

## The wire change (proposed in step 1, agreed in mail 321, made in step 2)

On the display's windows door (`gui::protocol`, the registry's `windows`), one new message beside OPEN (1) and NOTIFY (2):

- **`SESSION` (3)**: one byte, exactly three handles, in this order: the session's door (a channel's receiving end), the session chooser's requests (a channel's sending end), the session's hold (one end of a channel; the log-in keeps the other).
  - Taken only on the machine's door. On a session's door, or with other handles, all three handles are closed and nothing is registered.
  - Answered on the hold: `[1, id: u32 LE]` registered, or `[2, why: u8]` refused (1 came through a session's door, 2 `SESSIONS_MAX` reached, 3 a handle shared).
  - The display waits on the door as on the machine's door: OPEN and NOTIFY on it are a program's, tagged with the session.
- No change to window requests or events, to `Forward`, `Chosen`, or to display message 27. The chooser's protocol is unchanged: a session's chooser gets the same `Forward` messages on its own channel.

Step 1 said no file of TheJat-WSL's changes for this. The registry's Give already hands any sending end under any name, which is how the session's `windows` and the chooser's `files` are given (`registry/src/table.rs`, `give`). **That was wrong in one place (Bug 2):** init's ordinary start, asked by a shell, starts a built-in program only if it is in init's `RUNNABLE` (`hello`, `peek`, `term`, `shell`), and `chooser` is built in (the kernel's `programs.rs`), not a file on the disk. No registry, keyd, file service or service file change is needed (`chooser.service` stays for the machine's chooser). `SESSION` is written in `idl/window.idl` too, as agreed (step 2). No `user/manifests/chooser.manifest`: a manifest is read only for a program started from a file on the disk (`Shell::signed_manifest`); the session's chooser is built in and started with the names the log-in made for it (the registry's Give, `Grant::Given`), so its names are exactly that Give - `files`, nothing else.

## What changed

- **`gui/src/choosers.rs` (new), `gui::choosers::Routes<H>`:** the routing, generic over the handle type so it is host-tested.
  - `register(came_through, door, chooser, hold)` refuses a registration through a session's door, past `SESSIONS_MAX`, or with any handle already used.
  - `door_of` and `hold_of` tell the display which session a waited-on handle is.
  - `opened(window, door)` and `closed(window)`; `door(window)` is what the display's hold keeps.
  - `route(window)` and `begin(window)` give the chooser of the window's own door, or a refusal (`Ended`, `Unknown`, `NoChooser`).
  - `deliver(window)` hands out a chooser's answer only while the choice is pending and the window's session is live.
  - `end(session)` returns the session's handles to close and the windows whose choices to answer `Cancelled`.
- **`gui/src/lib.rs`:** `pub mod choosers`. The toolkit's stable interface is not touched (`gui::choosers` is not in `gui/toolkit.lock`'s files).
- Nothing in `user/` used it in step 1: the display's use of it needed `SESSION`.

### Step 2 (after mail 321)

- **`gui::protocol`:** `SESSION` (3), `is_session` (the one byte, nothing after it), `SessionAnswer` (`[1, id u32 LE]` registered, `[2, why]` refused) and the three reasons (`SESSION_FROM_SESSION` 1, `SESSION_FULL` 2, `SESSION_SHARED` 3), with words for a person (`SessionAnswer::why`). Host test `a_session_and_its_answers`.
- **`idl/window.idl`:** `Session` (kind, three channels), `SessionRegistered`, `SessionRefused`, as agreed; `make idl` wrote `protocols/src/window.rs`, `protocols/include/taaj/window.h`, `docs/protocols/window.md`, and three lines added to `idl/abi.lock` (nothing released changed).
- **`gui::choosers::Routes`:**
  - `restore(id, ...)`, a session back from the display's hold under its own number, so the windows kept with that number are its windows again; never a number in use or ended.
  - `chooser_of`, `has_chooser`, `chooser_ended(session)`: a session's chooser that ends while the session lives makes its windows' choices `Refused(ChooserGone)` from then on, and its pending ones are returned, to be answered Cancelled (review point 3).
  - `NotRegistered::why`, the byte the hold is answered with.
  - Three host tests: point 3's, a restarted display's, the fifth session's.
- **The display (`user/src/bin/display.rs`):**
  - **SESSION on the machine's door** (`register_session`): `Routes::register`. Answered on the hold. A registered session is kept in the display's hold (`chooser-session.N`: door, chooser, hold) for a display started again. On a session's door SESSION is refused (`[2, 1]`), the three handles closed.
  - **Each session's door, hold and chooser channel waited on** (`SESSION_WAITS` = 3 x `SESSIONS_MAX` = 12; the wait list is 15 + 128 + 4 + 12 = 159 of 256, asserted).
    - OPEN and NOTIFY on a session's door are as on the machine's, the window tagged with the session (`open`'s new `door`).
    - A door every program let go of is no longer waited on; the session lives until its hold closes.
    - The hold closed ends the session (`end_session`). The chooser's channel closed (the chooser crashed or exited) ends its choices (`session_chooser`).
  - **`choose`** asks `Routes::begin`: the machine's chooser for a machine window, the session's own for a session's window, or a refusal - "its session ended", "its session's file chooser ended", "whose session it is not known", "there is no file chooser". Never the machine's for a session's window. The log says which: `passed to the file chooser of session N`.
  - **`choice_message`** hands an answer out only if `Routes::deliver` says so. A late answer of an ended session (or a chooser taken for gone) is dropped and its file closed. A session's chooser that ends before answering gives the window Cancelled (the machine's, Failed, as before).
  - **`close`** forgets the window's route and its kept door. The chooser's own window (opened on a choice's channel, through no door) gets no route.
  - **A session's end** (`end_session`, `end_choices`): every choice of its windows ends. One not yet answered is answered Cancelled to the window. Each choice's channel is told ABANDONED and closed: the chooser removes a waiting `NAME.saving`. The chooser's window for it is closed. The session's door, chooser channel and hold are closed: its chooser sees its requests end and exits. It is forgotten in the display's hold. Its windows stay open; their later choices are refused.
  - **Kept across a restart (K204):**
    - Each window's door is kept beside it (`door.N`: `[0]` the machine's, `[1, session]` a session's).
    - A display started again takes the sessions back first (`restore_sessions`), then the windows with their doors.
    - A window whose door was not kept, or whose session did not come back, is not known: its choices are refused, never given the machine's chooser (fail closed). The log says so for each one.
    - Its hold is kept with the session, so a log-in that ended its session while no display ran is seen at once: the hold taken back is closed, and the session ends.
- **The chooser (`user/src/bin/chooser.rs`):**
  - A session mode: started with standard input and names (`taaj::stdin`, `taaj::services`), its requests are its standard input and its only files its names' `files`, from their top (a user's view's top is their home). It never reads `/var/session`. It logs `ready (for a session, through its files only)`; the machine's chooser logs `ready (for the machine)`.
  - Its requests closed (the display let go of it at its session's end), every save still waiting for its Done is given up, `NAME.saving` removed, and it exits. Before, the machine's chooser just returned, leaving them.
  - Until log-ins register sessions, the machine's chooser keeps chooser-session-1's `/var/session` rule. Dropping it before the log-in starts a chooser per session would widen user sessions to the whole disk.
- **`choosecheck session`** (the chooser's boot test's program) plays the log-in: it registers sessions on the machine's door with a chooser channel it reads itself, and checks the display's whole side (below).

## Bugs

1. **An administrator's later log-in widened a user's open chooser to the whole disk** (chooser-session-1's "Not done here").
   - **Evidence:** the machine's chooser reads `/var/session` at each choice (`user/src/bin/chooser.rs`, `whose`), and the log-in writes it at every session's start (`mark_session`). User bob logs in on one terminal and opens `edit`; administrator ann logs in on another: the file now says `admin home/ann`. Bob's `edit` presses Ctrl+O, and the chooser serves it with the whole disk (`Whose::Session` with `admin`, so no view). Shown here by reading the code, and by the host model below: routing by "the latest session" gives bob's window the administrator's chooser.
   - **Cause:** the session a choice is served for was taken from the machine (the latest log-in), not from the window that asked. The display could not tell windows apart by session: every program's OPEN comes through the one `windows` door.
   - **Fix (designed here; the routing built):** a door per session, and a chooser per session holding only that session's view. The display routes a window's choice by the door the window was opened through (`Routes::route`), so a later log-in of any kind changes nothing for an open window. The rest of the fix is the wiring: step 2, after `SESSION` is announced.
   - **Proof (host):** `a_later_administrators_log_in_does_not_widen_a_users_open_chooser`. A user's session registered and a window opened through its door. Then an administrator's window through the machine's door, and an administrator's session registered too. The user's window still routes to the user's chooser, before, during and after the administrator's session. **The control:** with `route` changed to the chooser-session-1 rule (the latest session's chooser for any session's window), this test fails at "the user's window must keep the user's chooser", with three of the other five tests (below).

2. **Step 1's design said init's ordinary start could start a session's chooser. It cannot.**
   - **Evidence:** `user/src/bin/init.rs`, `RUNNABLE` (`hello`, `peek`, `term`, `shell`): a shell's request for a built-in program not in it is answered `error: no such program, on the disk or built in` (`run`, the `BUILT_IN` check). `chooser` is built in (`kernel/kernel64/src/programs.rs`), not on the disk. The log-in's `start("chooser", ..)` would be refused, and every user's log-in refused with it (fail closed - but no user could log in on a machine with a display).
   - **Cause:** step 1 read the registry's Give and the shell's `start`, not init's check of what a shell may run.
   - **Fix (not made here):** `"chooser"` added to init's `RUNNABLE` - one line, TheJat-WSL's file, so not changed here. It grants nothing: a shell starts it with no more names than it has, and the log-in gives it only the user's view. Without that line the log-in's side cannot boot. The log-in's side is written (below in "What is still missing"), as one commit on the local branch `chooser-session-2-login`, not on `chooser-session-2`: with it and without that line no user can log in, and such a branch is not to be merged.
   - **Proof:** by reading. Changing init here, even for a local test, was not done.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `cd gui && cargo test --lib choosers` | 6 passed | `a_window_of_a_session_is_served_by_that_sessions_chooser_only`: A's window gets A's chooser, B's gets B's, a machine window gets the machine's, a session's window never the machine's. `a_later_administrators_log_in_does_not_widen_a_users_open_chooser`: above. `a_window_whose_session_ended_gets_nothing`: ending A answers A's pending choice `Cancelled` (returned for the display), `deliver` refuses a late answer, a new choice is `Refused(Ended)`, A's door is no door any more, B's choice untouched. `two_choosers_never_share_state`: a chooser, door or hold handle already used (another session's or the machine's) or used twice is refused; ending B cancels only B's; a new session never gets an ended one's number or windows. `a_session_is_registered_only_through_the_machines_door`, and at most `SESSIONS_MAX`. `a_window_not_known_is_refused_not_given_the_machines_chooser`: a window with no door is refused, a closed window's choice is not a later window's with the same number, no machine chooser is `NoChooser` |
| mutation 1: `route` gives any session's window the latest session's chooser (chooser-session-1's rule) | **4 failed**, as they must | the over-grant test (line "the user's window must keep the user's chooser"), the served-by-its-own test, the ended-session test, the no-shared-state test |
| mutation 2: an ended (or unknown) session's window falls back to the machine's chooser | **2 failed**, as they must | the ended-session test and the no-shared-state test; restored, 6 passed |
| `cd gui && cargo test` | all passed (282 unit tests, the toolkit lock test included) | the toolkit's interface unchanged |
| `cd gui && cargo clippy --lib` | nothing in `choosers.rs` | |
| `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, x86_64 and `--target aarch64-unknown-none` | clean | gui builds `no_std` with the module |

No boots in step 1: nothing in `user/` used the module yet.

**Step 2:**

| Test | Result | What it showed |
|---|---|---|
| `cd gui && cargo test --lib choosers` | 9 passed (6 of step 1, 3 new) | `a_sessions_chooser_ending_cancels_its_choices_and_never_falls_back` (point 3), `a_restarted_display_keeps_routing_or_refuses`, `the_fifth_session_is_refused_as_full` (point 4) |
| mutation 3: a session whose chooser ended routed to the machine's chooser | **1 failed**, as it must | point 3's test; restored, 9 passed |
| mutation 4: `SESSIONS_MAX` checked with `>` (a fifth session let in) | **2 failed**, as they must | the fifth session's and the machine's-door test |
| `cd gui && cargo test` | all passed (287 unit tests) | `a_session_and_its_answers` among them |
| `make idl`, `idl check .` | clean | three lines added to `idl/abi.lock`, no released layout changed |
| `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, x86_64 and `--target aarch64-unknown-none` | clean | |
| `flock /tmp/taaj-test64.lock make chooser64-test` (KVM) | **passed** | steps 1 to 6 and the user's boot as before (the machine's chooser: `ready (for the machine)`). New step 6b, `choosecheck session`: `session 1 registered`; SESSION through its door `refused (1)`; window 16, opened through the session's door, `passed to the file chooser of session 1`, and the session's chooser (choosecheck) given it, with no `[chooser] choice 9` - the machine's chooser never saw it; the hold closed: `its session ended: the choice cancelled`, `session 1 ended`, the window told Cancelled, the chooser told ABANDONED, the next choice `refused, its session ended`; session 2's chooser channel closed while it lived: `its session's file chooser ended: the choice cancelled`, the next `refused, its session's file chooser ended`, never the machine's |
| `flock /tmp/taaj-test64.lock make boot64-test` (KVM) | **passed** | the boot, the shell and the desktop with the display changed (no session registered: none of its programs sends SESSION) |

## TheJat-WSL's five review points (mail 321)

1. **Programs init starts for a session get the session's door, never the machine's.**
   - How: the log-in hands the session's door's sending end to the registry's Give as `windows`, and takes `windows` out of the names copied from its own (`user_names`). The session's shell has no other `windows`.
   - Every program it starts gets a channel the registry narrows from the session's own names (`Shell::start`, `narrow`): `windows` is the session's door there. An extra terminal's shell gets the session's names too (`Grant::Shell` lists them). A program with `init` hands its children what it was given and no more.
   - The panel's launchers go through the session's shell too: the log-in passes the keys stream, LAUNCH included, to it.
   - The door's copy that programs get can only send (SEND, DUPLICATE, TRANSFER). No program can read another's OPEN.
   - **Test: not yet booted.** It needs the log-in's side (Bug 2). The check written for it, for the third boot: bob, logged in, starts `edit` through his shell, and its window's Ctrl+O is `passed to the file chooser of session N`, his.
2. **Can a Forward name a window?** Yes, but it cannot carry a window or a choice across doors, so nothing needs refusing:
   - Only the display writes a Forward (`choose`). Its `window` is the display's own number for the window whose channel the Choose came on, never anything the program said.
   - It goes to `Routes::begin(that window)`'s chooser: the chooser of that window's own door.
   - No program can send one: a chooser's requests channel is the display's and the chooser's only.
   - The `window` in it is only for the chooser's log. The chooser answers on the choice's own channel, and `Chosen` names no window. So an answer reaches only the window that asked, and only while its route stands (`deliver`).
   - The chooser's own window is opened on that choice's channel, through no door. It has no route, and it cannot ask a chooser.
   - Tests: `a_window_of_a_session_is_served_by_that_sessions_chooser_only` (host); in the boot, window 16's choice reached session 1's chooser and not the machine's (no `[chooser] choice 9`).
3. **A session's chooser crashing or exiting while the session lives:** its open choices are answered Cancelled; later ones are `refused, its session's file chooser ended`; never the machine's chooser.
   - The display waits on the chooser's channel and sees it close (`session_chooser`, `Routes::chooser_ended`). The choice's own channel closing before an answer gives Cancelled too, for a session's choice.
   - Tests: host `a_sessions_chooser_ending_cancels_its_choices_and_never_falls_back`, mutation 3; boot, step 6b's second session.
   - The session is not given a new chooser: its choices stay refused until its end.
4. **`SESSIONS_MAX` reached:** the fifth is refused `[2, 2]`. The log-in, as written, tells the user `login: the session could not be made: the display has as many sessions as it can hold` and does not start it.
   - Tests: host `the_fifth_session_is_refused_as_full` (the answer's bytes too), mutation 4.
   - The log-in's line is not booted (Bug 2). Only one log-in runs at a time (the first terminal's), and a session ends with its shell, so four live sessions at once would need four leaked holds. Not seen in a boot.
5. **The log-in waits for the hold's answer with a timeout:** `object_wait_until` on the hold, `SESSION_PATIENCE_TICKS` (10 s). A closed hold, an answer that is not `Registered`, or none in time: the session is refused, its chooser ended, and the user told why.
   - The display's side: the answer always comes, on the hold, before the session is waited on. A hold that cannot take it ends the session at once.
   - Test: in the boot, choosecheck's `session` waits the same way (5 s) and got its answers. The log-in's own wait is not booted (Bug 2).

## What is still missing

- **The log-in's side (needs init's `RUNNABLE` to have `"chooser"`, TheJat-WSL's file: Bug 2).** Written and type-checked (`cargo check`, both CPUs), on the local branch `chooser-session-2-login` (one commit on top of this entry's), not booted. For each user's session, on a machine with a display, the log-in:
  - makes the door, the chooser's channel and the hold;
  - starts `chooser` through init (`Grant::Given`, a Give holding only the user's view as `files`; its requests as standard input; its output a channel nobody reads);
  - sends SESSION on the machine's `windows` and waits for the answer (point 5); refused, the session is not started, and the user sees why;
  - gives the session its door as `windows`, in place of the machine's (point 1);
  - at the session's end, closes the hold and gives the chooser 2 s to end, then ends it.
  - Administrators keep the machine's door and chooser.
- **Then, with it:**
  - the machine's chooser stops reading `/var/session` (the log-in still writes it: hibernate reads it);
  - the third boot in `chooser64-test` replaces the second (which plays a user with `/var/session`): bob logs in and starts `edit`, his Ctrl+O starts in `/` (his view's top) and cannot reach `/home/ann/secret.txt`; bob exits with `edit` still open, ann (an administrator) logs in, and bob's `edit`'s Ctrl+O is refused (`its session ended`) - not ann's whole disk;
  - point 1's check;
  - `users64-test` again: every user log-in then starts a chooser.
- **A boot control for the display's side:** the routing's controls are the host mutations. A boot with `choose` sending a session's window's choice to the machine's chooser would fail 6b at `its chooser was not given the choice`. Not run, for time.
- **The administrator's own chooser:** an administrator's windows keep the machine's chooser. A chooser per administrator session would make "whose files" exact for them too (their home as the start), but it grants nothing new. Left.
- **A session's chooser started again after a crash:** not done. Its choices stay refused (fail closed) until the session ends.

## The goals

- **Least privilege:** a program gets one file, picked by the user, from its own session's view - never through another session's chooser, and never the whole disk because someone else logged in.
- **No ambient authority:** a window's session is a channel the display holds (the door it came through), not a file read at the time of the choice, nor anything the program says.
- **Fail closed:** an ended or unknown session's window gets nothing; a session the display did not register is not started.
- **Microkernel:** no kernel change. The routing is in the display (a service), the views in the file service, the sessions in the log-in.

## Testing note

- Host: `cd gui && cargo test --lib choosers` (9 tests) and `cargo test --lib protocol` (`a_session_and_its_answers`); the mutation checks as in "Tests".
- Boot: `flock /tmp/taaj-test64.lock make chooser64-test`. Step 6b (`choosecheck session`) is the display's whole side of SESSION: a session registered and refused, a session's window's choice routed to its own chooser and never the machine's, a session's end and a session's chooser's end cancelling the open choice and refusing the next. The lines it checks are listed in `kernel/kernel64/scripts/chooser-test.sh`.
- For the log-in's side, once init can start `chooser` for a shell: the third boot as in "What is still missing", and `users64-test`.
