# Resuming a keyring image after log-in: why it was not built, and the design proposed (k245-resume-design-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `battery-critical-1` (the night's stack). The night's list, item 12: K245's "resume after log-in", the open step of hibernate-key-1 (entry 680). Design only: no code. The keyring is TheJat-WSL's, and the plan needs their yes (mail 305).*

## What was asked

hibernate-key-1 seals a lid's (and now a flat battery's, battery-critical-1) hibernation image with a key from keyd, because nobody is there to type a passphrase. The user's decision (2026-12-10): "the key lives in the keyring, unlocked at log-in". What is still missing (entry 680): something that starts `hibernate resume --keyring` once the log-in has unlocked the ring.

## What I found

1. **No log-in unlocks the ring the key comes from.** keyd derives the image's key from the **system** ring's master key (`keyd.rs`, `hibernate`: `self.ring.hibernate_key`). Only `Unlock` on keyring.admin opens that ring, and only the `keyring unlock` command sends it. Since users-4 (K108), a log-in sends `Session`, which unlocks **that user's own** ring (`/var/keys/users/N`), never the system's. So today a keyring image opens only after an admin types `keyring unlock`, never "after log-in". The lid's run on a machine where someone is logged in fails the same way: `hibernate: no key for the image: the keyring is locked`, which battery-critical-1's boot shows.
2. **Resuming for whoever logs in would be a hole.** An image holds the whole machine: every session, the shell's history, the open files, whatever the user had on screen. If any log-in that unlocks a ring resumed it, bob logging in would bring back ann's session, with her rights. Windows and macOS resume to the locked session of the user who hibernated it, and so must TheTaaJ.
3. **The disk across a resume is already handled.** The boot that restores writes to the disk before the resume (its log-in writes `/var/session`, keyd its ring). power-5 kills and restarts the file service after RESUMED, so the resumed machine reads the disk as it now is, never its stale cache.

## The design proposed

**The image is the hibernated session's user's, sealed under their ring.**

- **Writing** (the lid, a flat battery). init reads `/var/session` (chooser-session-1: `user home/NAME` or `admin home/NAME`) and maps the name to the user's number (`users`). It starts `hibernate image --keyring --user N`. hibernate asks keyd `Hibernate { salt, user: N }` on keyring.hibernate. keyd answers K = HKDF-SHA256(user N's master key, `taaj hibernate v1`, salt), and only while user N's ring is unlocked. It is, because they are logged in.
- **Nobody logged in** (the lid closed at the log-in screen): the system ring's key, as today, if that ring is unlocked. If not, nothing is open and nothing can be lost: power is told no, and a flat battery switches the machine off (battery-critical-1's escalation).
- **The header says whose image it is.** A version 4 of `devices::hibernate`'s header adds the user's number as a covered field (in the tag). It says only that someone was logged in, which `/var/session` on the same disk says anyway.
- **Resuming.** At every boot, init starts `hibernate resume --keyring`, not waited for and supervised as any child:
  - no image, or a passphrase image: it ends at once ("nothing to resume");
  - a keyring image of user N: it asks keyd `WaitUnlocked { user: N }` on keyring.hibernate, and keyd answers when **user N** logs in;
  - it then says to the log-in's terminal `resuming your session from <time>`, asks `Hibernate { salt, user: N }`, opens the image, and resumes as power-4 and power-5 do.
  - Another user's log-in never opens it. The image waits until N logs in, or until an admin deletes it (`hibernate forget`, admin only: a step of its own).
- **keyd's side** (TheJat-WSL's, for their yes):
  - `Hibernate` takes a user number (0 the system ring);
  - keyring.hibernate also takes `WaitUnlocked` for a user's ring, answered when it unlocks;
  - still only on keyring.hibernate, whose sending end only init holds, as today;
  - the key never logged, wiped after the send.

| Decision | Proposed | Rejected, and why |
|---|---|---|
| Whose key | The hibernated session's user's ring | The system ring: no log-in unlocks it, and it would resume for anyone who unlocks it |
| When to resume | When that user logs in | At any log-in: hands one user's session to another |
| Who starts it | init, at boot, a run that waits on keyd | The log-in telling init: the shell would need a channel to init it has no other use for. keyd already knows when a ring unlocks |
| The disk | The restored machine's file service restarted (power-5) | Resuming before any write: the log-in itself writes |

## The steps, once agreed

1. keyd (TheJat-WSL): `Hibernate` with a user number; `WaitUnlocked` on keyring.hibernate; keyring's host tests.
2. `devices::hibernate` version 4 (the user's number, covered); host tests as hibernate-key-1's.
3. `hibernate image|resume --keyring --user N`; init's `/var/session` reading and its run at boot.
4. A boot test on a `hibernate-test` disk:
   - ann logs in, the lid's HIBERNATE, the image (version 4, user ann);
   - next boot: bob logs in and nothing resumes; ann logs in and her shell is back.

## Bugs

None (no code).

## Testing note

- A design only, with nothing built and no test. The boot test it will need (a `hibernate-test` disk) is in its steps above.
