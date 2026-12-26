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

What decides is `gui::trusted::RingLock`, host-tested. Every ScreenLocked and every Suspending sends keyd a Lock, whatever the log-in believes, because a second Lock does nothing (review bug 3). Unlock happens only on `Check::Right`, only if the log-in locked the ring, and only for a check that began and ended with no suspend in between (review bug 6). `done` records whether keyd did it. A refused lock is still taken as locked: the next lock asks keyd again anyway. After a refused unlock the log-in asks keyd's State, and keyd's answer decides (`known`; no answer counts as locked).

### Before a suspend: the log-in holds it too

The display holds every suspend until the lock is drawn (k125-lock-1), but its READY could not wait for the log-in's Lock without one more answer kind on the checker. Instead **the log-in is a power watcher with a hold of its own** (`power_hold "login"`, through `power.watch`, the existing API). On EVENT_SUSPENDING it locks the ring, then says READY. The power service waits for every holder, so the machine sleeps only after both the lock is drawn and the ring is locked. The log-in's loop takes the power watch before the checker. It checks the power watch again just before and just after a password's Argon2id, and runs no check while a suspend is pending (the display is told Wrong, wait 0: "type it again"). A Lock that fails still says READY, so the machine is not kept awake, but the log says `[login] WARNING: suspending with user N's key ring unlocked: <why>`. `power.suspend-wait`, the power service's wait for READY, is now a guarded setting (servicefile's GUARDED_PREFIXES). Only settings.admin, which administrators and `setting` hold, may change it. Before, a session program could set it to 0 and the machine would sleep before the log-in's Lock. The hold is taken only while the display has the log-in's checker. Without it nothing could open the ring again, so a suspend does not lock it. If the checker goes in the session's middle, the hold is let go of too.

### A display started again

The ring lives in keyd, which a display restart does not touch: it stays locked. The display comes back locked (k125-lock-1's hold) with its checker, and says CHECK_LOCKED again. Its next right password opens both.

## Hibernation

k125-lock-1's journal says the hibernation snapshot "follows the same EVENT_SUSPENDING". It does not. `power` sends init HIBERNATE directly (the lid, a critical battery, the button), without telling the watchers EVENT_SUSPENDING (`power.rs`: `to_init.push(power::HIBERNATE)`, and `Action::Hibernate` at the button). So neither the screen nor the ring is locked before `hibernate image --keyring`. Locking the ring there would also break the image itself: `hibernate` asks keyd's HibernateUser for the image's key after the snapshot, and a locked ring answers LOCKED, so no image is written. The ring is not readable while the machine is hibernated anyway: the image is sealed with a key from that ring, and `hibernate resume` waits (WaitUser) for a fresh keyd to unlock it with the user's password at their log-in. Left as it is.

**A hibernate while the screen is locked** (review point 5). Before the review fix, HibernateUser answered LOCKED, so no image was written. Falling back to the system ring would have sealed the user's memory under a key any log-in can open. Now keyd's lock_user, just before it locks the ring, picks a 16-byte salt and keeps the ring's own image key for it (`keyring::HeldHibernate`). It keeps that one derived key, never the master key. While the ring is locked, HibernateUser answers OK with the salt, then the key (48 bytes; an unlocked ring's answer is the 32-byte key for the salt asked). `hibernate image` writes the image with that key and puts keyd's salt in its header (`keyring::hibernate_answer`, taken only while writing). `hibernate resume` asks with the header's salt as before, after WaitUser, so the user's password is still needed: the unlocked ring derives the same key from that salt. No new field or number: HibernateUser's answer is already "status, then the rest", and keyring.idl's comment says so. The kept key is dropped (wiped) at a Session unlock and when the ring is locked with no session.

### Each image's own key: salt2 (for MaK-WSL's review; agreed in mail 609)

The design is MaK-WSL's (K245's format, mail 609), done in this lane after the third review.

- **What K is.** K is what versions 2 to 4 sealed an image with directly: the passphrase's Argon2id with the header's salt, or keyd's HKDF of a ring's master key with the header's salt (Hibernate, HibernateUser). For a ring locked with its screen, K is the key keyd kept at the lock for a salt of its own, which hibernate then puts in the header as the salt.
- **What is new.** Each image also draws a fresh random 16-byte `salt2`, and its records, header tag and resume words are sealed with the image key = HKDF-SHA256(salt = salt2, ikm = K, info = "taaj hibernate image v<N>"), where N is the header's version (`keyring::hibernate_image_key`, `Header::image_info`).
- **Where salt2 lives.** It is in the header's page right after the resume words' tag (`SALT2_AT`, byte 160), in the clear. It is covered by the header's tag and by the resume words' seal, so changing it fails both.
- **Versions.** They are bumped, one per source as before: 5 (passphrase, was 2), 6 (system ring, was 3), 7 (a user's ring, was 4). An image of version 2, 3 or 4 is not resumed: `devices::hibernate::old_version` recognises one, and hibernate says "an image of an older hibernate (version N, before each image had a key of its own): not resumed". Reading old images too would be cheap, but an old image is exactly what a rollback would use, so they are refused.
- **What it ends.** No two images share a key: not a retry after a failed snapshot or write, not a second image under the one key keyd keeps for a lock, not an image made again after a resume (rollback). Each record's nonce, its index, is therefore never used twice under one key. keyd's kept key is now given for every image of a lock (`keyring::give_held` no longer takes it), so a failed snapshot or write does not use it up.
- **What it removes.** The second review's one-shot answer, its reordering of hibernate.rs (the key is again fetched after the snapshot, as MaK-WSL wrote it), and `/var/hibernate.salts` (no longer useful: no salt is reused).
- **What did not change.** The 32/48-byte HibernateUser reply, the label (`LABEL`, keyd's own derivation), and the records' associated data.
- **Kernel.** At a resume the kernel stirs its random numbers again (`random::resumed`: the CPU's random numbers, the new boot's counter, loop timings), so the resumed machine does not repeat the random numbers the image's boot handed out after the snapshot. Always under the generator's own lock (fourth review): taken while the other CPUs are still parked if it is free, else after they go on, as the CPU that held it at the snapshot lets it go. The log says which.

## Bugs

1. **users64-test would have failed on the new Lock.** users-4's test runs `keyring lock` in bob's session and wants it refused (`'^keyring: .*(refused|not a request on a session)'`, "bob's session could unlock a ring"). Found by reading users-test.sh before the boots, against keyd's new Lock branch. Cause: a session's Lock is now allowed, on purpose. Fix: the test keeps the check by asking `keyring unlock < note`, still refused, and checks the new behaviour too: `keyring: locked`, keyd's `ring locked, their session kept`, and `keyring list` answering `the keyring is locked`. keyd's refusal text for a session's channel was also wrong now ("unlocked and locked with the session"); it says "unlocked by its user's log-in alone". Proof: users64-test (Tests).
2. **A checker that went would have left a suspend locking a ring nothing could open.** Found in review: the power hold was kept after the display let go of the checker. Fix: the hold is closed with the checker.

### Bugs found by review (the coordinator's review, 2026-12-26)

Each fix has a test that failed before it. The new commits are on the same branch, with no amend.

3. **The log-in could believe the ring locked while keyd had it unlocked.** (a) A Session that timed out on the log-in's side while keyd unlocked later. (b) keyd's add_session failing after the unlock: keyd locked the ring again only if no channel held it, and a locked screen's session always holds one. Then RingLock skipped every later Lock. Fix: every ScreenLocked and Suspending sends Lock. After a failed unlock the log-in asks keyd's State. keyd puts a ring back as it found it when its Session is refused (`keyring::relock_after_refused_session`). Tests: `every_lock_asks_keyd_whatever_the_log_in_believes` and `after_a_failed_unlock_keyd_s_state_decides` (gui), `a_refused_session_leaves_a_locked_ring_locked` (keyring).
4. **`passwd` while the user's screen was locked set their ring aside, with every key in it.** Rewrap answered LOCKED, and ring_follows_password treats that as a logged-out user's ring and retires it. Fix: keyd answers a locked ring with a live session REFUSED, "the user's ring is locked (their screen is locked): unlock the screen first" (`keyring::rewrap_answer`). passwd asks first, with an empty password that keyd never takes, and changes nothing if refused. If the screen locks between that question and the Rewrap, a REFUSED is said and the ring is never retired. Test: `a_live_locked_ring_is_not_a_logged_out_one`.
5. **A suspend could sleep with the ring unlocked.** The power service waits 2 s; the log-in could be in Argon2id then; a session program could set `power.suspend-wait` to 0. Fix: power events are taken first and no check runs while a suspend is pending; a failed Lock is logged loudly; `power.suspend-wait` is guarded. Tests: `no_check_and_no_unlock_across_a_suspend` (gui), `guarded_settings_are_changed_on_settings_admin_only` (servicefile).
6. **A right password racing a suspend opened the ring after it.** Fix: a check that began before a Suspending (RingLock counts suspends) does not unlock, and from Suspending until Woke nothing is checked. The user types the password again after the resume. Test: `no_check_and_no_unlock_across_a_suspend`.
7. **A hibernate while the screen was locked wrote no image** (formerly in Not done). Fix: keyd's kept image key, under Hibernation. Test: `a_held_hibernation_key_is_the_ring_s_for_its_own_salt`.
8. **Message bytes stayed in the kernel's freed heap.** A password crossing the kernel (the lock's, to the log-in and keyd) was left in the freed `Vec<u8>` of `kernel64::channel::Message`. Fix (TheKernel): `channel::Bytes` zeroes its bytes with volatile stores when freed: received, discarded at a close, or refused. Test: `a_message_s_bytes_are_wiped_before_they_are_freed`. Cost: under Tests (ipcbench64).

### Bugs found by second review (the coordinator's, 2026-12-26)

It confirmed several things right: key separation (the kept key gives no other key), only init's own hibernate can fetch it, the 32/48-byte reply handling, Lock always sent, relock_after_refused_session, the suspend-wait guard and the wipe's coverage. Each fix below has a test that failed before it, in new commits, no amend.

9. **Critical: one lock's kept hibernation key and salt sealed more than one image, repeating ChaCha20-Poly1305's nonces** (a record's nonce is its index). Two images in one lock happen two ways. A write fails or is killed, then a retry. Or, worse, the image is resumed: the snapshot was taken before `key_for`, so the image held a keyd still keeping the key, and a second hibernate after the resume, before the password, sealed under the same key and salt. Someone with the disk (an evil maid) gets the keystream from the two images and can forge records: their code runs at the next resume. Three fixes, any one of which stops the reuse (all three were replaced in the third round by salt2, bug 15, which also allows retries):
   - keyd gives the kept key once: `keyring::give_held` takes it and wipes it, and a second HibernateUser in the same lock is answered LOCKED, so a retry within one lock fails cleanly (a critical battery then goes on to a clean shutdown, as before).
   - hibernate asks keyd for the key before the snapshot, so the image holds a keyd that no longer has it. This is a minimal reorder in MaK-WSL's hibernate.rs, commented there, and only for `--keyring` runs; a passphrase's key is still made after the snapshot. K is then in hibernate's own memory in the image, which K itself seals.
   - hibernate remembers the salts of keyd's kept keys it wrote with (`/var/hibernate.salts`, the last 32; `keyring::salt_used`, `salts_with`), recorded before the first record is sealed. A salt seen again: no image.
   - Tests: `a_held_hibernation_key_is_given_once`, `a_kept_key_s_salt_writes_one_image`.
10. **`passwd` could still leave the list and a live ring apart.** The first fix asked keyd before the new password was typed, then wrote the slot and the list, then Rewrap. A screen lock in between left a ring only the old password opens, while the log-in took only the new one. Fix: `keyring::passwd` does the Rewrap with the new password first, and on REFUSED writes nothing.
   - The order: Rewrap. Then the slot and the list, only if the ring followed, or has no session (LOCKED), or there is no ring. Then, only for a ring with no session, set it aside, after the list is written.
   - A cut, or a failed write, after a successful Rewrap leaves the ring opening with the new password while the log-in still takes the old one. passwd says so ("run passwd NAME again"), and running it again mends it, because the ring follows any password set while it is unlocked. Rewrapping back is not possible: it would need the old password, which the administrator does not have.
   - The probe with an empty password is gone.
   - Test: `passwd_with_a_lock_in_between_changes_nothing`.
11. **Only EVENT_WOKE ended RingLock's sleep.** If the power watch closed mid-suspend (power started again), or a WOKE was dropped (power's `tell` took QueueFull as sent), every password was refused for the rest of the session. Fixes:
   - Losing the watch clears the sleep (`RingEvent::WatchLost`), and the log-in's loop takes the watch again.
   - A sleep ends by itself once the log-in has run SLEEP_MOST_MS (30 s) after it first ran following the announcement (`RingLock::now`): if the log-in is running, the machine is awake.
   - In power.rs (MaK-WSL's file), a minimal change: SUSPENDING and WOKE are sent again once the channel has room (up to 100 ms), and if it is still full that is logged.
   - Test: `a_lost_wake_does_not_refuse_passwords_for_ever`. The power.rs change has no host test; it is booted only.
12. **Weaker points, also fixed:**
   - keyd's Lock on QueueFull is sent again up to LOCK_TRIES (10) times, waiting up to 50 ms for room each time, before the WARNING (`gui::trusted::lock_again`; test `a_full_channel_s_lock_is_tried_again_a_few_times`).
   - The kernel copies a message straight into `channel::Bytes` (`process::copy_message_from_user`), so a copy that fails half way is wiped too. Bytes never grows past the room reserved for it, because growing would leave the old copy unwiped (test `bytes_filled_in_pieces_never_move`).
   - A suspend that comes during keyd's Unlock: the log-in reads the power watch right after the Unlock call, so that suspend's Lock goes out at once.

### Bugs found by third review (the coordinator's, 2026-12-26)

It found no nonce reuse on normal paths. It confirmed the kernel change is fine and the 30 s bound is correct across S3. Each fix below has a test that failed before it, in new commits, no amend.

13. **passwd's mend worked only while the user was logged in.** After a cut that left the ring rewrapped but the list unchanged, `passwd NAME` after the logout got LOCKED (NotLive) and set aside a ring the new password would open: its keys were lost. Fixes:
   - For NotLive, `keyring::passwd` first tries the new password on the ring (keyd's Session, its channel let go of at once) and keeps the ring if it opens (`RingAfter::FollowsAlready`).
   - A Rewrap sent with no answer is now `Unknown`: nothing more is written, and passwd says the ring may follow the new password.
   - With no keyring.admin, passwd stops ("no keyd (keyring.admin) here ... nothing changed") instead of taking it as a user with no ring.
   - The messages say "while NAME is still logged in, or later with the same new password" where that matters.
   - Test: `passwd_keeps_a_logged_out_ring_the_new_password_opens`.
14. **The kept key was not wiped where it lay.** `give_held`'s `held.take()` copied the key out, and the Option's own storage kept K. Fixes:
   - `give_held` no longer moves it.
   - `keyring::drop_held` sets the Option to None in place, so Secret's drop wipes the bytes where they are; keyd uses it at an unlock, at the last session's end, and before `swap_remove` at retire (which would otherwise leave the entry's bytes in the Vec).
   - hibernate's keys are filled where they lie (`key`, `keyring_key`, `key_for`, `open` take a `&mut Key`; `keyring::hibernate_answer` writes into the caller's array) instead of being returned by value.
   - Test: `a_held_hibernation_key_survives_a_failed_image_and_is_wiped_in_place`.
15. **The third review's salt2 point.** See "Each image's own key: salt2" under Hibernation. Tests: `an_image_key_comes_from_k_and_its_own_salt2` (keyring), `an_image_carries_its_own_salt2_and_older_images_are_refused` (devices).
16. **power's SUSPENDING and WOKE retry, redone as MaK-WSL prefers** (the Watchers::tell item from mail 503), replacing the second review's blocking 100 ms per watcher:
   - A must-hear event that finds a channel full is kept for that watcher (`devices::suspend_hold::Pending`, up to 4) and sent again in order, before anything newer.
   - While a suspend waits for its holders, `wait_for_holders` retries every 100 ms within the round's own deadline.
   - Otherwise power's main loop retries at its next turn, which comes within 100 ms while anything is kept.
   - A watcher whose peer has gone is dropped, the must-hear path included.
   - The log-in's backstop: a WOKE with no SUSPENDING heard for that sleep locks the ring (`RingLock`; this also covers a SUSPENDING lost on a watch that was taken again).
   - Tests: `must_hear_events_wait_for_room_in_their_order` (devices), `a_wake_with_no_suspend_before_it_locks_the_ring` (gui).

### Bugs found by fourth review (the coordinator's, 2026-12-26)

It confirmed salt2 and the nonces (every record, the header tag and the resume words under the image key; a swapped salt2 fails the tag; the version bound), when the salts are drawn, the reseed before userland, Pending's order and its overflow failing closed, the backstop, no passwd oracle and the in-place wipes. One real bug, and four hardening points, in new commits, no amend; each with a test that failed before it where it has a host test.

17. **passwd's mend set aside a logged-out ring on any refused Session.** Bug 13's try took every refusal as "the new password does not open it". keyd's Session also refuses for "too soon after a wrong password" (its backoff), a full table, its disk, or no answer. After a cut, the user trying the old password (FORGED, backoff set) and the administrator then running `passwd` inside the backoff got the ring retired: its keys lost. Fixes:
   - The try is three-way (`keyring::RingTry`: Opens, Forged, Other). Only FORGED, a real wrong password, sets the ring aside.
   - Anything else is `PasswdDone::NotTried`: nothing written, the ring kept, and "the new password could not be tried on their key ring (WHY) - nothing changed, the ring kept. Run passwd NAME again in a while".
   - The try now comes before the list is written, so NotTried changes nothing at all. A ring it opens with the list then not written is `RingAheadOfList`, as for a live one.
   - Test: `passwd_never_sets_aside_a_ring_it_could_not_try` (and `passwd_with_a_lock_in_between_changes_nothing`'s order).
18. **The kernel's reseed could land only in the 64-bit pool.** When the generator's lock was held at the snapshot, the third round's samples went to the lock-free pool, which carries 64 bits. Now `random::resumed` tries the lock while the other CPUs are still parked (so nothing runs before the stir); if a parked CPU held it, it is called again after they go on and waits for the lock. Booted only (random.rs is the kernel binary's).
19. **Moves of secrets in hibernate and keyd.** `drop(k)` moved K before its Drop wiped it: now `crypto::ct::wipe(&mut k.0)` where it lies. keyd's kept key is made in its own slot (`HeldHibernate::hold_in`, `Ring::hibernate_key_into`, the master-key derivation `derive_from_master_into`), never moved through a Result and an Option. `HeldHibernate::hold` is now for tests only. The guard test on derivations from the master key counts the same three, through the in-place form. Test: `a_held_hibernation_key_is_made_where_it_is_kept`.
20. **A holder never told SUSPENDING was said like a late one.** power now prints `[power] WARNING: NAME never got SUSPENDING (its channel stayed full) ...` for each holder whose kept SUSPENDING is still waiting at the round's end: for the log-in, the machine then sleeps with the ring unlocked. Not booted (it needs a full channel at a suspend).
21. **The WOKE backstop missed a failed Lock.** A SUSPENDING heard whose Lock failed (keyd's channel full every try, keyd gone) left the machine asleep with the ring unlocked, and its WOKE locked nothing. `RingLock` now remembers a failed Lock (`lock_missed`) and its WOKE sends Lock again. Test: `a_wake_after_a_failed_lock_locks_the_ring`.

### Bugs found by fifth review (the coordinator's, 2026-12-26)

It walked every ring × list × outcome combination: no path destroys a ring a known password opens, or locks a user out of log-in. It confirmed the guard test, `hold_in`, the wipes, power's warning and `lock_missed`. In new commits, no amend:

22. **A damaged logged-out ring blocked passwd for good.** keyd's Session refuses DAMAGED for a ring file it cannot decode, bad Argon2 parameters or a failing v1 check. Bug 17's try counted that as Other, so `passwd` said "run again" for ever, and an administrator could not reset a forgotten password without `userdel`. Fixes:
   - DAMAGED is its own answer (`RingTry::Damaged`). No password opens such a ring, so it is set aside after the list is written, as for FORGED, and said as damaged (`RingAfter::DamagedSetAside`).
   - REFUSED, STORAGE and no answer stay NotTried, each with its own reason: keyd's own text (its backoff, its table), "keyd's disk refused - check the disk", or "keyd did not answer".
   - Test that failed first: `passwd_sets_aside_a_damaged_logged_out_ring`.
23. **The logged-out ring ahead of the list was told "while NAME is still logged in".** They are not. It is now its own outcome (`PasswdDone::LoggedOutRingAheadOfList`): "run passwd NAME again with the same new password".
24. **The resume's late stir could spin for ever** on a lock held by a CPU that never came back. `random::resumed` now waits on the lock (`Resume::Wait`) only when every parked CPU came back. Otherwise it makes a bounded number of tries (`LATE_STIR_TRIES`, a few milliseconds), then stirs into the pool, logged as a WARNING. Both late paths should be unreachable: CPUs are parked by an ordinary interrupt vector, and the generator's IrqLock is held only with interrupts off. Booted only.
25. **A late WOKE after the user unlocked locked the ring again.** If SUSPENDING's Lock failed and the WOKE was late (the sleep's bound ended the wait), the user's unlock was followed by a backstop Lock. A successful unlock now clears `lock_missed`; a failed one keeps it. The log-in's WOKE line now names the cause: "the machine slept with it unlocked: its Lock before the sleep failed", or "the machine slept, and no word came before it". Test that failed first: `a_late_wake_after_the_user_unlocked_locks_nothing`. (The fourth round's equivalent mutant, clearing at unlock, now matters and is killed.)

### Bugs found by sixth review (the coordinator's, 2026-12-26)

It found no real bug. DAMAGED cannot come from a wrong password or a flaky disk (that is STORAGE), only FORGED and DAMAGED set a ring aside and only after the list is written, the stir's modes are bounded, and `lock_missed` is right. A last small round, so that MaK-WSL's test does not flake and nothing comes back:

26. **suspend-test typed into the terminal's restart.** After the wake init starts the display and the terminal again for the screen, and keys typed before the terminal's new window is up are lost (`ptime`). k125-lock-1's display start, with its round trips to the log-in, may widen that window. Boots 2-4 now wait for init's `the display and the terminal start again on it`, then `[term] console`, then one second (a new `pause` key in qemu-boot.sh). The checks for the shell's `suspend: slept N s, and back` no longer need the end of the line: init's line can land right after it.
27. **A second set-aside removed the first.** `Disk::retire` deleted an existing `NUMBER.retired` before the rename, so a ring set aside earlier was lost at the next. The earlier ones are now kept: each moves one place older (`.retired.1` to `.retired.3`), and only when all four names are taken is the oldest removed, logged (`[keyd] user N's oldest set-aside ring removed ...`). The plan is `keyring::retire_plan` (`RETIRED_KEEP` = 4), and the moves go oldest first, so none renames over another. Test that failed first: `a_set_aside_keeps_the_ones_before_it`.
28. **A damaged ring that could not be set aside** now tells the administrator to run `passwd NAME` again.
29. **keyd's State saying "unlocked" after a failed unlock** (`RingLock::known(Some(true))`) now clears `lock_missed`, as a successful unlock does. Test: in `a_late_wake_after_the_user_unlocked_locks_nothing`.
30. **The late stir's comment and log.** `LATE_STIR_TRIES` is "tens of milliseconds on hardware, longer under emulation". The pool's WARNING says only what happened: the lock stayed taken, a CPU did not come back, and the new samples went to the pool, stirred in at the next request.

