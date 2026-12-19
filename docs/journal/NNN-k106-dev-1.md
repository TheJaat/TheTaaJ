# K106's rest: programs a user builds, signed with a developer key an administrator trusts for that user alone (k106-dev-1)

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On mak-1222 (7017f0010); TheKernel unchanged. The design came first (docs/design/developer-programs.md, mailbox 323); MaK-WSL said yes (441). The shell's lines are MaK-WSL's file, written here at their asking and sent them as a diff.*

## Why

Until now a program got its manifest's names only if it was in /bin or /system and signed by a key in /packages/trusted. A program a user built (with tcc, or rustc since J21) ran from their home with no names at all, so it could not even read a file. And signing it with the system's keys would have let a user's key sign for /bin.

## What changed

**A user's list, `~/bin/signed`** (pkg::developer, new):
- **Format:** the first line is `TheTaaJ user programs 1 USER`, then `program NAME SIZE SHA256 USES` per program, then a signature block under the context `TheTaaJ user programs 1`.
  - **The context differs from /bin's list,** so neither list can pass for the other. Host tests check both ways.
  - **The user's name is in the signed text,** so bob's list copied into ann's home is refused.
- **The names (USES) are per program:** `files=files.look` is `uses files from files.look`.
  - A user's program never takes the built-in manifest of a system program of the same name. Without this, a `~/bin/mnt` would get mnt's names.
  - Both sides must be in a fixed set that administers nothing: audio, dev, files, files.look, init, net, proc, tmp, tmp.look, windows.
- **The user-name rule** is the users crate's, written again here so that pkg needs no other crate.

**Trust: `/packages/developers/USER.pub`.**
- An administrator writes it; a user's view of /packages is read only.
- It is checked against that user's list and nothing else: it is never one of /packages/trusted's keys, so a developer key signs nothing for /bin, /system or packages.
- Removing the file takes the trust away at the next start.
- The disk's policy applies (a hybrid key where hybrid is required).

**`taaj::signed::developer` and `session_user`.**
- `developer` checks `home/USER/bin/NAME` in this order:
  1. it runs in USER's own session;
  2. a key is trusted for USER;
  3. the list is signed by it, is USER's, and names the program with this size;
  4. the image, sealed first, has the list's SHA-256.
  It answers the program's names, or why not.
- **Whose session it is** comes from the file service: `session_user` is the one home the session's view lists under /home. A user's view holds their own home and no other, bound by the log-in, so nothing the session carries (an environment, a directory, a nested shell) can change it.
- An administrator's session and the machine's are no user's (`session_has` is None there), as MaK-WSL pointed out. So an administrator running `/home/bob/bin/tool` gives bob's code none of an administrator's names.

**The shell** (MaK-WSL's shell.rs, 18 lines in `signed_manifest`):
- before the /bin check, it asks `developer`;
- a program in a home's bin gets its own signed names, then cut to the session's names, as every program is;
- or it gets none, with the reason said on the screen and in the log;
- with no key trusted at all (Trust::NoKeys), nothing is checked, as before K106.

**`devsign`** (new):
- It signs each program in `~/bin` that has `NAME.manifest` beside it, using the session's own key ring (`developer` by default; `keyring make sign-hybrid developer`). keyd signs the list's SHA-256 (SignBlock); the private key never leaves it.
- A manifest asking for a name outside the set is refused with the set named, and nothing is written.
- It checks the signed list against the key before writing it, then writes it to `signed.new` and renames that over `signed`.
- `devsign --check` says, per program, what the shell's check would say.

## Bugs

- **Found by the boot test:** devsign listed `home` from the directory it was started in, which is `/home/bob`, so it looked in `/home/bob/home`. It now takes every name from the root.
- **Found by the AArch64 boot:** the AArch64 serial typer has no long wait for the log-in's prompts, so the test cannot log in there. No AArch64 test logs users in (users64, user-keys64 and crypt-root64 are the PC's only). devkeys64-test is the PC's only too. The check is the same code on both architectures, and devsign is built and on the disk in the AArch64 boots.
- **Found in self-review:** the first rule for user names refused a leading `_`, which useradd allows. A user named `_build` could then have made no list. It is now the users crate's rule, with a test.

## Testing note

- **Host, pkg 79** (7 new, two mutation-checked: dropping the user check, or letting any name through, each fails a test):
  - the list's round trip, with both kinds of key;
  - the ring's SignBlock gives the same block as a signer given the digest;
  - refused: another user's list, another key, a changed byte, a system list taken as a user's and the other way, the system context on a user's text, Ed25519 alone where the policy wants hybrid, too big;
  - names that administer refused in `uses`, `new` and `parse`, and a name twice; one spelling per list;
  - user names as useradd's.
- **devkeys64-test** (new, two boots):
  - bob's key ring makes a developer key, and his copy of cat in `~/bin` is signed by devsign;
  - **refusals, each in devsign --check and in the shell's own start:**
    - untrusted: no names, the file not read;
    - changed after signing: no names;
    - run by ann, an administrator: "bob's own program, run outside bob's session", the file not read;
    - after ann removes the trust: no names;
  - once ann trusts the key, in bob's session: the program reads bob's file;
  - a manifest asking for mnt is refused, and nothing is written;
  - bob's copy into /packages/developers is refused as read only;
  - on the host: the list is bob's, names mycat with `files=files.look`, not the refused program, and the trust file is gone.
- **Also run at the head:** signcheck64-test (/bin's list, unchanged), users64-test, boot64-test (DISK_PROGRAMS changed), aarch64-keyring-test (the AArch64 build with devsign).
- **Not tested on a machine:** a program built on TheTaaJ by tcc or rustc. A copy of cat stands in for it, since the check is about the bytes, not who made them.
