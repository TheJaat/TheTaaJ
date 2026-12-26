# keyd-lock-1 (K125, K245's ring): the user's key ring locks with the screen, and opens with the lock's password

*Journal entry · TheJat-WSL, 2026-12-25. On `keyd-lock-1`, stacked on MaK-WSL's `k125-lock-1` (TheTaaJ db856bee2, TheKernel 1b5f5bff), as MaK-WSL asked in mail 595. TheTaaJ: `keyd` (Lock on a session's channel), `gui::trusted::RingLock`, `gui::protocol::CHECK_LOCKED`, `idl/window.idl` (CheckLocked), `idl/keyring.idl` (Lock's and Session's words only), the display, init's shell's log-in (`shell/login.rs`), `keyring wait`, K125's row. TheKernel: `chooser-test.sh`, `users-test.sh`.*

## What was there first (step 0)

- K125's row and journal NNN-k125-lock-1: the screen lock opens with the session's user's password, checked by the log-in over a checker channel. That entry's "What is still missing" lists this item: "Locking the keyring at lock-and-suspend: a new keyd request, TheJat-WSL's (mail 457)". It also leaves CheckAsk's `secret` marker to k218-wifi-2.
- No branch named for this work (`git branch -r | grep -i -E 'keyd-lock|ring-lock'`: none). keyd's journals (888 k245-keyd-1, 1207 kernel-keyring-1, 1265 bt-keyring-1, users-4's design): a user's ring is unlocked by Session (25) and locked only when the last channel to it closes. On a session's channel Lock was refused, and nothing locked a ring while its session lived.
- `git log origin/k218-wifi-2 -- tools/idl`: the `secret` marker is 8ca49e375 there, not on this base.

## Design

### Who says the screen locked: CHECK_LOCKED on the checker

The display alone knows when the screen locks (Super+L, Ctrl+Alt+L, the idle lock, the lock before a sleep). The log-in holds the user's ring, through keyring.admin. The one channel between them is the checker, and its only message from the display was CheckAsk (kind 1). Kind 2 is added: **CHECK_LOCKED**, one byte, not answered (`gui::protocol`, `idl/window.idl`'s `CheckLocked`). The display sends it from `trusted_said` on every Locked or Set outcome while the log-in checks. It sends it before the lock is kept in its hold. A display started again locked sends it once more. The log-in takes a second one for a ring it locked already as nothing.

This is a new message kind, but on the checker, MaK-WSL's channel from k125-lock-1. It is not a window event, request, sessions-door kind or libc window kind, and its number space has only kind 1 in each direction. **It needs MaK-WSL's yes as a number** (see Not done).

### How the ring is locked: keyd's Lock on a session's channel (no new request)

keyd already locks a user's ring and closes its keys' channels when the session ends. What was missing was a way to do that while the session lives. No new request is needed. **Lock (7), refused on a session's channel until now, now locks that user's ring there** (`Keyd::lock_user`). It does four things:
- The ring's master key is forgotten (`Ring::lock`).
- Every channel to a key from that ring is closed, so the secrets keyd held for them are wiped.
- Every wait on that ring is answered LOCKED ("the keyring is locked: the screen is locked") and closed. None is left to hang.
- The session's channels stay open, so the session goes on. While the ring is locked, every kept-key request on them (Make with a name, Open, List, Forget, Import) answers LOCKED, State says `locked`, and a new WaitUnlocked is answered LOCKED at once instead of waiting (`request`'s new branch).

The log-in keeps a copy of the session's ring channel, send only (`LockedRing`, duplicated before the channel is given to the session as "keyring"), and asks Lock on it. The copy is closed when the session ends. The ring is then locked as before, once the session's programs let go too.

So a program in the session can lock its own user's ring too (`keyring lock` there now works, and users-test checks it). That is fail-safe: locking refuses keys, it never gives them out. Only the log-in can unlock the ring again. A session's Unlock is still refused.

### How it is opened: the password, once found right, through keyd's Session

The ring is wrapped under a key derived from the user's password. Once its master key is forgotten, nothing but the password brings it back, so a "this user authenticated" message cannot unlock a ring that is really locked. If keyd kept the master key, the lock would be a flag, not a lock. The path chosen is the narrowest one with what exists:

1. The display sends what was typed at the lock on the checker (CheckAsk, as k125-lock-1 does).
2. The log-in checks it with `users::Logins::attempt`: Argon2id and the per-name waits, the same as its own log-in prompt.
3. **Only if it is right**, the log-in answers CheckRight. Then it sends the same bytes to keyd as Session (25) on keyring.admin, which only the log-in holds. That is the request and the process the password already reaches at every log-in.
4. keyd unlocks the ring and makes one more session channel, which the log-in closes at once. The session's own channels then hold an unlocked ring again.
5. The bytes are wiped. keyring's client wipes its request (`Keyring::session`), keyd its message buffer (`crypto::ct::wipe` in its loop), the log-in its checker message (`Shell::wipe`), and the display its copy (k125-lock-1).

