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

## How I checked it

- `cd users && cargo test`: 12 tests.
- The hashes agree with two other implementations: two PHC strings made on the host, one by PHP 8's `password_hash` (the reference libargon2) and one by OpenSSL 3.5's `openssl kdf ... ARGON2ID`, which agree with each other.
- Time on the host (release, one core): 8 MiB × 3 passes 14 ms, 19 MiB × 2 passes 27 ms, 64 MiB × 3 passes 144 ms.

## Testing note

- Automated: `cd users && cargo test`; `make users64-test`.
- By hand: on a disk you can lose, `useradd me`, then `useradd guest`, and start again. Log in as guest: `ls /home` shows only guest, `cat /etc/users` is not there, `/tmp` is guest's own. `exit`, then log in as me: everything is there.
