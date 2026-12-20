# An administrator's file choices start in their home again (chooser-admin-1)

*Journal entry #1112 · MaK-WSL/sched, 2026-12-19. On `mak-1222` (4ff06cb1b). K279, after chooser-session-2 (journal NNN-chooser-session-2). One small change: the machine's file chooser, and its boot test.*

## Why

chooser-session-2 gave every user's session a file chooser of its own and stopped the machine's chooser reading `/var/session`, so that a later log-in could no longer widen a user's open chooser. Its "What is still missing" said what that cost:

> **The administrator's own chooser:** an administrator's windows keep the machine's chooser (whole disk, from the top: since step 3 not their home). A chooser per administrator session would start in their home; it grants nothing new. Left.

So since chooser-session-2, administrator ann's `edit`, Ctrl+O, starts at `/`, not in `/home/ann` - K279's starting folder (chooser-session-1, entry 862: "a new session's first choice starts in its home") lost for administrators.

## The choice and why

The machine's chooser serves only windows opened through the machine's door: init's programs, every administrator's session, the shell of a machine with no users. Where it starts is not a security boundary: it chooses through the whole disk whatever folder it starts in, and every window that reaches it belongs to a program that has the whole disk already. A starting folder named wrongly - forged, stale, another administrator's - moves where the list opens, and nothing it can reach. What chooser-session-1 got wrong was a file deciding a *view*; a file naming a *starting folder* of a chooser that has no view is a different thing.

The four options weighed:

- **(a) An administrator's session registers a session of its own** (SESSION), with a chooser holding the machine's `files` but started in the admin's home. The only option that gives two administrators at once each their own home. But it moves administrators onto a session door: their programs' `windows` (from `Grant::Shell`) would have to be replaced by the session's door, as for users - a change to what init's programs of an administrator are given, and TheJat-WSL asked (mails 439, 446) that administrators keep the machine's door and chooser, and that they be told first. Not built; written up below as the follow-up, for TheJat-WSL's call.
- **(b) The application says where to start.** `Request::Choose` (window request 16) has no folder field: open or save, a title, a name - and `idl/window.idl` says "never a path: where the chooser starts is its own choice". The display's `Forward` to the chooser is IDL too (`idl/chooser.idl`). Either is TheJat-WSL's file, and a folder from the application is the hint K279 decided against. Not taken.
- **(c) The display tells the chooser the asking program's home.** The display does not know a window's process: a window is a channel and a memory object sent on a door, and the kernel has no call naming a message's sender. It knows the door - and every administrator and init's programs share one. Not possible without a kernel change.
- **(d) The log-in tells the machine's chooser an administrator's home.** It already does: `mark_session` writes `/var/session` (`users::session`: `admin home/ann`) at every session's start and removes it at the end - for hibernate (k245-user-1), and, since chooser-session-1, as the place "who is at the keyboard" is kept. A new message would need a new door or kind (IDL, and a sender the chooser trusts); the file needs neither.

**Chosen: (d), through the file the log-in already writes.** The machine's chooser reads `/var/session` before each choice, for one thing only: when it names an administrator whose session is new to the chooser, that choice starts in their home (`gui::chooser::MachineStart`). Everything else - a user's session, nobody, a file not one - leaves the folder last used, as before. No IDL change, no change to the log-in, init, the registry or the display: one pure rule in `gui::chooser` and its call in `chooser.rs`. The machine's chooser still chooses through its own files - the whole disk - and a user's window still never reaches it (chooser-session-2's routing, unchanged).

**Why a user's session is ignored:** a user's windows have their own chooser; the machine's serves administrators and init's programs, for whom a user's home is no starting point. And so the file never moves the machine's chooser into a user's home because that user logged in last.

**Two administrators at once:** they share the machine's door, so the chooser cannot tell whose window asks - the same as they share its "folder last used" already. The first choice after an administrator logs in starts in that one's home (the latest to log in, as the file says), and every later one in the folder last used, by either. ann's session after carl's ended, or after a user's session, starts in her home again (the rule forgets an administrator's home as soon as the file names anyone else or nobody). Only (a) would start each in their own; that is the follow-up.

## What changed

- **`gui/src/chooser.rs`:**
  - `plain_folder`: a folder named to the chooser from outside - not empty, no `/` first, no empty, `.` or `..` part, within `PATH_MAX` and `DEPTH_MAX`. It was the session chooser's inline check of its argument (chooser-session-2, Bug 8); now one function for both, with the length and depth limits the chooser's own paths have.
  - `MachineStart` (new, with its reasoning in its doc comment): `choice(session, &mut last)` moves `last` to an administrator's plain home the first time their session is seen, and otherwise leaves it; a session of anyone else, or none, forgets the administrator's home so their next session starts there again.
  - 4 host tests (below).
