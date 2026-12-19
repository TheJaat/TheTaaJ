# K184's leftovers, part 3: an administrator's own key (k184-rest-3)

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On `k184-rest-2` merged into mak-1222 4ff06cb1b (bc8e23040). TheKernel is f451694, which is 7172015 with k184-rest-1's 9e38b84 merged in, plus e6f76fa (the test). Changed: login.rs, which is MaK-WSL's file: the user's yes was given in mailbox 439, and the diff was reviewed by MaK-WSL, who said yes to it as it is (mailbox 450). Also user-keys-test.sh, which is mine (k184-2).*

## Why

K184's last open point: an administrator's files were sealed with the disk's key only. A user's home has been sealed with a key from their own key ring since k184-2 (entry 890). An administrator was left out (`user_ring` returned `None` for one), so their home was readable by anyone holding the disk's key. That includes anyone who could start a program with the file service's root.

## What changed

All of it is in `user/src/bin/shell/login.rs`, 29 lines:
- **`user_ring`:** the early `if user.admin { return None; }` is gone. An administrator's ring is unlocked at log-in, or made at the first one, through Session, as for any user.
- **Their files' key:** the Welcome path already gives the files' key to fs with the session's hold (`user_key_give`) whenever a ring was opened, and takes it back after the session (`user_key_take`). An administrator now goes through it too.
- **The ring channel itself is still not given to their session.** The session keeps `Grant::Shell`: every name, `keyring.admin` among them, and no room for one more. The ring is closed where it was closed before, with a comment saying why.
- **`home_keyed(home, number)`:** the `admin` parameter is dropped. A new administrator's home is sealed with their key at `useradd --admin` and at their first log-in, as a user's is. A home that already exists is left as it is, as before.
- `userdel` already retires any user's ring, an administrator's too: unchanged.

## What this means for administrators (MaK-WSL's notes, mailbox 450)

1. **An administrator whose ring cannot be opened** (keyd down, a broken ring) still logs in with every system name, but cannot read their own sealed home. It fails closed, the same as a user. An administrator repairing a broken machine still can, from outside their home.
2. **Two administrators:** ann's home, sealed with ann's key, is now unreadable to a second administrator too, through the files (the disk's key does not open it either). That is K184's model, but it changes what administrators could do before (read each other's homes). docs/design/users.md says so now.

## Bugs

- **None found in the change.** MaK-WSL read the diff against mak-1222's login.rs and found nothing else that reads the old exclusion.
- **The test said the opposite before:** user-keys-test.sh checked that ann's home (an administrator's) was *not* keyed. It now checks that it is (below).

## Not done

- **Two administrators each starting the file chooser in their own home** (chooser-admin-1's option a, MaK-WSL's 451): a follow-up of theirs, to be agreed.
- Existing administrators' homes are not re-sealed: a home made before this change keeps the disk's key, as an existing user's home did at k184-2.

## Testing note

- **Build:** `cargo build --bin shell` with no warnings.
- **Boots on 85bb829ae (TheKernel e6f76fa), x86_64 under KVM, all passed:**
  - **user-keys64-test**, extended. ann (an administrator) now has:
    - her home sealed with her own key at `useradd`;
    - her ring made at her first log-in;
    - her files' key given and loaded;
    - a note she writes in her home read back;
    - on the host, the disk's own key opens neither her note nor bob's, and her words are not on the disk as written.

    bob's checks are as before.
  - **users64-test**
  - **boot64-test**
- **Not run:** AArch64 (user-keys-test is the PC's only: docs/tier1-tests.md); `make test64` (full-1222 runs it).
- **Checks:** ready-check, journal-check and lanes-check passed on the tree.
