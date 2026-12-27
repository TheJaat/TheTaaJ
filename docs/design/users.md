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
- **Guessing at log-in, and holding a user out:** a wrong password costs a growing wait, per name (below). Anyone at the keyboard can therefore keep a name waiting up to 60 s at a time, the administrator's too. That is accepted: the other way, no wait, lets passwords be guessed as fast as Argon2id runs.
- **A file service that answers for everyone** (TheJat-WSL's review, point 3): a service that holds the root's channel and answers whoever asks it shows the whole disk through its answers. The view covers only what the session opens itself; which services a session is given at all is the table in item 2.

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

**As built (users-1), with TheJat-WSL's review (mail 163):**
- **Opening one:** OPEN with the new flag `open::VIEW` (and DIRECTORY), name `home/NAME`, on the root's read-write channel only: once with WRITE for the session's `files`, once without for `files.look`. From a view, from the read-only root, or from any other directory it is refused, so **a channel's rights only narrow** (point 9). There is no DUP request, and MAP gives bytes to read.
- **The check is on the whole path from the root,** after `names` has dropped doubled and trailing slashes. `.` and `..` sent as names are refused (BadName) before the view looks, so `home/ann/../bob` is never taken for a name in ann's home, whatever a store would do with it.
- **Links (point 2):** the file service never follows a symbolic link. It answers Link with the target, and the client sends the target as a new name, which is checked in turn. A link inside another home, or to a private file, is not there for the view, and neither is its target.
- **Hard links (point 1):** through a view, LINK and RENAME need both names inside the home. A second, writable name for a file the view may only read cannot be made (as Linux's protected_hardlinks). A file the root gave a second name in the home is changed by that name: a view goes by the name used.
- **Not there (point 8):** a path the view does not show is NotFound for every kind of request, CREATE and MKDIR included (not ReadOnly), so its being there is not told.
- **A file once opened is the holder's,** as a Unix descriptor: moved or removed by someone else, it is still theirs to read and write. A directory node's own mode, owner, times and attributes change only inside the home, never for the home or the view's root.
- **LIST** pages among the names the view shows. **QUERY** and **LIVE** find only those. A **watch** hears only of them: a file moved out of sight is Removed for it, one moved into sight is Made, and it is never told where a file went.
- **The hold (K146)** keeps the view's home with each node, watch and live query, so a file service started again does not give back a node that sees everything.
- **CRASH and STALL** (the tests' requests) are refused through a view (NotPermitted). Snapshots, quotas, resize, scrub and trim are answered on the root's two channels only, as before.
- **The private list** is read when the view is opened: a path added later is hidden from the next log-in on. It is read whole. If it cannot be read, or is too long, a new view is refused, and a held one coming back shows only its home (mail 164).
- **A held view** comes back only with a home that is `home/NAME`, its record marked as a view's; anything else is dropped (mail 164).
- **A directory outside the home** says size 0 through a view, so the size of `home` does not count the users (mail 164).
- **Per view, later (users-3):** OPEN_MAX and WATCHES_MAX are the service's, shared by every channel; a session could use them up. Each view gets a share.
- **Case:** the system disk is TaajFS, where names are exact. A view is opened only on a store that says its names are exact (`Store::exact_names`): TaajFS and the memory store. A FAT, NTFS or exFAT volume (`/mnt`) is another service, and is not given to a non-administrator (item 2).
- **(user) What a second user sees outside their home:** the system's files read-only, and other homes and the private files absent (decided 2026-12-15). Not chosen: only their home and the programs, which is closer to a sandbox but leaves out `docs`, `etc` and the rest.

### 2. A session's names (the registry, the `services` lane)

Narrow (request 6) gives a program names that already exist in the registry. A view's channels are new and are not registered. So: **Give (request 8**; 7 is init's Withdraw), a Narrow that also takes handles: the session's `files` and `files.look` are the view's, and every other name is narrowed as the shell narrows today. Only a holder of `registry.give` may send it, and only `login` is given that.

Agreed with TheJat-WSL (mail 163), who writes it (`users-2`): the handles are moved, not copied, and checked to be file channels with the rights Give says. Give cannot hand out `registry.give`. A session's names end with its last program.

Built in `users-2` (TheJat-WSL), host-tested in the `registry` crate:
- **Who may give:** a namespace init made with `registry.give` among its names. That name is never registered, so it is never found or listed. NARROW and GIVE refuse it under any name, so no namespace a client asks for can give.
- **The handles:** at most 7 (a message carries 8, one of them the reply's channel), as many as there are names for them. Each must hold SEND and DUPLICATE and none of RECEIVE, KILL, DEBUG or POWER: the sending end of a channel, not a process or another's messages. A client's copy gets SEND, READ and WRITE of what the giver had.
- **How long they live:** the table holds each under a name of its own ("#N", which no request can name, so init can neither register nor withdraw one). A namespace narrowed from the session (the shell's `ls`) means the same handle. The handle is closed when no namespace means it.
- **A crashed registry:** a session's namespace is kept in the hold with copies of its handles, numbered within it, and made again from there, as narrowed namespaces are since registry-hold-1.
- **The client:** `Services::give`. The handles are always moved, so it is asked once, not again of a registry started anew.

**What a non-administrator's session is given** (point 3). The default is refused: a name not in this table is not given. An administrator gets every name, as the shell today.

| Name | A user's session | Why |
|---|---|---|
| `files`, `files.look` | Its view | Item 1 |
| `tmp`, `tmp.look` | Its own: a view of the tmp service's `home/NAME`, mounted at `/tmp` | cc, make, sh and tcc write there (point 5). The tmp service is served by the same `Nodes`, so a view works there unchanged |
| `names` | Its own namespace | The registry |
| `display`, `windows`, `screen.text` | Given, through its terminal or desktop | Its own output |
| `net`, `audio`, `power.watch`, `settings` | Given | Using the network, sound, the battery's state, reading settings |
| `mnt.look` | Given | Sticks read. A stick to write: an administrator, or later the session that put it in |
| `keyring` | Its own ring (as built, users-4) | keyd's Session: a channel to that user's ring alone, unlocked at the log-in, locked when the session ends |
| `proc` | Refused until it has a per-session view | It shows every program, login's and the administrator's |
| `keys` | Refused | The keyboard itself: another session's typing, a password among it. The terminal gives the session its keys |
| `init` | Given (as built, users-3) | Starting the session's own programs. init gives a program it starts only the names its asker passed - the session's, already narrowed - and none of init's own (`init.rs`, the start request's handles); a program started stopped is the asker's to debug, no one else's. Not `init.services` or `init.power` |
| `imaged` | Given (as built, users-3) | libc's posix_spawn asks it for a program with shared libraries (K216). It reads only the program handed to it and the signed packages' `/system/lib`, and holds no files |
| `dev` | Given (as built, users-3) | Only null, zero, full, random and urandom (J65's `dev`): nothing of the machine's, nothing kept |
| `settings.change` | Given at the console, not over SSH (the user's decision of 2026-12-22, user-settings-1; refused before) | The ordinary settings - power (lid, button, low battery), volume, time zone, the terminal's and the desktop's own - changed by the person at the machine, as on Windows and Linux desktops. The guarded ones (`ssh.`, settings-guard-1; `user.` and `audio.machine-volume`, K237) are refused on this channel. Not over SSH: someone away from the PC does not change how it behaves for whoever is at it (U3). The volume is each user's (K237, small-audio-1): the log-in keeps the machine's as `audio.machine-volume` while a session has its own, `user.NUMBER.volume`, and marks the session open (`audio.machine-volume-user`) so one that never ended - a crash, the power - is ended at the next log-in; it writes these on settings.admin |
| `packages` | Given, read-only (the user's decision of 2026-12-22, users-system-1; refused before) | /system: the signed packages in use, served read-only by packagefs - libc.so and, with libc-dev, the C library's headers and libc.a, which a user's compiler needs (M4: a developer logs in over SSH and builds). Nothing in it can be changed through it; installing stays `pkg`'s, an administrator's |
| `init.services`, `init.power`, `system`, `system.debug`, `trace`, `trace.symbols` | Refused | Starting and stopping services is an escalation; debugging and tracing read other programs |
| `mnt`, `disk.look`, `nic`, `net.admin`, `install.disk*`, `boot.disk`, `swap`, `screen.mode`, `bluetooth`, `settings.admin`, `audit`, `keyring.admin` | Refused | The machine's own: an administrator's. `settings.admin` (settings-guard-1) changes the guarded settings - `ssh.admins` - and is in `taaj::session::ADMIN_ONLY`, which neither `USER_NAMES` nor `REMOTE_NAMES` may hold (a const assertion) |
| `query`, `index`, `names-tree` (pkgfs lane, TheJat-WSL's) | Filtered by the asker's view, or one per session | They answer from the whole disk |

`proc`, `system.debug` and `service` are MaK-WSL's to give per session later; `query`/`index`/`names` and keyd are TheJat-WSL's.

### 3. `login`, a new service (MaK-WSL)

**As built (users-3):** not a new service, but the first terminal's shell, which init starts with every name already. It is the log-in only once a user was made, so nothing changes before. The list's line is `NAME:NUMBER:ROLE:HASH`, the hash in the PHC string form; the home is always `home/NAME`, not kept in the line, so an edit cannot point a user at another directory. The rules are the `users` crate's, host-tested. `useradd`, `userdel`, `passwd` and `users` are the shell's, for an administrator. So is `sshkey list|add|remove NAME` (logind-1, K185): the keys a user may log in with over SSH, in `/etc/ssh/authorized/NAME`, hidden from views by `/etc/private`; `userdel` takes them out. A user who is not one changes their password through an administrator for now: their view cannot write `/etc`.


- `/etc/users`, one line a user: name, number (TaajFS's owner field, J76), home, `admin` or not, and the password's Argon2id hash with its parameters and salt. It is the `keyring` crate's Argon2id. `useradd` writes 64 MiB and 3 passes, above OWASP's floor of 19 MiB and 2 (point 7; keyd's unlock stays at 8 MiB, another thing). Each line keeps its own parameters, and a log-in on an older line writes it again with the newer ones. The file is in `/etc/private`, so it is absent from every view. Only `login` and administrators read it.
- An unknown name runs Argon2id too, against a fixed hash, so the time taken does not tell which names exist (point 6).
- The waits after wrong passwords are kept in the log-in's memory only (TheJat-WSL's review of users-3, point 3): a log-in shell that is ended and started again starts its waits again. Ending it needs `init.services` or a SIGTERM from a process allowed one: an administrator's. Each guess still costs 64 MiB of Argon2id.
- **A broken user list fails closed (point 4):** the first `useradd` also writes `/etc/users.made`, and every change keeps the previous list as `/etc/users.old` (as Unix's `/etc/passwd-`). If the mark is there and neither list can be read and parsed, the PC never starts into a shell with everything: login says the user list is damaged, and how to recover it (the recovery entry of the boot menu, K134). Someone with the disk in another machine can remove the mark as well. That is K109's to stop, as the threat model says.
- It asks for a name and a password on the terminal. The password is hidden with termios (J85, done), and is never in an argument or the system log.
- A wrong password: refused, then a wait that grows (1, 2, 4 s ... 60 s), per name. This is keyd's rule.
- A right one: login opens the view (OPEN_VIEW), makes the names (Give), and starts the user's shell with them. Files it makes are owned by the user's number. Then it **unlocks the user's key ring** with the same password, which was the user's decision earlier ("the hibernate key is the key ring, unlocked at login"). A ring per user is item 4.
- `passwd` (changing one's own password) and `useradd` / `userdel` (administrators): programs that ask login, which alone writes `/etc/users`. From users-4, `passwd` wraps the user's key ring again under the new password in the same step, or the ring would be lost.
- **Administrators** get what the shell gets today: the root's channels and every name. **(user)** The first user made is an administrator (decided 2026-12-15). From k184-rest-3, an administrator's home is sealed with their own key, as a user's is. So a second administrator cannot read it through the files, and an administrator whose key ring cannot be opened cannot read their own home: it fails closed. They can still repair the machine from outside it.
- The terminal and the desktop: a log-in screen in the terminal first (the shell's place). The desktop's own screen comes after, as K125's trusted path.

### 4. A key ring per user (keyd, the `crypto` lane; later step)

Kept keys' names get owners: a user's session is given a "keyring" channel that sees only that user's keys. Not in the first step: until then, keyd's one ring is unlocked by the first administrator's login.

**As built (users-4):**
- **Where:** each user's ring is in `/var/keys/users/NUMBER`, beside the system's in `/var/keys` (the `keyring` crate's `Ring::of_user`). The same rules hold for both: names, the 200 kept keys, a missing ring file never made again over kept keys.
- **Ring file version 2:** the master key is random, and the ring's file holds it sealed under Argon2id's key for the password, bound to the ring's directory. A password changed is one write of that file (`Ring::rewrap`), with every kept key left as it is. Version 1 rings (the system's so far) are still read, and a rewrap makes one version 2 with the same master key. Every ring made from now on is version 2.
- **keyd, protocol keyring 3** (keyring.admin's, the log-in's):
  - **`Session`** unlocks, or makes, a user's ring with their password and returns a channel that is "keyring" for that user's ring alone. On it, Make with a name, Open, List, Forget, Import, State and WaitUnlocked work; Unlock, Lock and Hibernate are refused. A wrong password backs off per user, as Unlock's backoff does. The ring is locked, and every channel to a key from it closed, when the last channel to it is let go of.
  - **`Rewrap`** follows a password change while the ring is unlocked.
  - **`Retire`** renames the ring's directory `NUMBER.retired` (one kept), rather than deleting it.
- **The log-in:** a non-administrator's password, once checked, opens their ring before it is wiped. The channel goes, send only, into their session's names as `keyring` (Give).
  - `passwd NAME` rewraps their ring if they're logged in. If not (an administrator's reset, the old password unknown), it sets the ring aside, so their next log-in makes a new one, and the administrator is told.
  - `userdel` sets the ring aside, as it keeps the home.
- **Not done:**
  - an administrator's own ring as their session's `keyring`: Grant::Shell takes no handles, and an administrator has keyring.admin, the system's ring. Their ring itself is unlocked at their log-in (k184-rest-3) and held open by the log-in through their session (k220-k245-1): their files' key and their hibernation image's seal come from it;
  - a user changing their own password (their view can't write `/etc`, as in users-3);
  - a retired ring opened again: by hand, renaming it back, with the old password.

### 5. Before any user exists

**(user)** As today (decided 2026-12-15). With no `/etc/users` the PC starts into the shell with everything, as every test and run disk expects. `useradd` makes the first user, an administrator, and from the next start there is a log-in. The other choice is a first start that asks for a user before anything else, as Windows and macOS do. That is safer, and it changes every test.

## Steps

1. **`users-1`** (fileserver, fs): OPEN_VIEW and the view's rules, host-tested in `fileserver` with every request kind; nothing uses it yet. **Built.**
2. **`users-2`** (registry, TheJat-WSL): Give; host tests; `registry.give`. **Built** (request 8).
3. **`users-3`** (login, shell, `useradd`, `passwd`): `/etc/users`, the log-in on the terminal, two users in `users64-test`. Each sees only their home, by every way in: `ls`, `cat`, a C program's `open`, `openat` with `..`, a watch, a MAP, a rename.
4. **`users-4`** (keyd): a ring per user, unlocked at log-in. **Built** (keyring 3: Session, Rewrap, Retire).
5. Then K109 (the system disk encrypted, its key from the log-in) and K184's per-user keys.

## Alternatives

| | Chosen | Not chosen |
|---|---|---|
| Where the limit is | The file service (a view) | The client's mounts (J62): a program could leave them |
| Who a user is | What their session is given | A user id checked in the kernel (K108's row: none) |
| A view | Rules in `Nodes` on the one file service | A second "view" service in front of fs: every request through two services, and opened files' channels would be its own |
| Passwords | Argon2id, keyd's parameters | PBKDF2, bcrypt: weaker against GPUs; Argon2id is already here (K182) |
| Before any user | No log-in, as today **(user)** | A user made at first start |