## Tests

Host:

| Command | Result |
|---|---|
| `cd gui && cargo test --release --lib` | 321 passed: `the_ring_follows_the_lock_and_only_a_right_password_opens_it` (new), and CHECK_LOCKED in `program_doors_checkers_and_their_answers_go_there_and_back` |
| `cd protocols && cargo test --release` | 51 passed: the written-out CheckLocked is what `gui::protocol` writes |
| `cd keyring && cargo test --release` | 38 passed (the crate is unchanged) |
| after the review fixes: `cd gui && cargo test --release --lib` | 324 passed |
| `cd keyring && cargo test --release` | 41 passed: `a_live_locked_ring_is_not_a_logged_out_one`, `a_refused_session_leaves_a_locked_ring_locked`, `a_held_hibernation_key_is_the_ring_s_for_its_own_salt` |
| `cd servicefile && cargo test --release` | 55 + 5 passed (power.suspend-wait guarded) |
| `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` | 769 passed, 3 ignored: `channel::tests::a_message_s_bytes_are_wiped_before_they_are_freed` |
| `make idl`, `make idl-check` after the review fixes | pass: keyring.idl's HibernateUser comment only |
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

Hand mutants for the review fixes (`kl-mutants2.py`): **13 of 13 failed a test**:
- 1: a Lock held back when the log-in believes the ring locked (the review's bug);
- 1: a refused lock not taken as locked;
- 1: no State answer taken as unlocked;
- 1b: keyd's old rule, re-locking only with no channels;
- 2: a live, locked ring answered as a logged-out user's;
- 2: a logged-out user's ring refused instead of set aside;
- 3: checks while a suspend is pending;
- 3: never checking again after the wake;
- 3: power.suspend-wait unguarded;
- 4: a check across a sleep still counting;
- 4: suspends not counted;
- 4: unlocking while going to sleep;
- 5: a resume taking keyd's salt.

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

Boots after the review fixes (one at a time in this tree, through the boot slots, 2026-12-26), all **passed** on the first run:
- `make chooser64-test`: bob's keyd line now ends `; a hibernation key kept`, and the rest is as before: wrong, then right, `keyring: wait: unlocked`.
- `make users64-test`, `make gui64-test`, `make aarch64-gui-test`, `make suspend64-test`, `make power64-test`, `make boot64-test`, `make quickboot64-test`, `make ipcbench64-test`.

The cost of the kernel's wipe (`make ipcbench64-test`, `build/ipcbench64.log.summary`). Run A and run C have the wipe. Run B is the same tree with the wipe's loop compiled out, run between A and C. The load average was 9-10 from other work on the machine.

| PC (kvm), 1 CPU | A (wipe) | B (no wipe) | C (wipe) |
|---|---|---|---|
| round trip, two programs, median | 7674 ns | 6674 ns | 5880 ns |
| round trip, two threads, median | 7608 ns | 7093 ns | 6285 ns |
| messages, 1 KiB | 149 MB/s | 190 MB/s | 173 MB/s |
| shared memory (no messages: the noise) | 5027 MB/s | 7100 MB/s | 11413 MB/s |
| plain calls, 4 clients, 1 thread | 54393/s | 79765/s | 114987/s |

On 2 CPUs and on AArch64 the spread is the same. C beats B in every column, and A loses to it in every column. The shared-memory column passes no message at all, yet varies more than twofold. So these runs cannot show a cost of a few per cent either way, and none shows one beyond the noise. The wipe is one store per 8 bytes, against two copies of the same bytes a message already makes (in and out of the kernel). So it is kept for every message, not only those marked secret: there is no `secret` marker in this base (k218-wifi-2's), and a per-message flag would need an abi change. A quiet machine would give a cleaner number. Not done.

After the second review's fixes (2026-12-26):

| Command | Result |
|---|---|
| `cd keyring && cargo test --release` | 44 passed: `a_held_hibernation_key_is_given_once`, `a_kept_key_s_salt_writes_one_image`, `passwd_with_a_lock_in_between_changes_nothing` |
| `cd gui && cargo test --release --lib` | 326 passed: `a_lost_wake_does_not_refuse_passwords_for_ever`, `a_full_channel_s_lock_is_tried_again_a_few_times` |
| `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` | 770 passed, 3 ignored: `channel::tests::bytes_filled_in_pieces_never_move` |
| servicefile, protocols; `make idl-check` | 55 + 5, 51 passed; idl-check passes (CHECK_LOCKED stays kind 2) |

Hand mutants for the second review (`kl-mutants3.py`): **14 of 14 failed a test**. On the first run 13 of 14 did: "a second suspend's bound counted from the first's clock" survived, so the test gained a second suspend with no WOKE between, which killed it. The 14:
- 1: the kept key given again;
- 1: a used salt not seen;
- 1: the salt record never trimmed;
- 2: REFUSED still writing the list;
- 2: the old order (the list before the Rewrap);
- 2: set aside without the list written;
- 2: a ring ahead of the list said as changed;
- 3: the sleep's bound never ending;
- 3: the bound counted from an old clock;
- 3: a lost watch keeping the log-in asleep;
- 3: the bound off by one;
- weak: Lock tried once too many;
- weak: Lock tried again when refused;
- weak: message bytes grown past their room.

Boots after the second review's fixes, one at a time through the boot slots, all **passed** on the first run: `make chooser64-test`, `make users64-test` (ann's `passwd bob` while he is out: the list written, then his ring set aside, in that order), `make gui64-test`, `make suspend64-test`, `make power64-test`, `make boot64-test`, `make quickboot64-test`, and `make hibernate-user64-test`. The last exists on this base: bob's session is hibernated with his unlocked ring (the 32-byte reply, keyd's key now fetched before the snapshot) and resumed by his log-in, not ann's. A hibernate while the screen is locked is host-tested only: no boot test locks before a hibernate.

