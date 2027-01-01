# k279-restart-1 (M8, K279): a session's file chooser started again after a crash

*Journal entry · MaK-WSL, 2026-12-24. On `desktop-m8-2` (from `m8-1`, 6b3970017). TheTaaJ: `gui::choosers` (`Routes::chooser_again`, `ChooserRestarts`), `gui::protocol` (`SESSION_CHOOSER`, `SESSION_UNKNOWN`), `idl/window.idl` (`SessionChooser`, written out by tools/idl), the display, the log-in (`shell/login.rs`), `choosecheck`, chapter 15, K279's row. TheKernel: `chooser-test.sh` (step 6b's new lines). K279's row (audit of 2026-12-23) left: an administrator's own chooser, a send-only registration door, a restart after a crash. This is the third.*

## Why

Since chooser-session-2 (entry 1110), each user's session has a file chooser of its own, started by the log-in with only that user's view of the disk. When that chooser ended while the session lived - a crash, most likely - the display refused every later choice of the session's windows (`ChooserGone`), failing closed, until the user logged out. That journal's "What is still missing" said so: "A session's chooser started again after a crash: not done."

The machine's chooser did not have this problem: it is a service (`user/services/chooser.service`, `start chooser` in init.conf), so init starts it again like any service, and its channel to the display (`chooser.out`/`chooser.in`, kept by keeper) outlives it - a request waits there for the new one. A session's chooser is not a service; the log-in starts it, so the log-in must start it again.

## What changed

- **The log-in** (`shell/login.rs`) watches the session's chooser process beside the session's shell and keys. When the chooser ends while the session lives (`chooser_again`):
  - it starts a new one exactly as at the session's start - the same function now (`start_session_chooser`, taken out of `session_door`): the user's view as its only name, their home as its starting folder;
  - it sends the new chooser's requests (a channel's sending end) to the display on the session's hold: `SESSION_CHOOSER`, one byte and one handle;
  - it waits for the display's answer (`session_answer`, also taken out of `session_door`; at most 10 s, `SESSION_PATIENCE_TICKS`). Registered: the new process replaces the old. Refused, or no answer: the new chooser is killed and the chooser is no longer watched - the session's choices stay refused, as before this change.
  - **Not for ever:** `gui::choosers::ChooserRestarts` allows 5 restarts in 30 s - init's default for a service (servicefile) - then gives up for good for that session. A chooser that crashes at once would otherwise be restarted in a tight loop for the session's whole life, hiding the bug and burning the CPU.
- **The display** reads its one message on a hold (`session_hold`): `SESSION_CHOOSER` with exactly one handle goes to `session_chooser_again`; anything else is dropped and its handles closed, as before.
  - `Routes::chooser_again(session, new)`: the new handle takes the old one's place, `ChooserGone` is over, and the windows whose choices were pending on the old chooser are returned. Refused if the handle is one the display holds already (`Shared`), or the session is not live (`Unknown`, the new `SESSION_UNKNOWN` = 4): an ended session is never brought back by a chooser.
  - The old chooser's handle is closed, and its pending choices are answered Cancelled (`end_choices`) - also when the display had not yet seen the old one's channel close: the log-in saw the process end, so nothing it had open can ever be answered.
  - The session is kept in the display's hold again (`chooser-session.N`) with the new chooser, so a display started again (K204) finds the new one, not the dead one.
  - Answered on the hold: `Registered(session)` or `Refused(why)`.
