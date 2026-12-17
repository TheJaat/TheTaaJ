# A hibernated session resumed only at its own user's log-in (k245-user-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-16. On `full-1216` (b687268aa), which holds TheJat-WSL's `k245-keyd-1` (keyd's HibernateUser and WaitUser, keyring protocol 4). K245's resume after log-in: steps 2 to 4 of the design (entry `868-k245-resume-design-1.md`). The user's yes of 2026-12-16: "yes, start with K245 hibernate".*

## Why

A keyring image (hibernate-key-1) was sealed with the system ring's key. No log-in unlocks that ring, so the image could not be resumed after a log-in, and resuming it for whoever logged in would hand one user's session to another. The design (entry `868-k245-resume-design-1.md`, agreed with TheJat-WSL in mails 211, 212 and 307) seals the image with the hibernated user's own ring and resumes it only when that user logs in.

## What is new

- **Image version 4** (`devices::hibernate`): `Source::User(N)`. Byte 52 is 3, and bytes 54 to 58 hold the user's number, covered by the header's tag as the rest is. An image changed to name another user, or the system ring, fails its check. `opens_with` accepts only that user's ring: not another user's, not the system's, not a passphrase. Versions 2 and 3 read as before.
- **`hibernate image --keyring`** reads who is at the keyboard (`/var/session`, chooser-session-1) and that user's number (`/etc/users`):
  - a user: the image is sealed with their ring (keyd's `HibernateUser`), version 4;
  - nobody logged in: the system ring, version 3, as before;
  - an administrator: **no image**. An administrator's session has no ring of its own yet (users-4's Not done), and the system ring is not unlocked by a log-in and would resume for anyone. It says so, and init stays on;
  - a session file that is not one, or a user not in `/etc/users`: no image, rather than another ring's.

  **A change from the design:** `hibernate` reads the session itself, instead of init passing `--user N`. init stays smaller, and the run cannot be handed a wrong user.