After the third review's fixes and salt2 (2026-12-26):

| Command | Result |
|---|---|
| `cd keyring && cargo test --release` | 45 passed: `a_held_hibernation_key_survives_a_failed_image_and_is_wiped_in_place`, `an_image_key_comes_from_k_and_its_own_salt2`, `passwd_keeps_a_logged_out_ring_the_new_password_opens` |
| `cd devices && cargo test --release --lib` | 173 passed: `an_image_carries_its_own_salt2_and_older_images_are_refused`, `must_hear_events_wait_for_room_in_their_order`; `an_image_header_of_another_kind` now uses version 5 |
| `cd gui && cargo test --release --lib` | 327 passed: `a_wake_with_no_suspend_before_it_locks_the_ring` |
| kernel host tests, servicefile, protocols; `make idl-check` | 770 (3 ignored), 55 + 5, 51 passed; idl-check passes |

The second round's `a_held_hibernation_key_is_given_once` and `a_kept_key_s_salt_writes_one_image` were removed with the one-shot key and the salt record they tested. `no_check_and_no_unlock_across_a_suspend`'s last check now expects the backstop's Lock.

Hand mutants for the third review (`kl-mutants4.py`): **20 of 20 failed a test**:
- 1: a logged-out ring the new password opens still set aside;
- 1: the try skipped;
- 1: no answer taken as nothing changed;
- 1: no answer writing the list;
- 2: the kept key moved out to be dropped;
- 2/3: the kept key given once again;
- 3: the image key being K;
- 3: salt2 not in the image key;
- 3: salt2 not covered by the tag;
- 3: salt2 not written;
- 3: old versions still read;
- 3: an old image not said to be one;
- 3: one info for every version;
- 4: a full channel's event dropped;
- 4: a new event jumping what waits;
- 4: the newest dropped past the most;
- 4: a gone peer kept;
- 4: WOKE with no SUSPENDING locking nothing;
- 4: every WOKE locking;
- 4: SUSPENDING not remembered.

