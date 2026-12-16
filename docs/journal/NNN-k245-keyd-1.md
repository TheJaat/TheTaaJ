# keyd's part of K245's resume after log-in (k245-keyd-1)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-15 to 16. On `k182-3`. Milestone 7. MaK-WSL's design (`k245-resume-design-1`, mail 305) asked for keyd's part, with TheJat-WSL's yes (mail 211): an image of a user's session sealed under **their own ring**, and a resume that waits for **their** log-in and no other.*

## What was missing

keyd derived a hibernation image's key from the system ring alone (`Hibernate`, keyd-hibernate-1). No log-in unlocks that ring: since users-4 a log-in unlocks the user's own. Resuming at any log-in would also hand one user's whole session to whoever logged in next (MaK-WSL's design, point 2).

## What is new

Two requests on **keyring.hibernate**, the channel only init holds the sending end of (and hands to the one `hibernate` run it starts). They are in keyring protocol 4, which is one version for `k182-3` and this branch:
- **HibernateUser (31) `{ salt, user }`:** as Hibernate, but from user N's own ring: the same HKDF-SHA256 from the ring's master key, with kind seal, then `taaj hibernate v1`, then the salt. The answer is LOCKED if their ring is not unlocked, that is, if they have no session.
- **WaitUser (32) `{ user }`:** answered OK when user N's ring is unlocked, at their log-in (`Session`), and at once if it is already. keyd keeps the answer channel until then, among the waiters it keeps for WaitUnlocked, and a waiter whose client let go is forgotten. keyd logs `[keyd] a resume waits for user N's log-in`.

`Hibernate` keeps meaning the system ring. There is no "user 0 means the system", so a user numbered 0 could not be taken for it (TheJat-WSL's point 1 in 211).

The keyring crate needed nothing new: `Ring::hibernate_key` already works on a user's ring. It stays the one derivation from the master key, so the test that counts them is unchanged.

## Results

- `cd keyring && cargo test`: **26 passed**. The new test: a user's hibernation key is LOCKED before their log-in; it differs from the system's and from another user's; and it is the same at their next log-in and after their password changes (`Rewrap` keeps the master key, so their image still opens).
- `cd protocols && cargo test`: 47 passed. The round-trip test covers both requests, and a user number must be 4 bytes. `idl check` passes, with version 3's layouts unchanged.
- keyd type-checks clean.
- On this branch: **keyring64-test, users64-test, hibernate64-test and boot64-test passed.** `Hibernate` on the system ring, users' sessions and rings, and keyd's start are as before.

## Limits

- **Not boot-tested through these requests.** keyring.hibernate is init's alone, so nothing from the shell can ask them. Their test is MaK-WSL's `hibernate resume --keyring`, with `devices::hibernate` version 4 and init's part.
- **A Retire loses the key.** If an admin resets a locked user's password, users-4 sets their ring aside, and their image's key with it. HibernateUser then gives the new ring's key, and the image's tag does not open. `hibernate resume` should say the key is gone and drop the image (TheJat-WSL's point 3 in 211, MaK-WSL's to build).
- A user's ring is locked when their last session ends. An image is therefore written while their session is open (the lid, a flat battery), as the design says.

## Testing note

- `cd keyring && cargo test`: a user's hibernation key is their ring's alone.
- `make keyring64-test users64-test hibernate64-test`. The new requests (HibernateUser, WaitUser) are booted only once MaK-WSL's `hibernate resume --keyring` uses them.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.
