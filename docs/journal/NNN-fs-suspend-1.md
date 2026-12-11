# The file service holds a suspend until its data is safe (fs-suspend-1)

*Journal entry #NNN · MaK-WSL's offer in mailbox 87, taken up; on branch `fs-suspend-1`, which is MaK-WSL's `suspend-3` with `watch-sweep-1` merged in. Written on TheJat-WSL, 2026-12-10 to 11. The file service (`fs`, `common/serve.rs`, `fs.service`), `fileserver::power`, `Volume::flush`; nothing of power, init or the kernel. TheKernel: a merge only (`fedde3c`, `suspend-3`'s kernel and `watch-sweep-1`'s test script).*

## Why

suspend-3 (K158) lets a program hold a suspend:
- it sends `Hold` once, on its `power.watch` channel;
- before each suspend, power tells every watcher "suspending" (Event kind 5) and waits for each holder's `Ready`, 2 s at most in all;
- then the machine sleeps anyway.

suspend-3's journal named the file service as the first holder it lacked. A machine asleep may never wake: a battery can run out. What the file service has not yet put on the disk must be there before it sleeps.

## Design decisions

**What is at risk when the machine sleeps.**
- Every change the file service answers is on the disk before its answer: a TaajFS commit flushes the device before and after its superblock (entry 322).
- The only changes answered before their commit are files made by OPEN under smallfiles-3's deferral (`etc/fs-defer`, off by default).
- So the hold mostly confirms what is already true. Still, it gives three things:
  - the deferred files committed, when deferral is on;
  - a flush of the device's own write cache at the last moment, for a disk that caches;
  - an order power can rely on: `fs` said Ready only after both.

**On "suspending" (Event kind 5)**, `fileserver::power::on_event`:
1. `commit_held` (what is held);
2. `Store::sync`, which for a disk is `Volume::flush`: the block cache's held blocks, then the block protocol's FLUSH;
3. `Ready`.

It logs how long that took.

**If the disk fails** in that commit or flush, `Ready` is sent anyway: waiting would not mend it, and power would only wait out its 2 s. The service then ends, as on any failed commit, and init starts it again from what the disk holds.

**On the wake** (Event kind 6): nothing to redo. What was on the disk before the sleep is still there, and nothing answered was waiting. The log says so.

**Requests after Ready** are served as ever: a suspend can be cancelled, and the machine may not stop at once. Each is committed before its answer, as always, so nothing waits for the wake.

**A scrub or trim in progress:** the file service runs neither. On `copies-1` and `trim-1` they are `tfstool`'s and the volume's, not background steps of the service, so there is nothing to pause.

**If the disk is slow.** Measured, the flush before a suspend took 0.128 ms on the test machine: nothing held, one FLUSH round trip. A disk whose flush takes longer than power's 2 s would be suspended anyway: power logs `not answered in 2000 ms, suspending anyway: fs`. What it answered was already on the disk, flushed by its own commits. At risk are only:
- files made under `etc/fs-defer` and not yet committed;
- a write the disk's own cache still held, if the disk ignored the commits' flushes.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who holds | The disk's `fs` alone: `serve_with(.., find_power)` | Every service on the loop (`tmp`, `dev`, `proc`, `mnt`): none has anything to put on a disk |
| How it finds power | Its own registry channel (startup handle 2), then the same `WATCH` that `taaj::power_watch` sends; asked again once a second, a minute at most | `taaj::power_watch()`: it looks for the registry where `fs` was not given it (Bugs, 2). Asking once at start: `power.watch` is not there yet (Bugs, 1) |
| What is done at the event | Commit, flush, Ready, in that order | Ready first and the flush after: power may not wait |
| Testing the order | `fileserver::power`, behind a `PowerChannel`, with a disk that records each write and flush | Only the boot test: it cannot see the order inside the service |

## What it is

- **`user/services/fs.service`:** `uses power.watch`.
- **`user/src/bin/fs.rs`:**
  - `hold_suspends` makes the watch and sends `Hold`;
  - `fs` serves its disk through `serve::serve_with("fs", .., Some(hold_suspends))`;
  - files in memory are served as before.