Boots after the third review's fixes, one at a time through the boot slots, all **passed** on the first run: `make hibernate-user64-test`, `make hibernate64-test`, `make users64-test`, `make suspend64-test`, `make power64-test`, `make chooser64-test`, `make gui64-test`, `make boot64-test`, `make quickboot64-test`.
- The two hibernate tests write, check and resume version 5 and version 7 images, each sealed with its own salt2's key. hibernate64-test was added to the list because salt2 changes the passphrase image too.
- Every resume logs `[hibernate] resumed: random numbers stirred again (0 from the CPU)`: QEMU's CPU here has no RDRAND, so the counter and loop timings went in.
- users64-test: ann's `passwd bob` while he is out tries the new password on his ring first, which does not open it, then sets it aside as before.
- Not booted: a WOKE with no SUSPENDING, a full watcher channel, and passwd's mend after a logout. All three are host-tested only.

After the fourth review's fixes (2026-12-26):

| Command | Result |
|---|---|
| `cd keyring && cargo test --release` | 47 passed: `passwd_never_sets_aside_a_ring_it_could_not_try`, `a_held_hibernation_key_is_made_where_it_is_kept`; the master-key guard test counts the in-place form |
| `cd gui && cargo test --release --lib` | 328 passed: `a_wake_after_a_failed_lock_locks_the_ring` |
| `cd devices && cargo test --release --lib`, servicefile, protocols | 173, 55 + 5, 51 passed |
| `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`; `make idl-check` | 770 passed, 3 ignored; idl-check passes |

