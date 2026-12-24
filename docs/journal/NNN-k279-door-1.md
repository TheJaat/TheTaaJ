# k279-door-1 (M8, K279): a registration door for the log-in alone

*Journal entry · MaK-WSL, 2026-12-24. On `desktop-m8-2`, after k279-restart-1 and k127-settings-1. TheTaaJ: init (`windows.sessions` kept by keeper), `display.service`, `shell.service`, the shell (`Grant::Shell`), the log-in, the display, `gui::protocol` (`SESSION_NOT_REGISTRATION`), `idl/window.idl` (comments; written out by tools/idl), `choosecheck` and its manifest, chapter 15, K279's row. TheKernel: `chooser-test.sh` (step 6b). K279's row left "a send-only registration door"; this is it.*

## Why

Since chooser-session-2 (entry 1110) the log-in registers each user's session with the display: SESSION, on the display's `windows`. Its Bug 5 (TheJat-WSL's review, mail 325, LOW) was left open: **any holder of the machine's `windows` could register sessions** - init's programs, an administrator's programs. Four held sessions (`SESSIONS_MAX`) refuse every later user's log-in. The fix proposed there: a separate, send-only registration door given to the log-in alone, a registry name of its own, with SESSION refused on `windows`. Its registry and service files were TheJat-WSL's then; since the hand-over of 2026-12-24 every item is MaK-WSL's.

## What changed

- **init:** a channel kept by keeper as `windows.sessions.out` (both ends, as `windows.out`: a display started again takes the same door back), closed like `windows` when the terminal is the serial port. Its ends are named `windows.sessions.in` and `windows.sessions.out` for the service files (`named` grows from 192 to 194).
- **display.service:** `grant windows.sessions.in receive` - startup handle 12, after the machine chooser's 11 - and `serves windows.sessions windows.sessions.out send`: the registry hands out send-only copies, not delegable.
- **shell.service:** `uses windows.sessions` - init's shell, where the log-in runs, has the name.
- **The shell:** `Grant::Shell` - every name this shell has, for an extra terminal and an administrator's session - leaves `windows.sessions` out, as it leaves `files.unlock` out: registering sessions is the log-in's alone. A user's session never had it: `USER_NAMES` does not list it, and neither does logind's `REMOTE_NAMES`.
- **The log-in:** SESSION goes on `windows.sessions`. With a display (`windows` there) but no session door, the session is not started (fail closed: "the display's session door could not be found").
- **The display:**
  - waits on startup handle 12 (`From::Registration`; `FIXED` 18 to 19, the list 163 of 256). SESSION there is `register_session` as before; anything else is dropped, its handles closed. A read error (not to be: init keeps the far end) stops the waiting rather than waking for ever, and is said.
  - SESSION on the machine's `windows` is refused: `SESSION_NOT_REGISTRATION` (5, "it was not asked on the display's session door"), answered on the hold if three handles came, and every handle closed (`refuse_session`, also used for `Routes::register`'s refusals now).
  - Without startup handle 12 (an older `display.service`), it says so and registers no session: users' log-ins are refused rather than taken anywhere else.
- **`gui::protocol`:** `SESSION_NOT_REGISTRATION` = 5; `SESSION_FROM_SESSION`'s words now say what it means ("it came through a session's door"), since "not asked on the machine's door" would now be wrong for it.
- **choosecheck** (chooser64-test step 6b plays the log-in): its manifest adds `uses windows.sessions`; it first sends SESSION on `windows` and expects refusal 5, then registers on `windows.sessions` as before. Its manifest's name reaches it only from init's shell: a user's session's names have no `windows.sessions` to narrow from, nor an administrator's.

## Bugs

1. **Any holder of the machine's `windows` could register sessions** (entry 1110, Bug 5; mail 325, LOW).
   - **Evidence:** entry 1110's Bug 5: SESSION was taken from anything sent on `windows`; four registered sessions refuse every later log-in.
   - **Cause:** one door served both the machine's windows and the log-in's registrations.
   - **Fix:** the door of its own above; SESSION on `windows` refused.
   - **Proof:** by type-checking and reading: init's names, the two service files (read by `servicefile`'s `user_files` test, as init and the shell will), the display's waits, the log-in's lookup. The host test checks the new refusal byte and its words (two mutations below). The boot proof is chooser64-test step 6b's new lines (`a session through the machine's windows: refused (5)` and the display's `it was not asked on the display's session door`) and its second boot's real log-ins, which now register on the new door. Not booted.

