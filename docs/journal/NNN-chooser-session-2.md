# One file chooser per session: the design, and the display's routing host-tested (chooser-session-2)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-19. On `mak-1222` (45eba882d). K279's last open part, from chooser-session-1's "Not done here" (entry 862). A security change. This step is the first half: the design, and the part that decides (the routing, `gui::choosers`), host-tested and mutation-checked. The wiring - the display, the log-in, a chooser per session - needs one new message on the display's windows door, an ABI change that must be announced first; it is proposed here (below, "The wire change proposed"), not made.*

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

## The wire change proposed (not made: to be announced first)

On the display's windows door (`gui::protocol`, the registry's `windows`), one new message beside OPEN (1) and NOTIFY (2):

- **`SESSION` (3)**: one byte, exactly three handles, in this order: the session's door (a channel's receiving end), the session chooser's requests (a channel's sending end), the session's hold (one end of a channel; the log-in keeps the other).
  - Taken only on the machine's door. On a session's door, or with other handles, all three handles are closed and nothing is registered.
  - Answered on the hold: `[1, id: u32 LE]` registered, or `[2, why: u8]` refused (1 came through a session's door, 2 `SESSIONS_MAX` reached, 3 a handle shared).
  - The display waits on the door as on the machine's door: OPEN and NOTIFY on it are a program's, tagged with the session.
- No change to window requests or events, to `Forward`, `Chosen`, or to display message 27. The chooser's protocol is unchanged: a session's chooser gets the same `Forward` messages on its own channel.

No file of TheJat-WSL's changes for this. The registry's Give already hands any sending end under any name, which is how the session's `windows` and the chooser's `files` are given (`registry/src/table.rs`, `give`). Init's ordinary start, with standard input, starts the chooser. No init, registry, keyd, file service or IDL change is needed, and no service file changes (`chooser.service` stays for the machine's chooser). The new `user/manifests/chooser.manifest` (`uses files`) is the chooser's own (desktop lane).

## What changed

- **`gui/src/choosers.rs` (new), `gui::choosers::Routes<H>`:** the routing, generic over the handle type so it is host-tested.
  - `register(came_through, door, chooser, hold)` refuses a registration through a session's door, past `SESSIONS_MAX`, or with any handle already used.
  - `door_of` and `hold_of` tell the display which session a waited-on handle is.
  - `opened(window, door)` and `closed(window)`; `door(window)` is what the display's hold keeps.
  - `route(window)` and `begin(window)` give the chooser of the window's own door, or a refusal (`Ended`, `Unknown`, `NoChooser`).
  - `deliver(window)` hands out a chooser's answer only while the choice is pending and the window's session is live.
  - `end(session)` returns the session's handles to close and the windows whose choices to answer `Cancelled`.
- **`gui/src/lib.rs`:** `pub mod choosers`. The toolkit's stable interface is not touched (`gui::choosers` is not in `gui/toolkit.lock`'s files).
- Nothing in `user/` uses it yet: the display's use of it needs `SESSION`.

## Bugs