Hand mutants for the fourth review (`kl-mutants5.py`): **10 of 10 failed a test**:
- a refused try setting the ring aside;
- a refused try writing the list;
- FORGED setting aside with the list not written;
- a ring the new password opens set aside;
- the list written before the try;
- a failed hold leaving a slot;
- a hold drawing no salt;
- the backstop ignoring a failed Lock;
- a failed Lock not remembered;
- every Lock taken as missed.

An eleventh mutant, an unlock not clearing `lock_missed`, survived. It was equivalent: every SUSPENDING sends a Lock whose answer sets the flag again. The clearing was removed.

Boots after the fourth review's fixes, one at a time through the boot slots, all **passed** on the first run: `make hibernate-user64-test`, `make hibernate64-test`, `make users64-test`, `make suspend64-test`, `make power64-test`, `make quickboot64-test`.
- Every resume logs `random numbers stirred again (0 from the CPU)` without the "after the other CPUs went on" variant: the lock was free while the CPUs were parked, and the stir came first.
- users64-test: `passwd bob` while he is out sets his ring aside as before (the try said FORGED).
- After the build for these boots, the "no keyd (keyring.admin) here" text for the try was added. It is only a message, checked with `cargo check`, not booted.
- Not booted: a try refused for another reason than FORGED, a failed Lock before a sleep, and power's warning for a holder never told. All three are host-tested or read only.