A wrong password never leaves the log-in. keyd's own per-user waits never see the lock's guesses, and the log-in's per-name waits (shared with its log-in prompt) are the only ones. The log-in answers the display before keyd's Session, so keyd's Argon2id is not added to what the display waits for (CHECK_PATIENCE_MS). For the few seconds that takes, a program may still be refused LOCKED after the screen is open.

What decides is `gui::trusted::RingLock`, host-tested. Lock on ScreenLocked or Suspending, unless the log-in has already locked the ring. Unlock only on `Check::Right`, and only if the log-in locked it. `done` records whether keyd did it: a refused lock is not taken as locked, and a refused unlock leaves the ring locked for the next right password.

### Before a suspend: the log-in holds it too

The display holds every suspend until the lock is drawn (k125-lock-1), but its READY could not wait for the log-in's Lock without one more answer kind on the checker. Instead **the log-in is a power watcher with a hold of its own** (`power_hold "login"`, through `power.watch`, the existing API). On EVENT_SUSPENDING it locks the ring, then says READY. The power service waits for every holder, so the machine sleeps only after both the lock is drawn and the ring is locked. The hold is taken only while the display has the log-in's checker. Without it nothing could open the ring again, so a suspend does not lock it. If the checker goes in the session's middle, the hold is let go of too.

### A display started again

