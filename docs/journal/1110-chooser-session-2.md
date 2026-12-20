# One file chooser per session: the design, and the display's routing host-tested (chooser-session-2)

*Journal entry #1110 · MaK-WSL/sched, 2026-12-19. On `mak-1222` (45eba882d). K279's last open part, from chooser-session-1's "Not done here" (entry 862). A security change. Step 1 was the design, and the part that decides (the routing, `gui::choosers`), host-tested and mutation-checked. **Step 2** (below, "Step 2") made the wire change TheJat-WSL agreed to in mail 321 (`SESSION`, in `gui::protocol` and `idl/window.idl`), the display's side of it (a session's door, hold and chooser waited on; the routing used; a session's end; kept across a restart), and the chooser's session mode, boot-tested in `chooser64-test` with a program playing the log-in. **Step 3** (below, "Step 3") fixed TheJat-WSL's review of step 2 (mail 325: one MEDIUM, four LOW), took their init commit (`"chooser"` in `RUNNABLE`, which the design wrongly said was not needed: Bug 2), merged the log-in's side, stopped the machine's chooser reading `/var/session`, and replaced `chooser64-test`'s second boot with real log-ins.*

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

### Step 3 (after TheJat-WSL's review, mail 325)

- **Review fixes** (each under Bugs, 3 to 7):
  - `gui::choosers::Routes`: `next_number`, `resume_numbering` (a restarted display's numbers go on above the kept next number and every number still in its hold), `window_back` (a kept window with its kept door: known, or not - then its kept door is to be forgotten); `register` refuses once every number is used, never wrapping. Host test `a_window_of_a_session_not_back_never_becomes_a_later_sessions`.
  - The display: the next session number kept in its hold (`session-numbers`, `[next u32 LE]`) at each registration and at each start; `restore_sessions` resumes the numbering first, from it and from every `chooser-session.N` and `door.N` in the hold; `restore_windows` forgets `door.N` of a window not known again (and of a window given up). `session_hold` and `session_chooser` take a message on the hold or the chooser's channel with buffers of the kernel's largest message and handle count, drop it and close its handles, and end the session (or its choices) only on `PeerClosed` - or, logged as what it is, on an error that leaves the message queued. `choice_message`'s late-answer path (unreachable) says why, and tells the window Cancelled and the chooser ABANDONED, should it ever be reached.
- **TheJat-WSL's init commit taken as it is** (07fd8e9c4, `origin/chooser-session-2-init`): `"chooser"` in init's `RUNNABLE`. That was Bug 2's fix.
- **The log-in's side merged** (`chooser-session-2-login`, 053357288, as described under "What is still missing" in step 2): no conflicts with the fixes - it touches only `shell/login.rs`.
- **The machine's chooser no longer reads `/var/session`** (`user/src/bin/chooser.rs`): `Whose`, `whose` and `view_of` removed. It serves the whole disk, from the top, to windows of the machine's door only: init's programs, an administrator's session, the shell of a machine with no users. A user's window never reaches it: their session has its own door and chooser, and a session the display did not register is not started. The log-in still writes the file; hibernate reads it (`hibernate.rs`, `session_user`, k245-user-1) - checked, unchanged. `users::session`'s comment says so.
- **`chooser64-test`'s second boot replaced** by the third boot step 1 proposed (`kernel/kernel64/scripts/chooser-test.sh`, below in Tests): real log-ins, ann (an administrator) and bob made by `useradd` at the end of the first boot.

## Bugs

1. **An administrator's later log-in widened a user's open chooser to the whole disk** (chooser-session-1's "Not done here").
   - **Evidence:** the machine's chooser reads `/var/session` at each choice (`user/src/bin/chooser.rs`, `whose`), and the log-in writes it at every session's start (`mark_session`). User bob logs in on one terminal and opens `edit`; administrator ann logs in on another: the file now says `admin home/ann`. Bob's `edit` presses Ctrl+O, and the chooser serves it with the whole disk (`Whose::Session` with `admin`, so no view). Shown here by reading the code, and by the host model below: routing by "the latest session" gives bob's window the administrator's chooser.
   - **Cause:** the session a choice is served for was taken from the machine (the latest log-in), not from the window that asked. The display could not tell windows apart by session: every program's OPEN comes through the one `windows` door.
   - **Fix (designed here; the routing built):** a door per session, and a chooser per session holding only that session's view. The display routes a window's choice by the door the window was opened through (`Routes::route`), so a later log-in of any kind changes nothing for an open window. The rest of the fix is the wiring: step 2, after `SESSION` is announced.
   - **Proof (host):** `a_later_administrators_log_in_does_not_widen_a_users_open_chooser`. A user's session registered and a window opened through its door. Then an administrator's window through the machine's door, and an administrator's session registered too. The user's window still routes to the user's chooser, before, during and after the administrator's session. **The control:** with `route` changed to the chooser-session-1 rule (the latest session's chooser for any session's window), this test fails at "the user's window must keep the user's chooser", with three of the other five tests (below).

2. **Step 1's design said init's ordinary start could start a session's chooser. It cannot.**
   - **Evidence:** `user/src/bin/init.rs`, `RUNNABLE` (`hello`, `peek`, `term`, `shell`): a shell's request for a built-in program not in it is answered `error: no such program, on the disk or built in` (`run`, the `BUILT_IN` check). `chooser` is built in (`kernel/kernel64/src/programs.rs`), not on the disk. The log-in's `start("chooser", ..)` would be refused, and every user's log-in refused with it (fail closed - but no user could log in on a machine with a display).
   - **Cause:** step 1 read the registry's Give and the shell's `start`, not init's check of what a shell may run.
   - **Fix (TheJat-WSL's, taken in step 3 as it is: 07fd8e9c4):** `"chooser"` added to init's `RUNNABLE` - one line, TheJat-WSL's file, so not changed here. It grants nothing: a shell starts it with no more names than it has, and the log-in gives it only the user's view. Without that line the log-in's side cannot boot. The log-in's side is written (below in "What is still missing"), as one commit on the local branch `chooser-session-2-login`, not on `chooser-session-2`: with it and without that line no user can log in, and such a branch is not to be merged.
   - **Proof:** step 3's `chooser64-test` second boot: init starts bob's session's chooser (`[chooser] ready (for a session, through its files only)`), and bob logs in.

3. **A window of an ended session could become a later user's after two display restarts** (TheJat-WSL's review, mail 325, MEDIUM).
   - **Evidence:** by reading, then shown by the host test below with the fix undone. `restore_windows` refused a window whose session did not come back, but left its `door.N` in the display's hold (`Hold::take` hands back copies; only `close` forgot it). `Routes::new` started `next` at 1, `restore` raised it only to the highest restored number + 1, and `ended` is empty after a restart. So: bob's session 1 ends with his `edit` (W) open; the display restarts with no session back - W refused, its `door.N` still `[1, 1]`; carol logs in and is given session 1 again; the display restarts once more: carol's session 1 and W both come back as session 1, and W's Ctrl+O goes to carol's chooser, with carol's view. The test with both halves of the fix undone fails at "W must never be routed to a later session's chooser" (`left: Session { session: 1, chooser: 31 }`).
   - **Cause:** the session number was unique only within one display's life, and a window's tag outlived the session it named.
   - **Fix (both halves):**
     - (a) A kept window that is not known again - no door kept, or its session not back - has its `door.N` forgotten at once (`Routes::window_back` false), so nothing in the hold can tag it with any session later; a window given up while being restored has its `door.N` forgotten too. It stays refused (`Unknown`) for the rest of its life: only `open` writes a `door.N`, and only for a new window.
     - (b) Session numbers are never given twice, across restarts too: the display keeps its next number in its hold (`session-numbers`) at every registration (before anything else is done with the session) and at every start, and a display started again resumes above it **and** above every session number still written in the hold (each `chooser-session.N`, each `door.N`). So if that one entry was lost (a keep refused by init's full queue), no number a kept window or session carries can be given again. If the hold is lost entirely, nothing comes back - no window, no session - so a new numbering from 1 can collide with nothing. No random or boot-unique generation is needed: the numbers that could collide are exactly those in the hold, and all of them are read. `register` refuses (as full) once every `u32` is used, rather than wrap.
   - **Proof (host):** `a_window_of_a_session_not_back_never_becomes_a_later_sessions` plays mail 325's scenario through a model of the display's hold (the restart does what `restore_sessions` and `restore_windows` do): restore with W's entry from a session not restored, register carol, restore again - W stays `Unknown`, never carol's; also a hold that lost the kept number (`resume_numbering(None, [7, 3])` gives 8) and a kept number above them all (12). **Mutations:** (a) undone (`window_back` says known for a window whose session is not back) - fails at "the door of a window whose session is not back must be forgotten"; (b) undone (`resume_numbering` does nothing) - fails at "a session number must never be given twice across a restart"; both undone and those two checks removed - fails at "W must never be routed to a later session's chooser": the bug itself. Restored: 10 passed.

4. **The "handle already used" check could not see the same channel sent twice** (mail 325, LOW).
   - **Evidence:** `Routes::add` (`distinct`, `taken`) compares handle numbers. Every handle a process receives is installed under a new number (`ipc.rs`, `table.insert`), so the same channel sent as both door and hold arrives as two numbers, and `Shared` never fires for it.
   - **Cause / what the kernel offers:** no call says whether two handles name one object. `kernel/abi` has no such call (searched: no handle-info, object-id or same-object call; `MEMORY_HOLDERS` is about memory objects only), so the display cannot compare objects without a kernel change - not made for this.
   - **Fix:** the check is kept, and what it does and does not catch is written in `choosers.rs` and here. It catches a handle number the display already holds being registered again - a display bug (in `restore`, too, where `Hold::take` hands fresh copies). It does not catch a sender passing one object twice. Only a holder of the machine's door can send SESSION (point 3 below), and such a sender can only confuse its own session (a message may be read through either of the two handles, so its windows may not open, or the session may end early). It cannot name another session's door, chooser or hold: it has only its own.
   - **Proof:** by reading; nothing changed in behaviour.

5. **Any holder of the machine's door can register sessions** (mail 325, LOW).
   - **Evidence:** SESSION is refused on a session's door, but taken from anything sent on the machine's: the log-in, and also init's programs with `windows`, an administrator's programs. Four held sessions (`SESSIONS_MAX`) refuse every later user's log-in.
   - **Cause:** the machine's door is both the windows door of the machine's programs and the log-in's registration door.
   - **What it can and cannot do:** it fails closed - a refused log-in tells the user why and starts nothing; it never routes another session's windows (a registering program holds only its own door, chooser and hold), and every such program already holds the whole machine's `windows`. A denial of log-ins by a program that is already the machine's or an administrator's.
   - **Not fixed here; the follow-up:** a separate, send-only registration door given to the log-in alone (a registry name of its own, e.g. `windows.sessions`, held by the log-in's manifest only), with SESSION refused on the machine's windows door. That needs registry and service changes (TheJat-WSL's files) - proposed, not made.

6. **Any receive error on a session's hold or chooser channel was taken as its end** (mail 325, LOW).
   - **Evidence:** `session_hold` and `session_chooser` received into 8-byte buffers and took every `Err` as closed. A peer sending 9 bytes made `receive` fail with `BufferTooSmall` - the message left queued - and the session (or its chooser) was ended.
   - **Cause:** buffers sized for "nothing is ever sent", and no difference made between errors.
   - **Fix:** `drop_message` receives with the kernel's largest message (`MESSAGE_MAX`, 16 KiB) and handle count (`MESSAGE_HANDLES_MAX`), so `BufferTooSmall` cannot come: any message a peer can send is taken off, dropped and its handles closed, and the session goes on (logged: `a message on its hold dropped`, `a message from its file chooser dropped`). Only `PeerClosed` is the end. The errors left - the display's own handle table full (`TooManyHandles`), a handle not its - leave the message queued (the kernel takes nothing until it can install it all), so the wait would wake for ever on it; those end the session (or its choices) fail-closed, logged with the error, not called "closed".
   - **Proof:** booted only through the existing closed paths (step 6b: the hold closed ends session 1, the chooser channel closed ends session 2's choices - both still pass). A peer that sends on these channels is not booted: no program of the tests' does, and the log-in sends nothing on its hold. No host test: the change is the receive itself.

7. **A dropped late answer told nobody** (mail 325, LOW).
   - **Evidence:** `choice_message`, `deliver == false`: the answer's file closed, the choice ended - the window not told, the chooser not told ABANDONED.
   - **Cause / reachability:** not reachable today. A choice of an ended session, or of a chooser taken for gone, is taken out of `self.choices` by `end_choices` when that happens (answered Cancelled, ABANDONED, closed), so no later message of it is read; and an unanswered choice still in `self.choices` is always pending in `Routes` (`begin` made it so; `close` and `end_choices` drop both).
   - **Fix:** a comment says so, and what would be needed: were it reached, the window would wait for a choice it thinks open and a save's `NAME.saving` would stay. So the path now also tells the window Cancelled and the chooser ABANDONED, as `end_choices` does.
   - **Proof:** by reading (unreachable, so not booted).

8. **A user's session's chooser started at the top of their view, not in their home** (found by the new boot, step 3).
   - **Evidence:** the first run of the new second boot of `chooser64-test` failed at "the first choice was not cancelled by Escape": `[chooser] choice 1 for window 2: open "Open a text", starting in /`, and the keys meant for /home/bob (Backspace, "ann", Enter, "secret.txt", Enter) went into /bin and picked `/bin/sed` (`[edit] sed not opened: it is not text`). Nothing of ann's was reached - a user's view has no other home - but chooser-session-1's starting folder, the user's home (K279), was lost.
   - **Cause:** a user's view is the whole tree less the other homes, so its top is `/`, not the home; chooser-session-1's machine chooser took the home from `/var/session`, and a session's chooser had nothing to take it from.
   - **Fix:** the log-in starts the session's chooser with one argument, the user's home (`home/bob`); the chooser in session mode starts there if it is a plain path (no `/` first, no empty, `.` or `..` part) that it can list through its own files. The argument names a folder only; it reaches nothing the view does not have.
   - **Proof:** the second run passed: `choice 1 ... starting in /home/bob`, `choice 1: cancelled`, `choice 2: picked /home/bob/mine.txt`.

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

**Step 3:**

| Test | Result | What it showed |
|---|---|---|
| `cd gui && cargo test --lib choosers` | 10 passed (9 before, 1 new) | `a_window_of_a_session_not_back_never_becomes_a_later_sessions` (Bug 3) |
| mutation 5: (a) undone - `window_back` says known for a window whose session is not back | **1 failed**, as it must | at "the door of a window whose session is not back must be forgotten" |
| mutation 6: (b) undone - `resume_numbering` does nothing | **1 failed**, as it must | at "a session number must never be given twice across a restart" |
| mutation 7: both undone, those two checks taken out | **1 failed**, as it must | at "W must never be routed to a later session's chooser" (`Session { session: 1, chooser: 31 }`): mail 325's scenario itself; restored, 10 passed |
| `cd gui && cargo test` | all passed (288 unit tests, the toolkit lock test included) | |
| `cd gui && cargo clippy --lib`; `cd user && cargo clippy --release --bin display` | nothing on the lines changed | |
| `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, x86_64 and `--target aarch64-unknown-none` | clean | |
| `flock /tmp/taaj-test64.lock make chooser64-test` (KVM), first run | **failed**, the second boot | Bug 8 |
| `flock /tmp/taaj-test64.lock make chooser64-test` (KVM) | **passed** | The first boot as before (steps 1 to 6b), then `useradd ann` (an administrator) and `useradd bob`. **The second boot, real log-ins:** `[login] user 1001's session is the display's session 1, with its own file chooser`, `[chooser] ready (for a session, through its files only)`; bob's `edit`, started from his shell through init (TheJat-WSL's point 1), `window 2 asks for a file to open: passed to the file chooser of session 1`, never the machine's; `choice 1 ... starting in /home/bob`, Backspace, "ann", "secret.txt": nothing of ann's in any `[chooser]` or `[edit]` line, `choice 1: cancelled`; `choice 2: picked /home/bob/mine.txt`, opened (10 bytes); choice 3 left open, Alt+Tab, `exit`: `session 1 ended`, `window 2: its session ended: the choice cancelled`, `[edit] the chooser: cancelled`, his chooser `its requests ended: done`; ann logs in, bob's `edit` (still open) Ctrl+O: `refused, its session ended`, `[edit] the chooser: refused`; three choices given to any chooser in the whole boot, all bob's |
| `flock /tmp/taaj-test64.lock make users64-test` (KVM) | **passed** | every user's log-in now registers a session and starts a chooser; bob's view, his key ring, ann's whole disk, `/var/session` still written (`user home/bob`, `admin home/ann`) |
| `flock /tmp/taaj-test64.lock make boot64-test` (KVM) | **passed** | |
| `flock /tmp/taaj-test64.lock make user-keys64-test` (KVM) | **passed** | |
| `flock /tmp/taaj-test64.lock make hibernate-user64-test` (KVM) | **passed** | hibernate still reads `/var/session` |
| `flock /tmp/taaj-test64.lock make keyring64-test` (KVM) | **passed** | (no `devkeys64-test` target exists) |

## TheJat-WSL's five review points (mail 321)

1. **Programs init starts for a session get the session's door, never the machine's.**
   - How: the log-in hands the session's door's sending end to the registry's Give as `windows`, and takes `windows` out of the names copied from its own (`user_names`). The session's shell has no other `windows`.
   - Every program it starts gets a channel the registry narrows from the session's own names (`Shell::start`, `narrow`): `windows` is the session's door there. An extra terminal's shell gets the session's names too (`Grant::Shell` lists them). A program with `init` hands its children what it was given and no more.
   - The panel's launchers go through the session's shell too: the log-in passes the keys stream, LAUNCH included, to it.
   - The door's copy that programs get can only send (SEND, DUPLICATE, TRANSFER). No program can read another's OPEN.
   - **Test: booted in step 3.** bob, logged in, starts `edit` through his shell (through init), and its window's Ctrl+O is `passed to the file chooser of session 1`, his; no choice of his session went to the machine's chooser (`chooser64-test`, second boot).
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
   - The log-in's line is not booted (a fifth session needs four held at once). Only one log-in runs at a time (the first terminal's), and a session ends with its shell, so four live sessions at once would need four leaked holds. Not seen in a boot.
5. **The log-in waits for the hold's answer with a timeout:** `object_wait_until` on the hold, `SESSION_PATIENCE_TICKS` (10 s). A closed hold, an answer that is not `Registered`, or none in time: the session is refused, its chooser ended, and the user told why.
   - The display's side: the answer always comes, on the hold, before the session is waited on. A hold that cannot take it ends the session at once.
   - Test: in the boot, choosecheck's `session` waits the same way (5 s) and got its answers. The log-in's own wait is booted in step 3 on its answered path (every log-in of the second boot); its timeout is not.

## What is still missing

- **A registration door for the log-in alone** (Bug 5): SESSION is taken from any holder of the machine's door. A send-only door of its own, given only to the log-in, needs the registry and service files (TheJat-WSL's). Proposed, not made.
- **An object-identity check** (Bug 4): the kernel has no call saying two handles name one object; the handle check compares numbers only.
- **A boot of a peer sending on a session's hold or chooser channel** (Bug 6): the drop path is not booted; no program of the tests' sends there.
- **A boot of the display restarted with sessions** (Bug 3): the fix is host-tested on a model of the display's hold; no boot restarts the display with a user's session and an ended session's window. `display.rs`'s use of it (`restore_sessions`, `restore_windows`) is type-checked and read, not booted.
- **The administrator's own chooser:** an administrator's windows keep the machine's chooser (whole disk, from the top: since step 3 not their home). A chooser per administrator session would start in their home; it grants nothing new. Left.
- **A session's chooser started again after a crash:** not done. Its choices stay refused (fail closed) until the session ends.

## The goals

- **Least privilege:** a program gets one file, picked by the user, from its own session's view - never through another session's chooser, and never the whole disk because someone else logged in.
- **No ambient authority:** a window's session is a channel the display holds (the door it came through), not a file read at the time of the choice, nor anything the program says.
- **Fail closed:** an ended or unknown session's window gets nothing; a session the display did not register is not started.
- **Microkernel:** no kernel change. The routing is in the display (a service), the views in the file service, the sessions in the log-in.

## Testing note

- Host: `cd gui && cargo test --lib choosers` (10 tests) and `cargo test --lib protocol` (`a_session_and_its_answers`); the mutation checks as in "Tests" (steps 1 to 3).
- Boot: `flock /tmp/taaj-test64.lock make chooser64-test`. Step 6b (`choosecheck session`) is the display's whole side of SESSION. The second boot is real log-ins: bob's `edit` through his own session's chooser, from his home, never reaching ann's file; his open choice cancelled at his session's end; his `edit`'s later choice refused in administrator ann's session. The lines it checks are listed in `kernel/kernel64/scripts/chooser-test.sh`.
- Every user's log-in now registers a session with the display and starts a chooser: `users64-test`, `user-keys64-test`, `hibernate-user64-test`, `keyring64-test` and `boot64-test` cover log-ins.