After the fifth review's fixes (2026-12-26):

| Command | Result |
|---|---|
| `cd keyring && cargo test --release` | 48 passed: `passwd_sets_aside_a_damaged_logged_out_ring`; `passwd_never_sets_aside_a_ring_it_could_not_try` now expects `LoggedOutRingAheadOfList` |
| `cd gui && cargo test --release --lib` | 329 passed: `a_late_wake_after_the_user_unlocked_locks_nothing` |

Hand mutants for the fifth review (`kl-mutants6.py`): **6 of 6 failed a test**:
- a damaged ring told to try again for ever;
- a damaged ring said as a wrong password;
- a damaged ring set aside with the list not written;
- other refusals taken as damaged;
- a logged-out ring ahead of the list said as a live one;
- an unlock keeping a missed Lock.

Boots, one at a time through the boot slots:
- **Passed on the first run:** `make users64-test`, `make hibernate-user64-test`, `make quickboot64-test`.
- **`make suspend64-test` passed on its fourth run.** Three earlier runs failed at moments around the wake that this branch does not touch (load average 6, from other lanes):
  - twice, the lid run lost `u` of `uptime` while the display and terminal started again for the screen (`unknown command: ptime`);
  - once, init's line about the screen landed in the middle of the shell's `suspend: slept 3 s, and back`, so the test's end-of-line match missed it.
  The shell has no user session in suspend-test, so `RingLock` is not in use there, and the kernel change runs only at a hibernate resume.
- hibernate-user64-test's resume logs `random numbers stirred again (0 from the CPU)`: the lock was free while the CPUs were parked. In users64-test, `passwd bob` with bob logged out sets his ring aside as before (FORGED).
- Not booted: a damaged ring at `passwd`, the late WOKE after an unlock, and both late-stir paths. All are host-tested or should be unreachable.

After the sixth review's fixes (2026-12-26):