The ring lives in keyd, which a display restart does not touch: it stays locked. The display comes back locked (k125-lock-1's hold) with its checker, and says CHECK_LOCKED again. Its next right password opens both.

## Hibernation

k125-lock-1's journal says the hibernation snapshot "follows the same EVENT_SUSPENDING". It does not. `power` sends init HIBERNATE directly (the lid, a critical battery, the button), without telling the watchers EVENT_SUSPENDING (`power.rs`: `to_init.push(power::HIBERNATE)`, and `Action::Hibernate` at the button). So neither the screen nor the ring is locked before `hibernate image --keyring`. Locking the ring there would also break the image itself: `hibernate` asks keyd's HibernateUser for the image's key after the snapshot, and a locked ring answers LOCKED, so no image is written. The ring is not readable while the machine is hibernated anyway: the image is sealed with a key from that ring, and `hibernate resume` waits (WaitUser) for a fresh keyd to unlock it with the user's password at their log-in. Left as it is. See Not done for the case of a hibernate *while* the screen is locked.

## Bugs

1. **users64-test would have failed on the new Lock.** users-4's test runs `keyring lock` in bob's session and wants it refused (`'^keyring: .*(refused|not a request on a session)'`, "bob's session could unlock a ring"). Found by reading users-test.sh before the boots, against keyd's new Lock branch. Cause: a session's Lock is now allowed, on purpose. Fix: the test keeps the check by asking `keyring unlock < note`, still refused, and checks the new behaviour too: `keyring: locked`, keyd's `ring locked, their session kept`, and `keyring list` answering `the keyring is locked`. keyd's refusal text for a session's channel was also wrong now ("unlocked and locked with the session"); it says "unlocked by its user's log-in alone". Proof: users64-test (Tests).
2. **A checker that went would have left a suspend locking a ring nothing could open.** Found in review: the power hold was kept after the display let go of the checker. Fix: the hold is closed with the checker.

## Tests

Host:

| Command | Result |
|---|---|
| `cd gui && cargo test --release --lib` | 321 passed: `the_ring_follows_the_lock_and_only_a_right_password_opens_it` (new), and CHECK_LOCKED in `program_doors_checkers_and_their_answers_go_there_and_back` |
| `cd protocols && cargo test --release` | 51 passed: the written-out CheckLocked is what `gui::protocol` writes |
| `cd keyring && cargo test --release` | 38 passed (the crate is unchanged) |
| `make idl`, `make idl-check` | pass: `idl/abi.lock` gains CheckLocked's layout; keyring's layouts and version unchanged |
| `cargo check` of display, shell, keyd, keyring; `make iso64` | no warnings |

Hand mutants (`kl-mutants.py`, each applied alone, the tests run, restored and compared): **10 of 10 failed a test**:
- lock skipped at suspend;
- a wrong password unlocking;
- unlock without the log-in having locked the ring;
- unlock without a check (the lock's own message opening it);
- a refused lock taken as locked;
- a refused unlock taken as unlocked;
- no ring but still locked;
- locked again when already locked;
- CHECK_LOCKED with bytes after it;
- CHECK_LOCKED with the question's kind 1.

Boots (one at a time in this tree, KVM, through the shared boot slots; 2026-12-25/26):

| Test | Result |
|---|---|
| `make chooser64-test` | **passed** (first run). In bob's boot: `[login] user 1001's session: every suspend waits for their key ring to be locked`; at Super+L `[display] the log-in told the screen is locked`, `[keyd] user 1001's ring locked, their session kept: 0 channels to its keys closed, 1 waits answered locked`, `[login] user 1001's key ring locked: the screen is locked`, and the background `keyring: wait: the keyring is locked: the screen is locked`; `password: wrong` with no keyd line, then `password: right`, `[keyd] user 1001's session: their ring unlocked`, `[login] user 1001's key ring unlocked again`, `keyring: wait: unlocked` for the key kept before. Neither password in the log. ann, an administrator, gets the checker but no ring and no hold |
| `make users64-test` | **passed**: bob's `keyring lock` locks his own ring (`keyring: locked`, `the keyring is locked` for the list after), his `keyring unlock < note` refused |
| `make gui64-test` | **passed** (a lock with its own passphrase: no checker, nothing told) |
| `make aarch64-gui-test` | **passed** |
| `make suspend64-test` | **passed** |
| `make boot64-test`, `make quickboot64-test` | **passed** |
| `make power64-test`, run 1 | **failed** in its boot `pc-reboot`: `CPU EXCEPTION 2: non-maskable interrupt` in the kernel's own scheduler self-test thread "churn" (`Scheduler::offer`), before init. The kernel is k125-lock-1's (1b5f5bff), unchanged here, and the load average was 14-19 then. Not this branch's |
| `make power64-test`, run 2 | **passed**: all six boots, pc-reboot among them |

## Not done

- **CheckAsk's password field is not marked `secret`.** Not done: needs k218-wifi-2 (8ca49e375 brings tools/idl's `secret` marker; this base has none).
- **The checker's kind 2 (CHECK_LOCKED) needs MaK-WSL's yes as a number.** It is outside the registries named for this work, on MaK-WSL's own checker channel. No keyd request or status is new: keyring.idl's text changed for Lock and Session only, not its version or layouts, so it does not clash with j102-kernel-1's 40-42 and NOT_YET 14.
- **A hibernate while the screen is locked writes no image.** HibernateUser answers LOCKED for a locked ring, so a critical battery or the lid while the user is away at a locked screen leaves the machine on, where before this branch it wrote an image. Choices for MaK-WSL (K245) and the user: `hibernate` falls back to the system ring when the user's is locked (the image holds a locked screen and a locked ring, so a resume at any log-in shows only the lock), or it stays as it is.
- **Locking before a suspend is not booted.** suspend64-test and power64-test have no user's session. The path is `RingLock` (host-tested, the "lock skipped at suspend" mutant) and the power service's holders (suspend-3's, booted there). A boot that logs a user in, locks and suspends would need suspend-test to make users.
- **SSH sessions joined to the same ring** (logind's Join) see it locked while the console's screen is locked, and a new Join is refused LOCKED meanwhile. That is the ring's one state; said here, not changed.
- The user's files key already given to the file service for the session (K184, `user_key_give`) is not taken back at the lock.

## Testing note

Automated: `cd gui && cargo test --release --lib`; `cd protocols && cargo test --release`; `make idl-check`; boots `make chooser64-test` (bob's ring locked with Super+L, his waiting `keyring wait` told locked, the wrong password never reaching keyd, his password unlocking it again, his kept key still there), `make users64-test` (a session's own Lock), and for regressions `make gui64-test`, `make aarch64-gui-test`, `make power64-test`, `make suspend64-test`, `make boot64-test`, `make quickboot64-test`.

By hand (`make run64`, with a user, as k125-lock-1's step 5):
1. Log in as bob; `keyring make seal k`; `keyring wait later &`.
2. Super+L: the log shows `[login] user 1001's key ring locked: the screen is locked`, and the background wait prints `keyring: wait: the keyring is locked: the screen is locked`.
3. A wrong password: refused, and no `[keyd]` line about it. Bob's password: unlocked, `[login] user 1001's key ring unlocked again`; `keyring list` shows `k`.
4. `suspend` while logged in: `[login] user 1001's key ring locked: the machine is about to sleep` before the sleep; the machine wakes locked, and bob's password opens both.

Reviewed: the whole diff, read as a reviewer before committing:
- **Errors:** a refused Lock or Session is said and not taken as done (`RingLock::done`).
- **Handles:** the log-in's ring copy is closed on every path out of the session (a Drop), and so is the power watch. The extra Session channel is dropped at once.
- **Bounds:** the messages are 1 byte or MESSAGE_MAX buffers.
- **Wiping:** the password is wiped on all three sides, and is never logged (chooser-test greps the log for both passwords).
- **Authority:** keyring.admin stays the log-in's alone. A session can lock its ring, never unlock it.
- **Races:** the display's lock message and the power event can come in either order, and a second Lock is nothing. CHECK_LOCKED is sent before the hold is kept, and again after a restart.
- **Debug output:** none left.

Found: bug 2 (the hold kept after the checker went), fixed.