1. **An administrator's later log-in widened a user's open chooser to the whole disk** (chooser-session-1's "Not done here").
   - **Evidence:** the machine's chooser reads `/var/session` at each choice (`user/src/bin/chooser.rs`, `whose`), and the log-in writes it at every session's start (`mark_session`). User bob logs in on one terminal and opens `edit`; administrator ann logs in on another: the file now says `admin home/ann`. Bob's `edit` presses Ctrl+O, and the chooser serves it with the whole disk (`Whose::Session` with `admin`, so no view). Shown here by reading the code, and by the host model below: routing by "the latest session" gives bob's window the administrator's chooser.
   - **Cause:** the session a choice is served for was taken from the machine (the latest log-in), not from the window that asked. The display could not tell windows apart by session: every program's OPEN comes through the one `windows` door.
   - **Fix (designed here; the routing built):** a door per session, and a chooser per session holding only that session's view. The display routes a window's choice by the door the window was opened through (`Routes::route`), so a later log-in of any kind changes nothing for an open window. The rest of the fix is the wiring: step 2, after `SESSION` is announced.
   - **Proof (host):** `a_later_administrators_log_in_does_not_widen_a_users_open_chooser`. A user's session registered and a window opened through its door. Then an administrator's window through the machine's door, and an administrator's session registered too. The user's window still routes to the user's chooser, before, during and after the administrator's session. **The control:** with `route` changed to the chooser-session-1 rule (the latest session's chooser for any session's window), this test fails at "the user's window must keep the user's chooser", with three of the other five tests (below).

## Tests

| Test | Result | What it showed |
|---|---|---|
| `cd gui && cargo test --lib choosers` | 6 passed | `a_window_of_a_session_is_served_by_that_sessions_chooser_only`: A's window gets A's chooser, B's gets B's, a machine window gets the machine's, a session's window never the machine's. `a_later_administrators_log_in_does_not_widen_a_users_open_chooser`: above. `a_window_whose_session_ended_gets_nothing`: ending A answers A's pending choice `Cancelled` (returned for the display), `deliver` refuses a late answer, a new choice is `Refused(Ended)`, A's door is no door any more, B's choice untouched. `two_choosers_never_share_state`: a chooser, door or hold handle already used (another session's or the machine's) or used twice is refused; ending B cancels only B's; a new session never gets an ended one's number or windows. `a_session_is_registered_only_through_the_machines_door`, and at most `SESSIONS_MAX`. `a_window_not_known_is_refused_not_given_the_machines_chooser`: a window with no door is refused, a closed window's choice is not a later window's with the same number, no machine chooser is `NoChooser` |
| mutation 1: `route` gives any session's window the latest session's chooser (chooser-session-1's rule) | **4 failed**, as they must | the over-grant test (line "the user's window must keep the user's chooser"), the served-by-its-own test, the ended-session test, the no-shared-state test |
| mutation 2: an ended (or unknown) session's window falls back to the machine's chooser | **2 failed**, as they must | the ended-session test and the no-shared-state test; restored, 6 passed |
| `cd gui && cargo test` | all passed (282 unit tests, the toolkit lock test included) | the toolkit's interface unchanged |
| `cd gui && cargo clippy --lib` | nothing in `choosers.rs` | |
| `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, x86_64 and `--target aarch64-unknown-none` | clean | gui builds `no_std` with the module |

No boots (the brief): nothing in `user/` uses the module yet.

## What is still missing

- **Step 2, after `SESSION` is announced and agreed:**
  - **The display:** the session doors and holds waited on; `Routes` used in `choose`, `choice_message` (`deliver`), `close` and `open`; a hold closed ends the session as above; the window's door and the sessions kept in its hold across a restart (K204).
  - **The log-in:** for each user's session, it makes the door, the chooser's channel and the hold. It starts `chooser` through init with a Give holding only the session's `files` and the requests as its standard input, sends `SESSION`, and waits for "registered" before the session starts. The session's `windows` is its door, and `windows` comes out of USER_NAMES' registry names. At the session's end it closes the hold and ends the chooser.
  - **The chooser:** a session mode (its requests on standard input, `files` from its names, no `/var/session`, starting at the view's top, which is the home). The machine's chooser stops reading `/var/session`.
  - **`user/manifests/chooser.manifest`:** `uses files`.
- **A boot test** (below).
- **The administrator's own chooser:** an administrator's windows keep the machine's chooser. A chooser per administrator session would make "whose files" exact for them too (their home as the start), but it grants nothing new. Left.

## The goals

- **Least privilege:** a program gets one file, picked by the user, from its own session's view - never through another session's chooser, and never the whole disk because someone else logged in.
- **No ambient authority:** a window's session is a channel the display holds (the door it came through), not a file read at the time of the choice, nor anything the program says.
- **Fail closed:** an ended or unknown session's window gets nothing; a session the display did not register is not started.
- **Microkernel:** no kernel change. The routing is in the display (a service), the views in the file service, the sessions in the log-in.

## Testing note

- Host: `cd gui && cargo test --lib choosers` (6 tests); the mutation check as in "Tests".
- **Proposed boot test, for step 2:** a third boot in `chooser64-test` (`kernel/kernel64/scripts/chooser-test.sh`, the desktop lane's, TheKernel). Bob logs in on the first terminal and starts `edit`; ann (an administrator) logs in on a second terminal; bob's `edit` presses Ctrl+O and walks to `/home/ann/secret.txt`. Expected: `[chooser] choice 1 ... starting in /` (bob's view, whose top is his home), no line naming ann's file, `choice 1: cancelled`. Then ann's session ends while a second choice of bob's is open: no change for bob. Bob's session ends while a third choice is open: `[display] window N: its session ended: the choice cancelled`, and no `picked` line after it. The control: with the display routing to the machine's chooser, the walk reaches `/home/ann/secret.txt`.
