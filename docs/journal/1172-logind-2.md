# logind-2 (K185 step 6): a remote session's key ring and files' key - keyd's Join, the password on the session's terminal, LOCKED for a command

*Journal entry #1172 · MaK-WSL, 2026-12-22. On `full-m4b` (c519ce1e3; TheKernel 7443fb2), unmerged. Step 6 of `docs/design/k185-terminal-and-login.md` (section 4.5, table row 6), with the user's U4 (2026-12-21: a command is refused while the user's files are locked) and TheJat-WSL's T2 (mail 355: keyd's `Join`). keyd's half was to be TheJat-WSL's; TheJat-WSL is away for a long time (the user, 2026-12-22), so both halves are built here. A development-only day: host builds and checks only; the boot test is listed below for the next test night.*

*Files: `idl/keyring.idl` and what `make idl` writes from it (`protocols/src/keyring.rs`, `protocols/include/taaj/keyring.h`, `docs/protocols/keyring.md`, `idl/abi.lock`); `user/src/bin/keyd.rs`; `user/src/keyring.rs`; `user/src/session.rs`; `user/src/bin/shell/login.rs`; `user/src/bin/logind.rs`; `user/services/logind.service`.*

## Why

logind-1 started a remote user's session with their view of the disk, but without their key ring, and on a disk with per-user keys (K184) without their files' key. So their sealed home could not be read. Public-key log-in gives the server no secret to unlock either. The design (4.5) handles three cases:
- the ring is already unlocked by a session of theirs: join it;
- it is locked and there is a terminal: ask the password there;
- it is locked and there is no terminal: refuse (U4).

