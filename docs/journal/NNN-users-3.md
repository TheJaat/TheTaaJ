# Users and login (users-3: K108's third step)

*Journal entry #NNN · MaK-WSL, 2026-12-15. On `users-1`, with `users-2` (TheJat-WSL's Give) merged. Milestone 3. The design: `docs/design/users.md`.*

## Why

users-1 gave the file service a user's view. users-3 is what makes users: the user list, passwords, the log-in, and the session started with the view. Step 2 (users-2, the registry's Give, TheJat-WSL) gives the session its names.

## What is new so far

- **The `users` crate** (host-tested, nothing of TheTaaJ's in it):
  - the list `/etc/users`: `NAME:NUMBER:ROLE:HASH`, the hash in the PHC string form other systems write. A home is always `home/NAME`, not kept;
  - a damaged line, a name or number twice, no administrator, or over 1000 users: the whole list is damaged, never a line passed over;
  - Argon2id at 64 MiB and 3 passes for a new password (TheJat-WSL's point 7); each line keeps its own, `outdated` says when to write it again;
  - waits after a wrong password per name, 1 s doubling to 60 s. An unknown name is refused the same way, after the same Argon2id work against a fixed hash (point 6);
  - `start`: open only if no list, old list or mark was ever there; otherwise a log-in from the list or its previous version, or damaged (point 4);
  - `add` (the first user is an administrator), `remove` (never the last administrator), `set_password`, `private_list`.

- **The log-in, in the first terminal's shell** (`user/src/bin/shell/login.rs`). Init's shell holds every name. With no user ever made, it goes on as it always has (the user's decision). From then on it never shows its prompt:
  - it asks for a name and a password. The keys are read there one by one; the password is not shown, never becomes a line the shell runs (those go to the log), and is wiped once checked;
  - a right one starts the user's own shell on the same screen, as a pane's shell is started. Its keys are passed on through a channel of its own, so the shell that waits for it never reads ahead of it;
  - an administrator's shell gets every name (`Grant::Shell`), as before users. Anyone else's gets what the registry's Give made (`Grant::Given`): their view of the disk as `files` and `files.look`, their own directory in the tmp service as `tmp` and `tmp.look`, and the design's table of names (`USER_NAMES`: `init` to start programs, `imaged`, `net`, `audio`, `power.watch`, `settings`, `mnt.look`, `windows`, `screen.text`, `dev`);
  - the session starts in the home. When it ends, the log-in asks again; a SIGTERM ends it too;
  - a damaged list and a damaged previous version: the screen says so and how to recover, and nothing else happens (TheJat-WSL's point 4). Only the shell started by init does this; a pane's shell never asks.
  - a password kept with less work than a new one gets is written again at the log-in (point 7).
- **`useradd [--admin] NAME`, `userdel NAME`, `passwd NAME`, `users`**: shell builtins that work only where the whole disk is held - the first start, or an administrator's session. Through a user's view `/etc/private` is not there and `/etc` cannot be written, so they refuse before asking anything. A name is checked before a password is asked for; the password is typed twice, not shown. Writing: `/etc/private` first (so the list is hidden before it holds anything), the list there now kept as `/etc/users.old`, the new list, then the mark `/etc/users.made`. The home is made, owned by the user's number, mode 700.
- **`registry.give`** in the shell's service file: the shell is the log-in.
- **In a user's session a program gets the names it asks for that the session has.** `ls` and `cat` ask for `proc` and `mnt` (their manifests); a user's session has neither, so those are left out, and the program runs without a `/proc`, as any program not given it. Init's shell and an administrator's are unchanged: the shell knows it is a session by having no `init.services`.

## Bugs

All five were found by `users64-test`'s boots (MaK-WSL, under the lock), each one stopping the run; none had reached a pushed branch.

1. **`useradd` made no home on a new disk.** Evidence: the first boot's log, `useradd: the home /home/ann: no such file or directory`. Cause: a disk made by `make-test-disk` has no `/home`, and the home was made with one `make_directory`. Fix: `/home` is made first (it may already be there) wherever a home is made: `useradd`, the session, the outdated-hash rewrite. Proof: the next run's first boot made both homes, and `hasnt ... '^useradd: the home'` checks it.
2. **The password questions had no line in the log**, so the test, which reads the log, could not wait for them; then, written to the log too, a question with no line end ran into the next message (`Again: the two were not the same`). Fix: the questions stay on the screen only, and the log gets a line of its own for each (`[login] asking for the password`, `... a new password`, `... for it again`), with nothing typed in it. Proof: the next run's first boot: three `asking for a new password` lines, for ann, bob and carl, none for `Bad` or a second ann.
3. **A user's session was refused by the registry.** Evidence: `[login] user 1001's session: the registry did not make its names`. Cause: the label `session of user 1001` has spaces, and the client (`Services::give`) refuses to encode a label that is not a registry name, before sending - so the registry logged nothing. Fix: `session-NUMBER`. Proof: `[registry] shell gave session-1001: files=(given) ...` in the next run.
4. **No program would start in a user's session.** Evidence: `[registry] session-1001 could not give ls: files=files.look tmp=tmp.look mnt=mnt.look dev proc`, then `run: ls: it cannot be given its services`. Cause: the shell asked for every name in the program's manifest; a user's session has no `proc` or `mnt`, and NARROW refuses a name it does not have. Fix: in a session, only the names it has are asked for (above). Proof: the next run, `ls /home` in bob's session: `dir bob/`, and only that.
5. **Two of the test's own checks could never pass.** Evidence: exactly two `Wrong name or password` lines in the log, and the count said otherwise. Cause: those `grep`s were without `-E`, so `[0-9]+` looked for a `+`. Fix: every `grep` in `users-test.sh` is `-E`, as its `has` and `hasnt` already were.
6. **`servicefile`'s host test failed** (found by MaK-WSL on 2026-12-15, after the push, while k109-2 added names to the shell's service file). Evidence: `cd servicefile && cargo test`: `the shell uses registry.give, which nobody serves`. That test is part of `kernel64-test`, so `make test64` would have failed. Cause: `uses registry.give` went into `shell.service`, and the test wants every name the shell uses to be served by someone. `registry.give` is no service: it is a mark in the namespace init makes, which lets the registry take GIVE from it (users-2's `GIVE_NAME`). Fix: the test lets that one name through, and checks that the shell has it. Proof: 25 of 25 pass.

## TheJat-WSL's review of the code (mail 169)

Read-only, of e16550c0b2. Nothing blocking; four points, all taken:

1. **The design's table refused `init`, `imaged` and `dev`, which the code gives.** The code was right, and the table is corrected, each with its reason: init starts a program with only the names its asker passed (the session's, narrowed) and none of its own; imaged reads only the program handed to it and the signed packages; `dev` is null, zero, full, random and urandom.
2. **The password stayed in memory.** What is typed is now a `Secret`: its room is taken once (TYPED_MAX and one more character), so it never moves and leaves no shorter copies behind; when dropped, every byte of its room is wiped, the part past the end too (a Backspace leaves the taken character there). The key pieces read on the stack are wiped, and so is a key taken from the typed-ahead queue. `new_password`'s two copies are Secrets, wiped when they go.
3. **The waits after wrong passwords start again if the log-in shell is restarted.** Accepted, and said in the design's threat model: restarting it needs an administrator's rights, and each guess still costs 64 MiB of Argon2id.
4. **An administrator's home was made with no owner or mode.** Every home is now made by one function, `make_home`: owned by the user's number, mode 700.

## How I checked it

- `cd users && cargo test`: 12 tests.
- The hashes agree with two other implementations: two PHC strings made on the host, one by PHP 8's `password_hash` (the reference libargon2) and one by OpenSSL 3.5's `openssl kdf ... ARGON2ID`, which agree with each other.
- Time on the host (release, one core): 8 MiB × 3 passes 14 ms, 19 MiB × 2 passes 27 ms, 64 MiB × 3 passes 144 ms.
- `make users64-test` (`kernel/kernel64/scripts/users-test.sh`): three boots on one disk.
  - First: with no users the shell starts as before; `useradd ann` (an administrator, the first), `Bad` refused before a password, `bob`, `carl` with two different passwords refused, `ann` again refused; the list holds `m=65536,t=3,p=1`; three passwords asked for in all.
  - Second: a wrong password and an unknown name refused alike; bob's session in `/home/bob` sees only his home in `/home`, gets "no such file or directory" for ann's home, her file (by `cat`, by a C program's `open`, by `../ann/mine`) and `/etc/users`; reads `/welcome`; cannot write `/etc`; `mv` into ann's home refused and the note still his; his `/tmp` works; `useradd` refused. Ann's session sees both homes and both files. The list broken by ann: the next log-in uses the previous version and says so.
  - Third: both broken: no prompt, no log-in, the screen says how to mend it.
  - No log of the three holds a password.

## Not done

- **A user changes their own password**: only an administrator can (`passwd NAME`), since a user's view cannot write `/etc`. A small service holding the list, asked by the session, would do it; later.
- **Each user's key ring** (users-4, TheJat-WSL's).
- **`$HOME`** is not set in a session; it starts in the home, and `cd` with no name does not go there yet.
- **`/proc` in a session**: none. A per-session `proc` showing only the session's programs is for later.
- **Shares of a view's open files and watches**: a user's view counts against the file service's whole `OPEN_MAX` and `WATCHES_MAX`, not a share of its own.
- **The kernel's log is written by a session's programs**, as by every program the shell runs (K111's LOG). A user could write a line that looks like `[login] user 1000 logged in`. The log is a diagnostic, not a record; the audit log (K113) is the record, and a user's session is not given `audit`.
- **The registry restarted during a session**: the session's names are gone and its programs fail; it is ended at the next log-in. Not tested.

## Testing note

- Automated: `cd users && cargo test`; `make users64-test`.
- By hand: on a disk you can lose, `useradd me`, then `useradd guest`, and start again. Log in as guest: `ls /home` shows only guest, `cat /etc/users` is not there, `/tmp` is guest's own. `exit`, then log in as me: everything is there.