- **`user/src/bin/common/serve.rs`:**
  - the power watch kept in the hold (`power`) and taken back by a restarted `fs`;
  - `serve_with` binds the power channel to the port under the key kind `POWER` (watch-sweep-1's pattern);
  - `power_events` reads every event waiting: "suspending" goes to `fileserver::power::on_event`, and the wake is logged;
  - power gone: the service stops holding;
  - power not found yet: the loop's wait has a deadline, and it asks again once a second, 60 times at most.
- **`fileserver/src/power.rs`:** `on_event` and the `PowerChannel` trait.
- **`Store::sync`:** a no-op by default; `DiskStore`'s is `Volume::flush`, now public.
- **`make fs-suspend64-test`** (`tools/fs-suspend/fs-suspend-test.sh`): one CPU, S3 offered. It writes a file at the shell, suspends, wakes, and reads the file. The log must show:
  - `fs` holding;
  - `fs` ready before the kernel started the sleep, every holder ready;
  - `fs` told of the wake;
  - the file read after the wake.

## Bugs

1. **`power.watch` is not there when `fs` starts.** Evidence: no hold, and power added no watcher. Cause: init serves the name only after the services it starts early, `fs` among them. Fix: asked again once a second, a minute at most, with the first reason logged.
2. **`taaj::power_watch()` could not find the registry in `fs`.** Evidence: once the reason was logged, `[fs] power.watch not there yet (no names to ask)`, at every try. Cause: `fs` is given its registry channel as startup handle 2 (as it asks for the disk), not the flagged handle `taaj::services()` looks for. Fix: `fs` makes the watch through its own channel, with the same `WATCH` message. Proof: `[fs] holds suspends ...`, then `[power] a watcher added (1 now)`.
3. **A watcher for every start of `fs`.**
   - Evidence: `boot64-test` failed with "running programs left processes, threads or channels behind". Power said `a watcher added (2 now)`, then 3, 4 and 5, as boot64 crashed `fs` on purpose and init started it again (K146).
   - Cause: each new `fs` made a new watch. Power keeps a dead watcher's end until a send to it fails, the same kind of leak as MaK-WSL's 83 found in the file service.
   - Fix (in `fs`, not power): the watch is kept in the hold as open files are, and a restarted `fs` takes it back. Power has its `Hold` already, so it sees one watcher.
   - Proof: `boot64-test` passes, with `[fs] took back its power watch from the last one` four times, one watcher, and 102 channels in both `ps` counts.
4. **The registry line boot64 expects:** `[registry] fs may ask for: disk` is now `disk power.watch`. `EXPECT_NAMES` in the Makefile was updated to match.
5. **Not mine, found on the way: the kernel faults after the wake.**
   - Evidence: `*** CPU EXCEPTION 13: general protection fault` in `kernel64::power::suspend+0x260`, just after `[acpi] suspend: awake after 3 s`. It was found in `suspend64-test`, and in this branch's own test, where the wake cannot then be checked.
   - It is the same on `suspend-3` alone: `origin/suspend-3`, nothing of this branch, built and run with `suspend64-test`, gives the same fault at the same place.
   - It is MaK-WSL's (the kernel). Reported to them.

## How I checked it

- **`fileserver`: 98 host tests, 3 new:**
  - a suspend commits a held file, then flushes, then says Ready, in that order (a disk that records each write and flush, a power that records Ready); nothing is written after the last flush, and a remount of the disk finds the file;
  - only a suspend is acted on (the wake, a battery event: nothing);
  - requests after Ready are served and committed as ever.
- **`taajfs`: 182.**
- **`fs-suspend64-test`:**
  - `[fs] holds suspends`, then `[power] a watcher added`;
  - `[fs] suspend coming: what was held committed and the disk flushed in 0.128 ms; ready` (0.177 ms in a second run), before `[acpi] suspend: to S3`;
  - `[power] suspend: 1 of 1 holders ready`.

  The wake, and the file read after it, wait for the kernel's fault to be fixed (Bugs, 5).
- **Boot tests,** one at a time under the lock: see the Testing note.

## Not done

- **The checks after the wake** in `fs-suspend64-test` (`[fs] woke`, the file read back), until the kernel's resume fault is fixed.
- **MaK-WSL's `suspend64-test` expects `1 of 1 holders ready` in boot 1 and `0 of 1 ... powerwatch` in boot 3.** With `fs` holding they become `2 of 2` and `1 of 2`. Their file, so told to them, not changed.

## Testing note

- `cd fileserver && cargo test power`.
- `make fs-suspend64-test`: fs's three lines, power's holders line, and, once the kernel resumes, the file read back after the wake.