| Command | Result |
|---|---|
| `cd keyring && cargo test --release` | 49 passed: `a_set_aside_keeps_the_ones_before_it` |
| `cd gui && cargo test --release --lib` | 329 passed: `a_late_wake_after_the_user_unlocked_locks_nothing` now covers `known(Some(true))` |

Hand mutants (`kl-mutants7.py`): **5 of 5 failed a test**:
- the oldest dropped before every name is taken;
- nothing moved, so the earlier ring is renamed over;
- the moves newest first, so one overwrites the next;
- the oldest moved past the bound;
- `known(Some(true))` keeping a missed Lock.

Boots, one at a time through the boot slots, all **passed**:
- `make suspend64-test` three times in a row. No step reported "never saw": boots 2-4 waited for the terminal's restart each time.
- `make users64-test`: one set-aside, its line as before.
- `make quickboot64-test`.

Not booted: a second set-aside (no boot test retires a user's ring twice), and the damaged ring's messages.

## Not done

- **CheckAsk's password field is not marked `secret`.** Not done: needs k218-wifi-2 (8ca49e375 brings tools/idl's `secret` marker; this base has none).
- **The checker's kind 2 (CHECK_LOCKED) needs MaK-WSL's yes as a number.** It is outside the registries named for this work, on MaK-WSL's own checker channel. No keyd request or status is new: keyring.idl's text changed for Lock and Session only, not its version or layouts, so it does not clash with j102-kernel-1's 40-42 and NOT_YET 14.
- **The hibernation key kept while locked is an interim answer.** keyd holds one image key for its own salt for as long as the screen is locked, so a memory read of keyd then gives that image's key (not the ring's). The later design: at the lock keyd keeps only the public half of an X25519 key whose private half is sealed under the ring. A hibernate then seals the image key to that public key (ephemeral X25519, then HKDF), and nothing in memory can open the image until the password unlocks the ring. It needs a new image header version (MaK-WSL's K245) and no new keyd number. A hibernate while locked is not booted: no boot test has a user's session at hibernate (the path is host-tested, and chooser64-test sees keyd keep the key at the lock).
- **The machine's message bytes are wiped, but not the senders' and receivers' own buffers** beyond what each program already does (the log-in, display and keyd wipe theirs).
- **A watcher that never reads keeps power turning every 100 ms** while its kept SUSPENDING or WOKE waits (at most 4 kept), until the watcher goes. That is a light, bounded cost, chosen over dropping the events.
- **Stack copies of K inside keyd.** The keyring crate returns Secrets by value elsewhere (`derive`, `hibernate_key` for an unlocked ring's answer), so moved-from copies stay on keyd's stack until overwritten. The kept key is made and wiped where it lies, and so are hibernate's keys.
- **passwd's try after a logout is a Session like a log-in's.** keyd cannot tell it apart without a new request or flag (not taken here):
  - When the new password does not open the ring, it counts as a failed log-in and sets the user's backoff. The ring is then set aside at once (retire drops the entry and its waits), so nothing is delayed - except when the list then cannot be written: the ring stays, and the user waits out one backoff.
  - When it opens the ring, keyd wakes the WaitUser waits on it (a `hibernate resume` waiting for that user) just before the channel is let go of and the ring locked again. Such a resume then asks HibernateUser of a locked ring and is told LOCKED: it is not resumed then, and waits for the user's own log-in only if it is started again.
- **A split in flight at the snapshot** (should be unreachable, bug 24). If a parked CPU held the generator's lock at the snapshot, that CPU's request and any random request on the other CPUs before the resume's stir takes the lock hand out keys from the image's generator (as the image's boot handed them out). Every split after the stir is from the stirred generator. With the lock free at the snapshot - the usual case - the stir comes before any other CPU runs.
- **The backstop locks the ring even when the screen is not locked.** After a WOKE with no SUSPENDING, or after a sleep whose Lock failed, the ring is locked and opens again only with a right password at the screen lock. If the display's own SUSPENDING was not lost, the screen locked at the suspend anyway; if it was, the user's programs see LOCKED until they lock and unlock the screen.
- **An old image (versions 2 to 4) on the disk at the first boot of this branch is not resumed**, and stays on the disk until the next image replaces it.
- **A resume is refused if the user locks the screen in the fresh boot** before `hibernate resume` has the ring: WaitUser waits for an unlocked ring, and the fresh boot's lock locks it.
- **A suspend during keyd's Argon2id at an unlock.** The log-in is waiting on keyd for that second or two and cannot say READY. The power service's wait may end first, and the machine then sleeps with the ring just unlocked. The Lock goes out at the wake.
- **Locking before a suspend is not booted.** suspend64-test and power64-test have no user's session. The path is `RingLock` (host-tested, the "lock skipped at suspend" mutant) and the power service's holders (suspend-3's, booted there). A boot that logs a user in, locks and suspends would need suspend-test to make users.
- **SSH sessions joined to the same ring** (logind's Join) see it locked while the console's screen is locked, and a new Join is refused LOCKED meanwhile. That is the ring's one state; said here, not changed.
- **The user's files key stays in the file service across the lock and across a suspend.** K184's `user_key_give` handed it over at log-in, and it is not taken back at the lock, so files stay readable to the file service (their session's programs keep working behind the lock). Anyone who can read memory then, by a cold boot or by DMA from a device, gets the files key even while the screen and the ring are locked. Taking it back needs the file service to close the user's open files and to have the key given again at the unlock, which is K184's design. Not done here.

## Testing note

Automated: `cd gui && cargo test --release --lib`; `cd protocols && cargo test --release`; `make idl-check`; boots `make chooser64-test` (bob's ring locked with Super+L, his waiting `keyring wait` told locked, the wrong password never reaching keyd, his password unlocking it again, his kept key still there), `make users64-test` (a session's own Lock), and for regressions `make gui64-test`, `make aarch64-gui-test`, `make power64-test`, `make suspend64-test`, `make boot64-test`, `make quickboot64-test`.

By hand (`make run64`, with a user, as k125-lock-1's step 5):
1. Log in as bob; `keyring make seal k`; `keyring wait later &`.
2. Super+L: the log shows `[login] user 1001's key ring locked: the screen is locked`, and the background wait prints `keyring: wait: the keyring is locked: the screen is locked`.
3. A wrong password: refused, and no `[keyd]` line about it. Bob's password: unlocked, `[login] user 1001's key ring unlocked again`; `keyring list` shows `k`.
4. `suspend` while logged in: `[login] user 1001's key ring locked: the machine is about to sleep` before the sleep; the machine wakes locked, and bob's password opens both.

Reviewed: the whole diff, read as a reviewer before committing:
- **Errors:** a refused Lock or Session is said (`RingLock::done`; since the review fixes a refused Lock still counts as locked, and the next Lock asks again).
- **Handles:** the log-in's ring copy is closed on every path out of the session (a Drop), and so is the power watch. The extra Session channel is dropped at once.
- **Bounds:** the messages are 1 byte or MESSAGE_MAX buffers.
- **Wiping:** the password is wiped on all three sides, and is never logged (chooser-test greps the log for both passwords).
- **Authority:** keyring.admin stays the log-in's alone. A session can lock its ring, never unlock it.
- **Races:** the display's lock message and the power event can come in either order, and a second Lock is nothing. CHECK_LOCKED is sent before the hold is kept, and again after a restart.
- **Debug output:** none left.

Found: bug 2 (the hold kept after the checker went), fixed.

Reviewed again after the review fixes, the whole new diff as a reviewer before committing:
- **Races:** a power event is taken before a check. A suspend between a check's start and its end voids a right answer (RingLock's count). A screen lock between passwd's question and its Rewrap gets REFUSED, never a retire.
- **Errors:** a failed Lock still says READY and logs a WARNING. A failed unlock asks keyd's State, and no answer counts as locked.
- **Wiping:** the held hibernation key is a `Secret`, wiped on drop. hibernate wipes its copy of the reply and the key bytes. The kernel's volatile wipe is followed by a compiler fence.
- **Bounds:** HibernateUser's 48 bytes fit hibernate's 64-byte reply. Only exactly 32 or 48 data bytes are taken.
- **Authority:** `power.suspend-wait` is now settings.admin's alone. keyd's REFUSED says why and changes nothing.
- **Numbers:** no new request, status, door kind or window event. CHECK_LOCKED (kind 2) is still waiting on MaK-WSL's yes.

Reviewed a fourth time after the third review's fixes and salt2, the whole new diff as a reviewer before committing:
- **Keys:** every image key is HKDF(K, a fresh salt2, the version's info). salt2 is covered by the header's tag and the resume words' seal. Old versions are refused by name. K and the image key are filled where they lie and wiped on drop. keyd's kept key is wiped in place on every path that lets it go, retire's swap_remove included.
- **passwd:** each answer of keyd's maps to one outcome (Rewrapped, Refused, NotLive, NoRing, Failed, Unknown, NoKeyd). No path sets aside a ring the new password opens, and no path writes the list after an unanswered Rewrap.
- **power:** no send waits. Kept events go out in order, and a gone peer is dropped. `wait_for_holders` no longer ends its round early on a short deadline (`Ok(None)` continues).
- **Kernel:** the reseed takes the generator's lock only with `try_lock` (a parked CPU may have held it at the snapshot), otherwise it goes through the lock-free pool. (The fourth review replaced the pool path: bug 18.)
- **Others' files:** devices/src/hibernate.rs and suspend_hold.rs, hibernate.rs and power.rs are MaK-WSL's K245 and suspend files. The salt2 format is MaK-WSL's design (mail 609), and the reorder from the second round is reverted.

Reviewed a seventh time after the sixth review's fixes, the whole new diff as a reviewer before committing:
- **Retire:** a name keyd cannot check is taken as there, and the retire fails (STORAGE) before anything moves. The moves go oldest first. A cut between moves leaves a gap, never a loss, and the next plan stops at the gap. Only the fourth is ever removed.
- **Tests:** the new waits come after `!system_wakeup`, so `next~~` looks only at what the wake printed. `pause` is a new token, so no other test changes.

Reviewed a sixth time after the fifth review's fixes, the whole new diff as a reviewer before committing:
- **passwd:** only FORGED and DAMAGED retire a logged-out ring, and only after the list is written. REFUSED, STORAGE, any other status and no answer are NotTried, each said with its reason.
- **Kernel:** `Resume::Wait` is used only when every parked CPU came back. The bounded path falls back to the pool and says so. The early path stays try_lock while the CPUs are parked.
- **Log-in:** a successful unlock clears `lock_missed`, a failed one keeps it. The WOKE line reads the flag before `done` changes it.

Reviewed a fifth time after the fourth review's fixes, the whole new diff as a reviewer before committing:
- **passwd:** only FORGED retires a logged-out ring. Every other refusal, and no keyd, is NotTried with the reason, and nothing is written. The try comes before the list, so an Opens with the list not written is RingAheadOfList.
- **Keys:** the kept key is made in keyd's slot and wiped there on every path. A failed hold leaves None. `derive_into` wipes the out bytes before HKDF writes them. hibernate wipes K in place.
- **Kernel:** the stir takes the lock with try_lock while the other CPUs are parked, else with lock() after they go on (no deadlock: the boot CPU never holds it there). The samples are wiped after.
- **power, log-in:** the warning reads only Pending's state. `lock_missed` is set by every Lock's answer, and read only at WOKE.

Reviewed a third time after the second review's fixes, the whole new diff as a reviewer before committing:
- **Nonce reuse:** one image per kept key. keyd's `give_held` takes it, and the image holds a keyd without it. hibernate's salt record is written before the first record is sealed, and a record it cannot write means no image.
- **Crash order of passwd:** Rewrap, then slot and list, then set aside. Each cut point is described under bug 10, and none leaves a live ring opening only with the old password while the list has the new one.
- **Liveness:** the sleep ends at WOKE, a lost watch, or 30 s of the log-in running. The watch is taken again from the loop.
- **Bounds:** Lock is retried at most 10 times, waiting at most 50 ms each, and power waits at most 100 ms per full watcher. The kernel's Bytes never reallocates.
- **Others' files:** hibernate.rs and power.rs (MaK-WSL's) changed minimally, with comments; their remaining choices are under Not done.