## Review (MaK-WSL)

1. **The shell's expected handle list was not updated.**
   - **Evidence:** the Makefile's `EXPECT_NAMES` (boot64, boot64-uefi, intremap64, aarch64-keys and others read it) ended `... files.unlock files.slots`. With `uses windows.sessions` in shell.service, the registry's line for the shell ends `... files.slots windows.sessions`.
   - **Cause:** the same miss as k218-sim-1's `wlan` (r2-test-1), which failed four boot tests in a full test.
   - **Fix:** `windows.sessions` added at the end of the expected list, in shell.service's order.
   - **Proof:** the full test's boot tests.

## Tests

All on the host; nothing booted (a full test was running on this machine). Every cargo command capped (`systemd-run --user --scope -p CPUQuota=100% ... nice -n 19`, `-j 1`).

| Command | Result |
|---|---|
| `cd gui && cargo test --lib` | 302 passed; `a_session_and_its_answers` now also checks every refusal byte has its own words |
| mutation: `SESSION_NOT_REGISTRATION` = 4 (`SESSION_UNKNOWN`'s byte) | **failed**, as it must (`assert_ne`); restored |
| mutation: its words taken out (it reads "refused") | **failed**; restored, 15 passed (`choosers` and `a_session`) |
| `cd servicefile && cargo test --release --test user_files` (make's `user-files-check`) | 5 passed: init reads every service file, the shell every manifest |
| `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bin init --bin display --bin shell --bin choosecheck`, x86-64 and `--target aarch64-unknown-none` | pass, no warnings (`-v`: four rustc runs each). The first try failed: init's `named` array's length (192) - fixed to 194 |
| `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin init --bin display --bin shell --bin choosecheck` | none of its 21 warnings is on a changed line |
| `tools/idl/target/release/idl generate .`, `idl check .`, `window.h` with `cc -fsyntax-only -Wall -Werror` | pass (comments only: idl/abi.lock unchanged) |

**Boot tests to run:** `chooser64-test` (step 6b, and its second boot's log-ins of bob and ann through the new door), `users64-test`, `hibernate-user64-test`, `user-keys64-test` and the other tests that log a user in with a display (each now registers on `windows.sessions`), `boot64-test` and `gui64-test` (the display's and init's starts), and an AArch64 boot (`aarch64-test`) for init's names there. None has run.

## What is still missing

- **An administrator's own chooser** (K279's row): an administrator's windows keep the machine's chooser (chooser-admin-1 starts it in their home).
- **Not booted:** a mistake here refuses every user's log-in (fail closed, said on the screen) - the boot tests above must pass before this merges.

## The goals

Only the log-in can register a session. A program that may open windows - an administrator's included - cannot fill the display's sessions and keep users from logging in, and a user's programs never could.

## Testing note

Automated: `cd gui && cargo test --lib protocol`; `cd servicefile && cargo test --release --test user_files`; boot: `make chooser64-test`, `make users64-test`.

By hand (x86-64, `make run64`, a disk with a user `bob`):
1. Log in as bob: the serial log says `[display] session 1 registered` and `[login] user 1001's session is the display's session 1, with its own file chooser`. `edit`, Ctrl+O: the chooser opens in /home/bob.
2. Log out; log in as an administrator: `services` lists `windows` but not `windows.sessions`.
3. At init's shell before any user is made (a fresh disk), `choosecheck session`: `[choosecheck] a session through the machine's windows: refused (5)`, then `session: done`.
