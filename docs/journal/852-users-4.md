# A key ring per user (users-4: K108's fourth step)

*Journal entry #852 · TheJat-WSL, 2026-12-15. On `k109-2`. Milestone 3. The design: `docs/design/users.md`, section 4.*

## Why

keyd kept one ring, the system's, and only keyring.admin reached its kept keys: a program given "keyring" could otherwise open another's key by its name. So a user's session got no "keyring" at all (users-3's table: refused until users-4). A user who wants a key kept, to seal their notes or sign their packages, had nowhere to keep it.

## What is new

- **Rings have directories** (`keyring/src/lib.rs`). `Ring::new()` is the system's, in `var/keys`; `Ring::of_user(NUMBER)` is a user's, in `var/keys/users/NUMBER`. `Storage::list` takes the directory. Kept keys, names and limits are as before, in each.
- **Ring file version 2.** Version 1's master key *is* Argon2id over the passphrase: a new passphrase would mean every kept key sealed again, up to 200 files, with a cut anywhere between them. Version 2's master key is random. The ring's file holds it sealed (keyring's seal: HKDF, then ChaCha20-Poly1305) under Argon2id's key for the passphrase, bound to the ring's directory.
  - A new passphrase is one write of that small file (`Ring::rewrap`), every kept key untouched.
  - A version 1 ring still opens. Rewrapped, it becomes version 2 with the same master key, so its kept keys and the hibernation key are as they were.
  - Every new ring is version 2.
- **keyd, protocol keyring 3** (`idl/keyring.idl`, `user/src/bin/keyd.rs`), three requests on keyring.admin:
  - **Session 25** (a user's number and password, and a channel): their ring is unlocked, or made at their first log-in (MADE). The channel becomes "keyring" for that ring alone. On it, Make with a name, Open, List, Forget, Import, State and WaitUnlocked are about the user's ring. Unlock, Lock, Hibernate and the admin requests are refused, as is anything about the system's ring or another user's.
    - A wrong password backs off per user, as Unlock does.
    - While any channel to the ring is held, it stays unlocked. When the last is let go of (the session ended, the registry let go of its names), it is locked, every channel to a key from it is closed, and its waiters are let go.
  - **Rewrap 26:** a user's ring wrapped under their new password. Only while keyd holds it unlocked; otherwise LOCKED, or NO_SUCH if they have none.
  - **Retire 27:** a user's sessions and keys closed, and their directory renamed `NUMBER.retired`, replacing an older one. Never deleted.
- **Kept keys say which ring they came from** (`Origin`): the system's Lock closes only the system's, and a user's ring locked closes only theirs.
- **The log-in** (`user/src/bin/shell/login.rs`, MaK-WSL's file, changed with their agreement):
  - A non-administrator's password, once checked, opens their ring through Session before it is wiped. The channel's send-only copy goes into the session's names as `keyring` (users-2's Give).
  - `passwd NAME`: Rewrap if they're logged in. If not (an administrator's reset), Retire, since a ring the new password can't open would refuse every log-in's session; the administrator is told, and the next log-in makes a new ring.
  - `userdel`: Retire, as the home is kept.
- **The `keyring` program** takes keyring.admin if it has it, and a session's "keyring" if not (its manifest says both). In a user's session, `keyring make seal notes` and `keyring list` work on their own ring.
- **The client:** `Keyring::session`, `rewrap`, `retire` and `into_channel` (`user/src/keyring.rs`). The messages holding passwords are wiped.

## Tests

- **On the host, the `keyring` crate:** 24 tests with the audited suite (22 without), 3 new.
  - a version 1 ring opens, and rewrapping makes it version 2 with the same keys and hibernation key; the old passphrase is then refused;
  - rewrapping writes only the ring's file, is refused while locked or out of range, and a failed write leaves the old password the ring's;
  - each user has a ring of their own: separate lists, the same name in two rings is two keys, a key file or a ring file copied into another's directory doesn't open there, and locking one leaves the others.

  The tests that read the ring file's bytes now read version 2's, and the check test builds a version 1 ring itself.
- **`protocols`:** 47 tests. Session, Rewrap and Retire are read back as written, with their numbers and handles. `make idl-check` passed.
- **`users64-test`** (`kernel/kernel64/scripts/users-test.sh`), new steps in the second boot:
  - bob's ring is made at his log-in; he keeps a key and lists it; his `keyring lock` is refused;
  - his ring is locked when he logs out and unlocked at his next log-in, with the key still listed;
  - ann's session never lists it;
  - ann's `passwd bob`, while he's out, sets his ring aside;
  - no password is in any log.

## Not done

- **An administrator's own ring:** their session is Grant::Shell, every name and no handles, and they have keyring.admin, the system's ring.
- **A user changing their own password:** their view can't write `/etc`, as in users-3.
- **A retired ring opened again:** by hand, renaming it back, with the old password.
- **keyd answers nothing while Argon2id runs** (8 MiB, 3 passes): a log-in's Session waits behind another's, as Unlock did.

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.