Searched first (`git log --all --grep 'Join'`, `-S 'Join 36'`, `--grep logind-2`, every branch's `idl/keyring.idl`): nothing built. TheJat-WSL's last mail (363) named their next items as steps 5 and 7, not keyd's Join.

## What changed

- **keyd's `Join` (36), keyring protocol 7.** On `keyring.admin` only.
  - It gives one more session channel to user N's ring, with no password, and only while keyd holds that ring unlocked.
  - Otherwise it answers LOCKED, or NO_SUCH if they have no ring. Nothing here unlocks a ring.
  - The channel goes through `add_session`, as Session's does, so `drop_session` counts it. The ring stays unlocked while either channel is held: an SSH session keeps it open after its owner logs out at the PC, as two log-ins would (T2).
  - The client call is `taaj::keyring::Keyring::join`.
- **The files' key, one code for both log-ins.**
  - `taaj::session::keyed_volume`, `files_key_give` and `files_key_take` are moved out of the shell's `login.rs` (`user_key_give`/`user_key_take`, k184-rest-1), as logind-1 moved the names.
  - `files_key_give`: keyd's VolumeKey for the disk's id goes to the file service with a hold, and the key is wiped.
  - `files_key_take`: counted out at the session's end.
  - The console's log-in calls them and keeps its log lines word for word.
- **logind (`ring`, `ask_password`, `read_line`).** After a session is admitted and before it starts:
  - **Ring unlocked:** joined. The session gets it as `keyring`, send-only (as the console gives it). On a keyed disk its files' key goes to the file service for the session and is taken back when its program ends (`Live::files_key`, `ended`).
  - **Locked, keyed disk, Shell:**
    - logind writes "Password for NAME's files: " on the session's own terminal, sets it canonical with signals and no echo, and sends READ.
    - It reads one line from the pty's keys end: Enter ends it; Ctrl+C or Ctrl+D gives up. The line is at most 256 bytes.
    - It allows 3 tries, all within 60 s, and then puts MODE_DEFAULT back.
    - The password goes to keyd's `Session`, as the console's log-in does, and is wiped.
    - If no password is given, Shell is answered REFUSED.
  - **Locked, keyed disk, Exec:** answered LOCKED (status 2, reserved for this in logind-1's `login.idl`), and logged as U4.
  - **Locked, plain disk:** the session goes on without a ring. The files are readable, and nobody is asked for a password the files do not need.
  - **No ring (NO_SUCH):** none is given, and nothing was sealed with one.
  - **No `keyring.admin`:** logged at start, and sessions are as in logind-1.
- **`logind.service`** gets `uses keyring.admin`.
- **logind's `start`** loses its `shell` flag, which repeated `command.is_none()`. Clippy's eight-argument warning went with it.

## Bugs

1. **A second quick try ended the log-in (found in review, before any run).**
   - *Evidence:* keyd's `session` answers REFUSED "too soon after a wrong password" for 1 s after a wrong one, doubling for each further one (`BACKOFF` 100 ticks, `keyd.rs:143`). `ask_password` took every answer other than FORGED as final.
   - *Cause:* only FORGED was counted as a try.
   - *Fix:* REFUSED now spends a try and tells the user "Not now: ... Try again.".
   - *Proof:* by reading. The boot test below types a wrong password and then the right one.
2. **sshd must keep driving the pty while Shell is pending (a requirement found in this step, for sshd-4).**
   - *Cause:* logind asks the password before it answers Shell. An sshd that waited for the answer without driving the pty would never pass the user's keys on. Both would wait until logind's 60 s ran out.
   - *Fix:* none is needed in logind. The design says the keys are read "before the shell starts". The requirement was sent to the sshd-4 work (K185 step 5, built in parallel).
   - *Proof:* the boot test below.
3. **`read_line` skipped marked keys before taking the mark off (found in review).**
   - *Cause:* it dropped every piece starting with a zero byte. That included a raw mode's LITERAL Ctrl+C or Ctrl+D, which the following `as_typed` would have unmarked: dead code.
   - *Fix:* the mark is taken off first, and then other marks (RESIZED) are passed over.
   - *Proof:* in canonical mode the pty sends Ctrl+D as a lone `"\x04"` (`input/src/discipline.rs`, its test at line 639), which `read_line` takes as "not typed".

## Tests

- `make idl` and `make idl-check`: keyring 7 is written out, no released layout changed, and the C headers compile.
- `servicefile` host tests: 42 pass, with `logind.service` read.
- Builds: `logind`, `shell` and `keyd` on x86_64 and AArch64, with no warnings. Clippy reports nothing new in the changed files (the two it still names, in `keyd.rs`'s `hibernate` doc and `login.rs:877`, predate this).
- **For the next test night:** `user-keys-test` grown as the design's row 6 says, once sshd-4 is in. It needs sshd's half to reach logind:
  - ann logs in at the PC, then `ssh ann@` reads her sealed home: joined;
  - ann logs out, then `ssh -t ann@` asks her password; a wrong one and then the right one give a shell that reads her home;
  - `ssh ann@ cat ~/x` with her ring locked is refused LOCKED;
  - after the SSH session ends, her files are locked again (`[logind] user N's files locked again`).

## Not done

- The boot test above (it waits for sshd-4).
- keyd's word that a session id is fresh (step 7).
- logind asks the password in its one loop, so other requests wait while someone types, for at most 60 s. A thread per asking session would fix that. It is left for when it matters: sshd's connection limit keeps the wait short.

## A choice, said plainly

**A ring stays unlocked while any session holds it.** If a user unlocks their key ring at the console, logs in over SSH (Join), and then ends the console session, the SSH session keeps the ring unlocked until it ends too ("while either channel is held"). Linux's keyring behaves the same way, and TheJat-WSL's review agrees (mail 369). It is a choice, not an accident, and the user has been told; locking the ring when the session that unlocked it ends would be the other choice.

## The goals

- **Microkernel:** sshd still holds no key and no `keyring.admin`. The password passes through it as any typed byte does (design 4.5). keyd unlocks nothing without a password.
- **Security:** a remote session reaches a ring only through a log-in that typed its password, at the PC or on the session's terminal. A command never gets an unreadable home silently: it is refused.

## Testing note

builds and protocol checks only (a development-only day):

- `make idl-check` - keyring 7 written out, no released layout changed, the C headers compile.
- `cd servicefile && cargo test` - 42 passed.
- `cargo build --release` (x86_64 and `--target aarch64-unknown-none`) of `logind`, `shell`, `keyd` - no warnings.
- The boot test (user-keys-test grown, above) waits for sshd-4.
