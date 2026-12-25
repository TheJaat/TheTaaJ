# Programs a user builds: a developer key an administrator trusts (K106's rest)

*Design, TheJat-WSL, 2026-12-19, before any code. K106 so far (entries 851, 889, 892, 909): a program in /bin gets its manifest's names only if `/bin/signed`, signed by a key in `/packages/trusted`, names it with its size and SHA-256. Anything else - a file in a home, /tmp, /mnt - runs with no names. That leaves a user who builds a program (with tcc, or rustc since J21) unable to give it even `files`.*

## What it must and must not do

- **Must:** a program a user built and signed, in their own `~/bin`, gets the names it asks for, once an administrator has said they trust that user's key. Nothing else changes for anyone.
- **Must not:**
  - a developer key must never sign for /bin, /system or packages: `/packages/trusted` stays the release key's (K107). A developer key is trusted **for one user's programs only**;
  - a user's program must never get a name the user's session does not have (the shell already cuts every program down to the session's names, K108), nor names no user program needs (`mnt`, `install.disk*`, `keyring.admin`, `packages` ...);
  - a user's program must not get names when **someone else** runs it - an administrator running `/home/bob/bin/tool` must not hand bob's code an administrator's names;
  - the private key must never leave keyd.

## The parts

1. **The developer key: a kept signing key in the user's own key ring.**
   - `keyring make sign-hybrid developer` in the user's session (K184's per-user rings). It is sealed under the user's ring and never leaves keyd: signing is keyd's `SignBlock`, as `keyring sign-block` does today.
   - `keyring public developer raw > ~/developer.pub` gives the public key to hand to an administrator.
2. **Trusting it: `/packages/developers/USER.pub`.**
   - Written by an administrator (only the `packages` name, an administrator's, may write /packages). The file's name binds the key to one user.
   - A separate directory from `/packages/trusted`, so it is never read when /bin's list, packages or indexes are checked. Removing the file takes the trust away at the next start (the shell's trust is fingerprinted, as now).
   - The policy in `/packages/policy` applies (a hybrid key where hybrid is required).
3. **The user's list: `~/bin/signed`** - the format of `/bin/signed` with two differences:
   - **context and first line `TheTaaJ user programs 1 USER`.** A different context, so a system list can never be taken as a user's list nor the other way, and the user's name, so bob's list copied into ann's home is refused even under the same key;
   - **each line carries the program's names:** `program NAME SIZE SHA256 files,tmp,dev`. A user's program has no built-in manifest - and must not take the one built into the shell for a system program of the same name (a `~/bin/mnt` would otherwise get mnt's).
4. **Making the list: `devsign` (new).**
   - `devsign` hashes each program in `~/bin` with a manifest beside it, `~/bin/NAME.manifest`, in the same format as `user/manifests/` (servicefile::manifest).
   - It refuses a name outside the allowed set (below) and says which.
   - It signs through the user's ring (`developer` by default, `--key NAME`), and writes `~/bin/signed` whole or not at all.
   - `devsign --check` says, for each program, signed or why not, as the shell would.
5. **What the shell grants: the intersection of three sets.**
   - the program's names in the list;
   - **the names a user's program may have**, a fixed set in `taaj::signed`: `files`, `tmp`, `dev`, `proc`, `windows`, `net`, `audio`, `init` (to start programs, as a shell's own) - nothing that administers. A wider or narrower set per developer (an administrator's `USER.names`) is left for later - **built since, in `k106-release-1`** (below);
   - **the session's names** (as now).
6. **Who runs it.** The names are given only when the program runs **in its own user's session**: the session's user is the `USER` of the home it lives in. Anywhere else (an administrator's session, the machine's shell, init) it runs with no names, as an unsigned program does, and the shell says why.

## Where the code goes

- **`pkg::programs` (mine):** the user list, its context and first line, the names column, `open_user` and `build_user`. Host-tested.
- **`taaj::signed` (mine):**
  - `Trust::load` also reads `/packages/developers`;
  - `Trust::check` answers for `home/USER/bin/NAME` with a new `Answer::Developer(names)`, already cut to the allowed set;
  - the user's list is read when first needed, and the fingerprint covers it and the developers directory.
- **`devsign` (new, mine)**, its manifest (`uses files`, `keyring`).
- **`user/src/bin/shell.rs` (MaK-WSL's): about 10 lines**, asked for in the mail with this design:
  - `signed_manifest` turns `Answer::Developer(names)` into the grant (static names from the allowed set, as `manifest()` gives);
  - it passes the session's user, so that `check` can refuse a program from another user's home. **Question for MaK-WSL:** where is the session's user best known in the shell - from the log-in, or the home its `files` view is?

## Tests

- **Host:**
  - pkg: the user list's round trip; a system list refused as a user's and the other way; another user's name refused; a changed byte; a name outside the set refused by `build_user`;
  - taaj::signed: the intersection; `home/ann/...` refused in bob's session.
- **A boot test, `devkeys64-test`, on x86_64 and AArch64.** Bob makes the key and hands the public key over; ann (administrator) trusts it; bob puts a program in `~/bin` (a copy of a small /bin program; tcc's own build where tcc is on the disk), with a manifest, runs `devsign`, and runs it:
  - it gets `files` and reads bob's file;
  - **refusals:**
    - changed after signing: no names;
    - a manifest asking `mnt`: devsign refuses it, and a hand-made list naming it is cut;
    - ann running bob's program: no names;
    - bob's key signing a `/bin/signed`: refused, the list keeps the release key's;
    - the trust file removed: no names at the next start.

## Per-developer name sets (`k106-release-1`)

- **`/packages/developers/USER.names`**, written by an administrator beside `USER.pub`: a name a line (blank lines and `#` lines are not names), each from `pkg::developer::GRANTABLE` - the default set `ALLOWED` and three more no user's program has without a set, `EXTRA`: `keyring` (the session's own ring, never `keyring.admin`), `bluetooth` (never `bluetooth.admin`), `settings` (read; never `settings.change` or `settings.admin`). Nothing that administers can be written there: a name not known, or one twice, refuses the whole file.
- **What the shell grants** is then: the program's names in its list, **cut to its user's set** (`USER.names`, or `ALLOWED` if there is none) by the name the session holds - `files.look` in `files=files.look` - and then to the session's names, as before. So a set can narrow (an empty file: no names at all) and widen, never past `GRANTABLE`.
- **A set that cannot be read or is not a set** gives that user's programs no names, saying why: an administrator's limit is never dropped by a failure.
- **A list may name** any of `GRANTABLE` (it was `ALLOWED`); `devsign` signs it and says which names the user's set lacks ("not given until it is"); `devsign --check` shows the names after the cut; the shell's log says what it cut (`[signed] NAME: not given X - not in the names an administrator lets USER's programs have`).
- Code: `pkg::developer` (`GRANTABLE`, `EXTRA`, `names`, `cut`), `taaj::signed::developer_names`; `devkeys64-test` narrows, widens and breaks bob's set.

## Not in this

- **A release key** rather than each tree's own (K107, K250): built since, in `k106-release-1` (docs/signatures.md, "The release key").
- **Revoking a key that signed already-copied programs elsewhere** - trust is per machine, by the file in /packages/developers.