- **The wire** (`gui::protocol`, `idl/window.idl`): `SESSION_CHOOSER` = 4 and `SESSION_UNKNOWN` = 4 (a refusal byte). The IDL's new reply `SessionChooser` (kind, one channel) was written out by tools/idl (protocols/, the C header, docs/protocols/window.md, idl/abi.lock: one added line, nothing released changed).
- **Clients recover by themselves:** an application never sees the chooser itself. A choice open when it crashed is answered Cancelled (the toolkit's `AppEvent::Chosen`); the next Ctrl+O goes to the new chooser. Nothing to look up again: the display holds the only route.
- **choosecheck** (`session`, step 6b of chooser64-test) plays the log-in once more: after its second session's chooser has ended and a choice was refused, it sends `SESSION_CHOOSER` with a new channel, expects `Registered` with the same session number, and checks the window's next Ctrl+O reaches the new channel.

## Bugs

1. **A session's choices stayed refused after its chooser crashed** (the gap this item closes).
   - **Evidence:** entry 1110, "What is still missing" and point 3 ("The session is not given a new chooser: its choices stay refused until its end"); booted then in chooser64-test step 6b (`its chooser ended: the next refused`).
   - **Cause:** nothing started a session's chooser again: it is the log-in's child, not a service init watches, and the display had no message to take a new one.
   - **Fix:** as above.
   - **Proof:** host tests `a_sessions_chooser_started_again_serves_its_windows_again` and `a_chooser_started_again_is_refused_for_an_ended_session_or_a_handle_in_use`, with the mutations below. The boot proof is chooser64-test's four new lines (to run).
2. **The display's door leaked in the shell when a user's home could not be made** (found by reading `session_door` while moving code out of it).
   - **Evidence:** `self.make_home(user)?` came after `self.services.lookup("windows")`, and `let files = ...ok_or(...)?` too: either `?` returned with the `windows` handle open, and nothing closed it for the shell's life (one handle per such failed log-in).
   - **Cause:** an early return added after the lookup.
   - **Fix:** the file service is asked for before the lookup; a home not made closes `windows` before returning.
   - **Proof:** by reading (no host test reaches the shell; a failed home needs a broken disk).

## Tests

All on the host; nothing booted (a full test was running on this machine). Every cargo command capped (`systemd-run --user --scope -p CPUQuota=100% ... nice -n 19`, `-j 1`).

| Command | Result |
|---|---|
| `cd gui && cargo test --lib -- choosers a_session` | 15 passed (13 in `choosers`: 10 before, 3 new; `a_session_and_its_answers` and the new `a_sessions_chooser_started_again` in `protocol`) |
| `cd gui && cargo test` | all passed: 302 unit tests, and the crate's other test binaries |
| hand mutation 1: `chooser_again` leaves the session in `chooserless` | **failed**, as it must: `a_sessions_chooser_started_again_serves_its_windows_again` (`has_chooser`) |
| mutation 2: `chooser_again` returns no pending windows | **failed**: the same test, at the second restart (`Ok((25, vec![1]))`) |
| mutation 3: the machine's chooser handle not checked as taken | **failed**: `a_chooser_started_again_is_refused_...` (handle 11) |
| mutation 4: `ChooserRestarts` counts with `>` (six restarts in the window) | **failed**: `a_chooser_that_keeps_crashing_is_given_up_on` ("one more in the window") |
| mutation 5: giving up not kept (`given_up` not checked first) | **failed**: the same test ("given up for good") |
| mutation 6: the window's edge `<=` | **failed**: the same test ("the first has left the window") |
| mutation 7: `chooser_again` makes a session that is not live | **failed**: `a_chooser_started_again_is_refused_...` |
| restored | 13 passed |
| `cd gui && cargo clippy --lib --tests` | no warning in `choosers.rs` or `protocol.rs` (the crate's older ones elsewhere unchanged) |
| `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bin shell --bin display --bin choosecheck` | passes, no warnings (two unused-import/variable warnings in my first try, fixed) |
| the same with `--target aarch64-unknown-none` | passes, no warnings |
| `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin shell --bin display --bin choosecheck` | nothing on a changed line (login.rs 999 and display.rs 4345-4347, 4930 are older) |
| `tools/idl/target/release/idl generate .` then `idl check .`; `window.h` compiled with `cc -fsyntax-only -Wall -Werror` | passes |

**Boot tests to run:** `chooser64-test` (step 6b's four new lines: `session 2: its file chooser started again`, `its chooser started again: taken for session 2`, the choice `passed to the file chooser of session 2`, `the new chooser was given window N's choice`; and everything it checked before). `boot64-test` for the log-in's changed session loop (every log-in goes through it). Neither has run.

## What is still missing

- **The real log-in's restart is not booted:** choosecheck plays the log-in's message; no boot kills a logged-in user's chooser process. The by-hand check below does.
- **An administrator's own chooser** and **a send-only registration door** (K279's row): not here.
- While the log-in waits for the display's answer (at most 10 s, normally at once) the session's keys wait too.

## The goals

A crash of a user's file chooser costs that user one cancelled choice, never the rest of their session's file choices - and never more than their own view: the new chooser holds exactly what the first did, and a chooser that keeps crashing is given up on rather than hidden.

## Testing note

Automated: `cd gui && cargo test --lib choosers`; boot: `make chooser64-test`.

By hand (x86-64, `make run64`, a disk with a user `bob` who is not an administrator):
1. Log in as bob, start `edit`, press Ctrl+O: the chooser opens in /home/bob. Escape.
2. From another terminal as an administrator, `ps` and `kill` bob's `chooser` process (its PID).
3. The serial log says `[login] user 1001's file chooser ended (code ...): started again, the display's session N chooses through it` and `[display] session N: its file chooser started again`.
4. In bob's `edit`, Ctrl+O again: the chooser opens, in /home/bob, and opening a file works. A choice that was open at the kill was answered Cancelled.
5. Kill it six times within 30 s: the log says `not started again; the session's choices are refused`, and Ctrl+O is refused - never the machine's chooser (the whole disk).