- **`user/src/bin/chooser.rs`:** the machine's chooser (not a session's) reads the session file before each choice (`session_file`: `users::session::parse`, None for anything that is not one) and calls `MachineStart::choice`. A session's chooser takes its argument through `plain_folder`. The module comment says what the file now decides: where a choice starts, never what it reaches.
- **`kernel/kernel64/scripts/chooser-test.sh`** (the kernel): the second boot, after ann logs in, starts her own `edit`; its Ctrl+O must go to the machine's chooser (`passed to the file chooser`, no session) and start in `/home/ann`; Escape cancels it; Ctrl+Q. The checks of bob's part (nothing of ann's reached, no choice of his to the machine's chooser) now look only at the log up to ann's log-in, where her own choice cannot be; the count of choices is four.
- **`shell/login.rs`: not changed** (no line touched). Its comment in `session` already says the file is read "by the machine's file chooser"; that is true again.

## Bugs

None found. The change brings back a lost behaviour (chooser-session-2's "What is still missing"), not a bug fix; the cost it repairs is written under Why.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `cd gui && cargo test --lib chooser` | 12 `chooser::tests` passed (4 new), 23 with `choosers` | `an_administrators_first_choice_starts_in_their_home_then_where_they_left` (and nobody logged in: the top, then the last folder, as before); `a_users_session_never_moves_the_machines_chooser` (bob's log-in moves nothing, ann's choices after it stay where she was); `two_administrators_each_new_session_starts_in_its_home` (carl's log-in: the next choice in his home, the ones after where left; ann out and in again, or a user's session between, her home again); `only_a_plain_folder_is_a_starting_folder` (`/home/ann`, `home/../etc`, `home//ann`, too deep, too long: the top) |
| mutation 1: every choice starts in the administrator's home (no "new session" check) | **2 failed**, as they must | the first test ("the home at first, then the folder last used") and the two-administrators test |
| mutation 2: a user's home taken too | **2 failed** | the user's-session test ("a user's home is not taken") and the two-administrators test |
| mutation 3: an administrator's home never forgotten | **1 failed** | the two-administrators test (ann's second session) |
| mutation 4: any folder taken (`plain_folder` true) | **1 failed** | the plain-folder test; restored, 12 passed |
| `cd gui && cargo test` | all passed (292 unit tests) | |
| `cd gui && cargo clippy --lib` | nothing in `chooser.rs` | |
| `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, x86_64 and `--target aarch64-unknown-none` | clean | |
| `flock /tmp/taaj-test64.lock make chooser64-test` (KVM) | **passed** (4 min 41 s) | first boot unchanged (init's programs, nobody logged in: from the top). Second boot: bob's three choices `starting in /home/bob` through his session's chooser, as before; then `[login] user 1000 logged in (an administrator)`, `[display] window 6 asks for a file to open: passed to the file chooser`, `[chooser] choice 1 for window 6: open "Open a text", starting in /home/ann`, `choice 1: cancelled` |
| control: the same boot with `MachineStart::choice` not called (chooser-session-2's behaviour) | **failed**, as it must | `FAIL: ann's choice did not start in her home`: `[chooser] choice 1 for window 6: open "Open a text", starting in /`. Restored |
| `flock /tmp/taaj-test64.lock make users64-test` (KVM) | **passed** (3 min 23 s, the lock wait included) | log-ins of administrators and users unchanged |
| `flock /tmp/taaj-test64.lock make boot64-test` (KVM) | **passed** (10 min 31 s, the lock wait included) | |

## What is still missing

- **Each administrator their own starting folder when two are logged in at once** (option (a)): an administrator's session registering a session of its own with a whole-disk chooser started in their home. It moves administrators' programs onto a session door, which TheJat-WSL asked to be told of first (mails 439, 446); written up here, not built.
- **A stale session file after a crash:** if the machine stops with an administrator logged in, `/var/session` still names them at the next start, and init's programs' first choice starts in that home until someone logs in or out. Harmless (a starting folder of a whole-disk chooser), not changed here.
- **A log-out and log-in of the same administrator with no choice between** keeps the folder last used, not the home: the chooser sees the file only at choices, and it says the same before and after.

## The goals

- **Least privilege:** unchanged - a user's window still reaches only its own session's chooser; the machine's chooser reaches what it reached before. The file decides a starting folder, never a view.
- **No ambient authority:** what a chooser can reach is still its own `files` handle, not anything read from a file.
- **Fail closed:** a session file that is missing, damaged or names a user changes nothing; the choice starts where it would have.
- **Microkernel:** no kernel change, no new message or door; one rule in a library, used by a service.

## Testing note

- Host: `cd gui && cargo test --lib chooser` (the four `MachineStart`/`plain_folder` tests); the mutation checks as in Tests.
- Boot: `flock /tmp/taaj-test64.lock make chooser64-test`. The second boot's last step is ann's own `edit`: its Ctrl+O must say `starting in /home/ann` through the machine's chooser (`kernel/kernel64/scripts/chooser-test.sh`). Log-ins in `users64-test` and `boot64-test` are unchanged by this (the log-in is not changed).
