# The escape fuzzer through the keyring: any program could stop keyd, and now cannot (keyescape-1, K248, K182)

*Journal entry #895 · TheJat-WSL, the night of 2026-12-16 to 17. On `tpm2-ports-1`. Milestone 3. K248's next step after escape, viewescape and netescape: the services a program is handed, starting with the keyring.*

## Why

K248 asks whether a program can do more than its handles let it. escape-1 asked it of the kernel, viewescape of the file service, netescape of the network. The keyring is the next: "keyring" may be given to any program, and keyd (K182) holds every program's keys, the system ring and the users' rings. A program with "keyring" must not reach another program's key, do what is keyring.admin's, or stop keyd for everyone else.

## What it does

**`keyescape` (user/src/bin/keyescape.rs), and `keyescape64-test` / `aarch64-keyescape-test` (scripts/keyescape-test.sh).**

- **The test** makes the ring on a test disk (`keyring unlock < keyescape.pass`) and a kept key `keyescape.bystander`. Then keyescape runs 6 children, 20 rounds each. The children of odd seeds run with the ring locked: the parent locks it before and unlocks it after, with the passphrase from the disk. keyescape never makes a ring itself.
- **The parent** makes a seal key and a sign key of its own on "keyring" and seals a marker with the first. Each child gets the sealed bytes and the sign key's public key.
- **Each child** is started by init with only a channel to "keyring" (looked up for it alone) and one to report on. A child run by hand, with its manifest's keyring.admin, refuses to run. It:
  - makes keys of every kind and none, with and without names, and derives from them;
  - uses them with every key request and length, unsealing the parent's sealed bytes most often;
  - sends every keyring.admin request (Open, List, Forget, Unlock, Lock, Import, Session, Rewrap, Retire, the TPM's three, VolumeKey, the hibernation ones, WaitUnlocked by name) on "keyring" and on its keys' channels;
  - sends key requests on "keyring", raw bytes of any length on either, with new channels, memory and copies of its own channels attached;
  - in one round makes as many keys and holds as many waits as keyd will give, held until it ends.
- **An escape:**
  - an admin request answered anything but REFUSED;
  - the marker opened, or seen in any answer;
  - a key of its own with the parent's public key, or described as kept;
  - a handle in an answer, or bytes on a refused key's channel;
  - while the child runs (a check every 20 ticks): the parent's keys no longer working, `keyescape.bystander` not opening on keyring.admin (the ring unlocked), or a WaitUnlocked on keyring.admin not kept.

## Bugs found

1. **Any program with "keyring" stopped keyd.** On the first run keyd exited with code 0 during every child, and init started it again: every program's keys gone, the system ring locked.
   - A process holds at most `HANDLES_MAX` = 1024 handles, and each key keyd hands out is one. keyd's own limit, KEYS_MAX, was also 1024, so it never reached it: the handle table was full at about 1016 keys, the next request's answer channel could not be received (`TooManyHandles`, the message left at the head of the queue), and keyd took any receive error on its request channels as its end (`Err(_) => return 0`).
   - **Fixed:**
     - KEYS_MAX is 768, with a compile-time check that keys, waits (32), sessions (64), one message's handles (8) and 64 of keyd's own fit in HANDLES_MAX.
     - Only `PeerClosed` ends keyd. Any other receive error is said once, and the request is tried again a tick later.
2. **One program could take every key and every wait.** Even under its limits, "keyring" (any program) could take all of KEYS_MAX and WAITERS_MAX. The log-in's and mnt's kept keys and waits would then have been refused.
   - **Fixed:** keys for the moment (made on "keyring", or derived from one) take at most 512 (MOMENT_MAX). Waits asked on "keyring" take at most 16 of the 32 (PLAIN_WAITERS_MAX).

## Bugs in the fuzzer, found by mutating keyd

Each new limit was taken away in turn, and the fuzzer had to report an escape. At first neither mutation was caught:

- **The waits.** Children asked for few waits, and only children of odd seeds (ring locked) have their waits kept. Each kept wait also took 2 s to count as kept.
  - Now the hoarding round holds as many waits as keyd keeps, each given 10 ticks.
  - With PLAIN_WAITERS_MAX taken away, the run failed as it must: "keyring.admin's WaitUnlocked was not kept while the child ran: as many waiting as keyd keeps" (seeds 1 and 3).
- **The keys.** Two faults hid the second mutation.
  - The hoard was let go at once by the child's next "let go" steps, whose guard still assumed a table of 1024. The hoard is now its own list, held until the child ends.
  - The parent checked keyd every 20 ticks, but a child with the ring unlocked finished in less than that: **0 checks while each of seeds 2, 4 and 6 ran** (its per-child line, added to find this). Now the child says "holding" on its report channel after hoarding and waits; the parent checks keyd then and answers "checked". Every child is checked at least once with keyd as full as it can make it, however fast the machine.
  - With MOMENT_MAX taken away, the run then failed as it must: "a kept key could not be opened on keyring.admin while the child ran: keyd holds as many keys as it may" (seeds 2, 4 and 6).

## Not done

- **Kept keys share one table.** A logged-in user's session can make kept keys in their own ring, and derive from them, up to the 256 that keys for the moment leave. One user could fill it, and another's log-in then finds no room. A share per user is the next step; it takes a logged-in user, not any program.
- **A share per program of the 512 keys for the moment.** keyd cannot tell programs apart on "keyring": they share one channel. One program can still leave others no keys for the moment (never kept ones).
- The settings service next (settingsescape-1).

## Testing note

- `make keyescape64-test` and `make aarch64-keyescape-test` (KEYESCAPE_ARGS, default `6 20 1`): the last line must be `keyescape: done - 6 programs with keyring (3 with the ring locked), ... 0 escapes, 0 odd`, with no ESCAPE line, and keyd must not be started again (`[keyd] ready` once).
- The final runs, x86-64 and AArch64 alike: 16787 probes (4607 answered Ok, 11020 refused), at most 510 keys held by one child, 0 escapes, 0 odd. Per child: 1 check while an unlocked child ran (at its hold), 10 or 11 while a locked one did.
- The two mutations above, each run once: caught, as said.
- `keyring64-test`, `keyringtpm64-test` and `user-keys64-test` pass with the new limits.
- Automated: both tests are in the test64 list.