- **`hibernate resume --keyring`**, which init starts at every boot (not on a restart of init, nor in a recovery start):
  - no image: it ends at once and says nothing;
  - a passphrase image: left alone, as before;
  - a user's image: it asks keyd `WaitUser` and says `/var/hibernate holds bob's session: it is resumed when bob logs in`. Another user's log-in does not answer it. At that user's log-in it asks `HibernateUser`, opens the image and resumes as power-4 does.
  - When keyd lets go of the wait: if the user is no longer in `/etc/users` (retired), their ring and the only key are gone. The image is removed and that is said (TheJat-WSL's 211, point 3). Otherwise keyd was started again, and the wait is asked for again after 2 s.
- **init** starts the resume at boot without asking the file service anything (bug 3), and restarts the drivers itself after a resume of its own run (bug 4).
- **`hibernate-user64-test`** (in `TEST64_PARTS`), 3 boots on one CPU:
  1. `power.button=hibernate`, and users ann (an administrator) and bob.
  2. ann's session: the button gives no image, and the machine stays on. Then bob's session: a shell variable set, the button pressed, the image sealed with bob's ring (version 4), and the machine switched off.
  3. ann logs in first and nothing is resumed. bob logs in: his session is back with its variable, the drivers are restarted by init, and a file is written and read back.

## Bugs

1. **`power` kept the default action when settingsd answered late** (hibernate-user64, boot 2: `power.button=hibernate` was kept, yet the press switched the machine off).
   - Evidence: `[power] settingsd did not answer the watch of power.* in time`, then `button: power.button - on a press: off`, and `[settings] ready: 2 settings` only later. One CPU, a slow start.
   - Cause: power kept the unanswered watch, but its reads of the settings had timed out too, and a watch reports only what changes after it. A kept value stayed at the default until changed again.
   - Fix: an unanswered watch is let go and looked for again with the retry power already had for a settingsd that went away. Each look does the watch and the reads together.
   - Proof: `settingsd did not answer the watch ... looking again in 2 s`, then `settingsd is back`, and the press then asked init to hibernate (boots 2 and 3).
2. **An administrator's session gave no image without saying why** (`the user's ring is locked (they are not logged in)` for a logged-in ann).
   - Cause: the log-in opens no ring for an administrator (users-4's Not done), so keyd answered LOCKED.
   - Fix: `hibernate` says that an administrator's session has no ring of its own yet, and makes no image (above). The test checks it.
3. **init stood still asking the file service whether there was an image** (the first try of init's side: `[init] whether a hibernation image is on the disk could not be asked: Unreachable(TimedOut)`).
   - Cause: fs's own start waits on init: it takes back what it kept (K146) through init's hold channel. init was waiting on fs at the same moment, so both stood until the question timed out.
   - Fix: init asks nothing. It starts `hibernate resume --keyring`, which ends at once without an image and says nothing, so an ordinary boot's log gains no line. No test matches process numbers (checked).
4. **After a resume of its own `hibernate` run, init could not restart the drivers, and would have switched the machine off.** This was hibernate-key-1's keyring path, never boot-tested until now.
   - Evidence: after `hibernate: resumed`, no `restarted after the resume` line, and the disk did not answer.
   - Cause: in the image, init was waiting for the run it had started (`hibernate_by_keyring`), and the run asked init to restart the drivers: neither could go on. Had the run ended with 0, init would have read it as "the image is written" and switched the resumed machine off.
   - Fix: the keyring run ends with `taaj::HIBERNATE_RESUMED_EXIT` (10) after a resume, and init restarts the drivers itself (`restart_after_resume`, as the shell-started run asks it to). The passphrase path is unchanged.
   - Proof: `[init] resumed from the hibernation image: restarted after the resume: blk fs e1000 net`.
5. **After a resume by a boot younger than the snapshot, the kernel's clock stood still.** TheKernel: `clock.rs`.
   - Evidence: after the resume, the dump's tick count was the snapshot's exactly (`at tick 10382`, made at 103824 ms), with fs and the shell `sleeping until` times already past. The write after the resume never finished.
   - Cause: `resume_at` set `START` to "the new boot's counter less the snapshot's time". On a boot that had run less time than the snapshot's uptime, that went below zero and wrapped, and the clock read 0 until the counter caught up. The tick count only rises, so it seemed stopped, and every sleeper stood still. Had the rate been refined, the clock would have read the rebased line instead, and moving `START` would have done nothing at all.
   - hibernate64 never saw this: its image is made at 9 s of uptime, and the boot that resumes it has run longer.
   - Fix: `resume_at` moves the rebased line (now, the snapshot's time, the rate as it was) in both cases.
   - Also: the local APIC's timer is started again from now (`rearm_this_cpu`, as after S3). Its next tick was remembered as a count of the old boot's TSC.
   - A first fix moved only the rebased line when the rate was refined. It was not refined here (KVM states it), so the clock still stood still (two runs).
   - Proof: hibernate-user64-test passed, the file written and read after the resume.
6. **Every AArch64 boot said `[init] could not start hibernate: NotFound`.** Found by full-1218's test64 (TheJat-WSL, mail 268): aarch64-power-test failed with "something failed" on `build/aarch64/power.log.off:287`.
   - Cause: the resume start (bug 3's fix) runs at every boot, and AArch64's image has no `hibernate`. The power test counts every `[init] could not` line as a failure. The resume was boot-tested only on x86, where the program is there.
   - Fix: `start_hibernate` takes `say_missing`. The resume tried at boot passes false and is quiet about `NotFound`: a system without the program can have written no image. An asked-for hibernate (the power button, the lid) still says it.
   - Proof: aarch64-power-test passes on full-1218 with the fix (MaK-WSL, 2026-12-17, full-1218-mak-fix-1 at 72276f455: 25 s), and its log has no `[init] could not` line.
7. **A press before power's next look at settingsd still used the default** (bug 1 again, by another road). Found by full-1218's test64 on TheJat-WSL: hibernate-user64 failed with "an administrator's session was not refused", because the machine switched off instead.
   - Evidence (TheJat-WSL's `hibernate-user64.log.second`, mail 269), in order: `[power] settingsd did not answer the watch of power.* in time - the defaults until it does; looking again in 2 s`, `[power] button: power.button - on a press: off`, `[settings] ready`, `[login] user 1000 logged in`, `[power] the power button was pressed - telling init`, `[init] the power button was pressed: switching off`. Only after that: `[power] settingsd is back: power.* watched again`.
   - Cause: bug 1's fix looks for settingsd again on a timer (2 s at first). settingsd was up, and the test pressed the button inside those 2 s. power acted on `settings.button`, still the default `off`, while the machine was set to `hibernate`.
   - Fix (`power.rs`, at the press): if `power.*` is not watched, power looks for settingsd now, before acting (the watch and the reads, at most three half-second waits). Answered: it acts on the setting, and says `settingsd is back (looked at the press)`. Unanswered: the default, as before, since the button must work without settingsd.
   - Proof: hibernate-user64-test, power64-test and aarch64-power-test pass with the fix (8ca3cf7dc, TheKernel 7c70076: 239 s, 26 s and 112 s; hibernate64-test too, 87 s). The race itself was not reproduced here: hibernate-user64-test passed on this machine without the fix too (72276f455, 169 s), since settingsd answered in time. The log above is the case the fix covers, step by step.
8. **bash could not parse `hibernate-test.sh` or `hibernate-user-test.sh`** (found by TheJat-WSL while fixing the same thing in keyring-test.sh, mail 269).
   - Evidence: `bash -n hibernate-test.sh`: `line 100: unexpected EOF while looking for matching '"'`. dash (`/bin/sh`, what the Makefile runs) parses it.
   - Cause: `: "${TFSTOOL:?TFSTOOL must name the host's tfstool}"`. bash reads the apostrophe in the word of `${VAR:?WORD}` as a quote even inside double quotes. The same mistake as k14-bridge-prt-1's bug 2 in prt-test.sh, where dash went wrong too.
   - Fix: no apostrophe in the word (`the tfstool of the host`), with a comment saying why. hibernate-test.sh is hibernate-key-1's; fixed here with its sibling.
   - Proof: `bash -n` and `sh -n` pass on both; with TFSTOOL unset, bash now stops at the script's own checks.

## Not done

- The resume needs one CPU (power-4), so a real PC with more cores refuses it, as before.
- `resuming your session` is said in the log, not on the log-in's screen: the run has no screen.
- An administrator's session cannot be hibernated until administrators have rings of their own (users-4's Not done, TheJat-WSL's).
- A retired user's image is removed. That path is not boot-tested (the test would need a fourth boot with `userdel`). The code follows keyd's own let-go (forget_waiters_of).

## Testing note

- Automated: `hibernate-user64-test` (new, in TEST64_PARTS); `devices`' host tests (`a_users_image_names_them_and_opens_only_with_their_ring`); and, for what these changes touch, hibernate64, hibernate64-uefi, thermal64, power64, suspend64, users64, keyring64, boot64 and kernel64-test.
- By hand: on a test disk (`hibernate-test` on it), as bob, `setting set power.button hibernate` as an administrator first, then press the power button. At the next boot, log in as another user (nothing is resumed), then as bob (his session is back).
