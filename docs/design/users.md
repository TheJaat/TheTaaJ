# Users and login (K108): the design

*Written on MaK-WSL, 2026-12-15, before any code (branch `users-1`). Milestone 3. Status: for TheJat-WSL's review (the `files`, `services` and `crypto` lanes are touched). The user's three decisions, marked **(user)**, were made on 2026-12-15: each the default.*

## What it is for

Milestone 3 asks: "Log in as two users: each sees only their own home." Today there is one person. The shell holds every service by name, and whatever it starts gets the whole disk.

TheTaaJ has no user ids in the kernel and wants none (K108's row): a user is **what their session is given**. That is a set of capabilities: the files they may reach, and the services they may ask.

## The threat model

**Protected:** one user's files from another user's programs, on a running system. That covers reading, changing and listing, and also names: another user's home is not even listed.

**Not protected:**
- **The disk, taken out:** that is K109 (the system disk encrypted) and K184 (per-user keys, later).
- **An administrator** (below): they have everything, as root does.
- **A program the user runs:** it has the user's capabilities, as any program run by a Unix user has theirs. Narrowing a program further is J63's sandbox and K106's manifests, not this.

## Why the file service must enforce it

A view built from mounts (J62) is in the program's own memory. A program that holds the root's channel can send `home/other/notes` on it whatever its view says. So a user is never given the root's channel. They are given a channel the **file service** confines: a *view*.

## The pieces

### 1. Views, in the file service (`fileserver`, the `files` lane)

A new request on the root's read-write channel only: **OPEN_VIEW(home)**. It answers with two channels, as `files` and `files.look` are today: one that may change files and one that only reads.

On a view's channels:

| Path | Read | Change |
|---|---|---|
| `home/NAME/...`, the user's own | yes | yes (the `files` channel) |
| `home` itself | lists only `NAME` | no |
| `home/OTHER/...` | NotFound, as if it were not there | no |
| a path in `/etc/private` (one per line: `etc/users`, `var/keys`, `etc/mnt/key`, ...) | NotFound | no |
| everything else (`bin`, `etc`, `docs`, `system`, ...) | yes | no: ReadOnly |

- Kept in `Nodes`, beside each node's access: a node opened through a view keeps the view. A file opened from it, and a directory below it, can reach no more than the view does. `..` already cannot leave a channel's directory (entry 115).
- Watches, live queries and MAP through a view: the same check, at the paths they report.
- **(user) What a second user sees outside their home:** the system's files read-only, and other homes and the private files absent (decided 2026-12-15). Not chosen: only their home and the programs, which is closer to a sandbox but leaves out `docs`, `etc` and the rest.

### 2. A session's names (the registry, the `services` lane)

Narrow (request 6) gives a program names that already exist in the registry. A view's channels are new and are not registered. So: **Give (request 7)**, a Narrow that also takes handles: the session's `files` and `files.look` are the view's, and every other name is narrowed as the shell narrows today. Only a holder of `registry.give` may send it, and only `login` is given that.

### 3. `login`, a new service (MaK-WSL)

- `/etc/users`, one line a user: name, number (TaajFS's owner field, J76), home, `admin` or not, and the password's Argon2id hash with its parameters and salt. It is the `keyring` crate's Argon2id, at 8 MiB and 3 passes (keyd's). The file is in `/etc/private`, so it is absent from every view. Only `login` and administrators read it.
- It asks for a name and a password on the terminal. The password is hidden with termios (J85, done), and is never in an argument or the system log.
- A wrong password: refused, then a wait that grows (1, 2, 4 s ... 60 s), per name. This is keyd's rule.
- A right one: login opens the view (OPEN_VIEW), makes the names (Give), and starts the user's shell with them. Files it makes are owned by the user's number. Then it **unlocks the user's key ring** with the same password, which was the user's decision earlier ("the hibernate key is the key ring, unlocked at login"). A ring per user is item 4.
- `passwd` (changing one's own password) and `useradd` / `userdel` (administrators): programs that ask login, which alone writes `/etc/users`.
- **Administrators** get what the shell gets today: the root's channels and every name. **(user)** The first user made is an administrator (decided 2026-12-15).
- The terminal and the desktop: a log-in screen in the terminal first (the shell's place). The desktop's own screen comes after, as K125's trusted path.

### 4. A key ring per user (keyd, the `crypto` lane; later step)

Kept keys' names get owners: a user's session is given a "keyring" channel that sees only that user's keys. Not in the first step: until then, keyd's one ring is unlocked by the first administrator's login.

### 5. Before any user exists

**(user)** As today (decided 2026-12-15). With no `/etc/users` the PC starts into the shell with everything, as every test and run disk expects. `useradd` makes the first user, an administrator, and from the next start there is a log-in. The other choice is a first start that asks for a user before anything else, as Windows and macOS do. That is safer, and it changes every test.

## Steps

1. **`users-1`** (fileserver, fs): OPEN_VIEW and the view's rules, host-tested in `fileserver` with every request kind; nothing uses it yet.
2. **`users-2`** (registry): Give; host tests; `registry.give`.
3. **`users-3`** (login, shell, `useradd`, `passwd`): `/etc/users`, the log-in on the terminal, two users in `users64-test`. Each sees only their home, by every way in: `ls`, `cat`, a C program's `open`, `openat` with `..`, a watch, a MAP, a rename.
4. **`users-4`** (keyd): a ring per user, unlocked at log-in.
5. Then K109 (the system disk encrypted, its key from the log-in) and K184's per-user keys.

## Alternatives

| | Chosen | Not chosen |
|---|---|---|
| Where the limit is | The file service (a view) | The client's mounts (J62): a program could leave them |
| Who a user is | What their session is given | A user id checked in the kernel (K108's row: none) |
| A view | Rules in `Nodes` on the one file service | A second "view" service in front of fs: every request through two services, and opened files' channels would be its own |
| Passwords | Argon2id, keyd's parameters | PBKDF2, bcrypt: weaker against GPUs; Argon2id is already here (K182) |
| Before any user | No log-in, as today **(user)** | A user made at first start |
