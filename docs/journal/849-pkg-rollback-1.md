# An update that does not come up is rolled back by itself (pkg-rollback-1)

*Journal entry #849 · MaK-WSL/sched, 2026-12-15. On `combined-m2-1` (26bde10b79). J102's hook in init, claimed in mail 190; M3 asks for "a rollback that works after a failed boot". TheJat-WSL's mail 185 gives init's automatic rollback to MaK-WSL.*

## Why

`pkg update` (J102, TheJat-WSL's `update-1`) switches the whole set of packages at once and keeps the old set until `pkg confirm`, and `pkg rollback` puts the old set back. But only by hand. If the new set kept the machine from starting (a service that cannot run with it, a hang, a crash), nobody could reach a shell to type `pkg rollback`. The A/B kernels (K132) already handle this for the kernel: a new kernel is tried once and is marked good only when init comes up. Packages needed the same rule.

## What changed

### `pkg::switch` (host-tested)

Two new steps, each a few writes, RENAMEs or removes, ordered so that a cut anywhere is safe:
- **`at_boot(disk)`**, at each start:
  - no set kept: nothing to try (`Settled`). Marks left by a rollback or confirm are removed;
  - a set kept and the set in use already came up once (`packages/boot.good` holds its list): `Settled`;
  - a set kept and `packages/boot.tried` there: the start before tried this set and never came up. The set kept is put back with one RENAME, as `pkg rollback` does, and then the marks are removed (`RolledBack`);
  - otherwise: `boot.tried` is written, holding the list in use (`Trying`).
- **`came_up(disk)`**: the list in `boot.tried` is written as `boot.good.new`, renamed to `boot.good`, and then `boot.tried` is removed. The tried list is used, not the list in use by then, so an update made during the trial is tried at the next start.
- **`switch()`** now removes `boot.good` first. Every set put in use is tried at the next start, even one that came up before (bug 1).
- A set that came up stays kept until `pkg confirm`: `pkg rollback` still goes back by hand.

### `pkgboot`, a new program built into the kernel

- `pkg` is 700 KB, lives only on the disk, and carries keys and the network: init cannot start it, and should not need it. `pkgboot` is 68 KB: `pkg::switch` and the files, nothing else. It is built in, as `kernels` is (K132), so it runs whatever the disk holds, on every CPU.
- Its namespace has `files` alone. `at_boot` runs once the file service has mounted the disk, a moment after init's `started:` line, and before the shell is ready. It asks for `files` directly, not through `taaj::file_service`, which would also ask for every mount and leave five "not in its namespace" lines in the log at each start.
- It refuses to run unless init started it (the arguments' channel stays open). Started from a shell, it says to use `pkg rollback`.
- On a locked disk (K109) it waits, once a second, until a log-in unlocks it.
- It logs `[pkgboot] the updated set is being tried (...)`, `[pkgboot] the start before tried the updated set and never came up: back to the set before (...)`, and `[pkgboot] the updated set came up: ...`. On a settled start it says nothing.
- The shared `Disk` adapter moved from `pkg.rs` to `user/src/bin/common/pkgdisk.rs`, for both programs.

### init

- Starts `pkgboot` before the services, unless init itself was started again (`recovering`). The registry answers its lookup of `files` at once: init registers every service's names before starting any, and the requests wait in the channel until fs runs.
- Says **"up"** at the point where it marks the kernel good (`start_kernels`), under the same rule: not in a `recovery` start and not when init was started again. One "booted good" point for the kernel and the packages, as TheJat-WSL asked in mail 185.
- `pkgboot` then waits **15 s** (`BOOT_GRACE_SECONDS`) before calling `came_up`, so a set that breaks soon after the start is rolled back too.
- At a clean shutdown (`shut_down`, before the services stop) init says **"now"** with a channel for the answer, and waits at most 2 s. Switching off inside the grace is not a failure.
- A crash, a hang, a power cut, init started again, or a recovery start never reaches "up" (or never ends the grace), so the next start rolls back.
- `pkgboot`'s channel is a plain one, not kept by keeper. If init is started again, `pkgboot` sees it close and does not mark the set, as the kernel is not marked good then either.

## Bugs

1. **An update to a set that had come up before was never tried** (found by the new boots in `update64-test`, first run).
   - Evidence: boot 9 on x86_64 printed no `[pkgboot]` line. The test waited for `updated set is being tried` until stopped.
   - Cause: boot 7 marked hello 2.1.0's set as come up (`boot.good`). Boot 8 rolled back by hand, then ran `pkg update /repo2` again, which put the same list in use. `at_boot` compared `boot.good` with the list in use, found them equal, and called the start settled. The mark belonged to an earlier update, not this one.
   - Fix: `switch()` removes `boot.good` before it changes the list. If the machine is cut off after that removal, the set in use is only tried once more.
   - Proof: the host test `the_same_update_again_is_tried_again` (tried, then rolled back when the start does not come up), and `update64-test`'s boot 9 (below).

2. **`pkgboot` took init's "up" for its program's name, so a start that came up was never marked by the grace** (found by `update64-test`'s second run).
   - Evidence: boot 9 on x86_64 printed `[pkgboot] the updated set is being tried`, then nothing for 90 s, and `pkgboot` had not exited. Boot 7 had passed, but only through init's "now" at `poweroff`.
   - Cause: `pkgboot` read its arguments with `taaj::arguments()`. That calls `command_line`, which reads up to *three* messages from the arguments' channel: the arguments, the program's name and file, and the environment. init sent the arguments and one empty message, expecting two. On a channel that stays open, the third read waited, and took init's "up" when it came. `pkgboot` then waited for an "up" that had already been eaten.
   - Fix: `pkgboot` reads the arguments' channel itself. The first message is the arguments, and only "up" and "now" count after it. Anything else is passed over, and a closed channel (started from a shell) is refused before the disk is touched. init sends the arguments alone.
   - Proof: `update64-test`'s third run (below): boot 9's `came up` comes by itself, 15 s after init's "up", on both CPUs.

3. **`boot64-test` expected the shell's names without k109-2's two** (not this branch's change, found by its boot test; on `combined-m2-1` and `k109-2` too).
   - Evidence: `FAIL: no output matching "^keys display init ... power.watch imaged\s*$"`. The shell's `registry list` ended `... power.watch imaged files.unlock files.slots`.
   - Cause: k109-2's bug 5 gave init the `files.unlock` and `files.slots` pairs, and the shell those names: login runs in the shell and unlocks the disk through them. The Makefile's `EXPECT_NAMES` was not updated, and `boot64-test` was not among the tests run on k109-2 or `combined-m2-1`.
   - Fix: the two names added to `EXPECT_NAMES`.
   - Proof: `boot64-test` passed (below).

4. **init kept its end of `pkgboot`'s channel after `pkgboot` had ended** (found by `boot64-test`).
   - Evidence: `FAIL: running programs left processes, threads or channels behind`. The first `ps` showed `27 processes, 33 threads, 146 channels`, the last `... 145 channels`. In between, the test crashes init and it is started again (pid 367 in the last table).
   - Cause: init held `PKG_BOOT` until a shutdown. At a start with nothing to try, `pkgboot` ends at once, so init held a channel with no other end. The init started again does not start `pkgboot`, and holds one channel fewer.
   - First fix, not enough: at "up", init closed its end if the send failed. But "up" is sent as soon as the services are spawned, while `pkgboot` still waits for the file service, so the send succeeded and the leak stayed (146 and 145 again).
   - Fix: init's main loop waits on the channel too, while `pkgboot` runs (`WATCHED_OWN` 8 to 9). `pkgboot` never sends on it, so a wake means it has ended, and init closes its end. The check at "up" stays, for when it has ended by then.
   - Proof: `boot64-test` passed (below).

## The test

`update-test.sh` (`update64-test`) has six more boots per architecture, on the same disk, after the three it had. `/repo2` has hello 2.1.0 (index 2):

| boot | what | checked |
|---|---|---|
| 4 | `pkg update /repo2` | no `[pkgboot]` line (confirmed before); hello 2.1.0 in use; the old set kept |
| 5 | QEMU quit from its monitor as soon as `pkgboot` says it is trying the set: a power cut well inside the grace | `being tried (base 1.1.0, hello 2.1.0)`; never `came up`; `boot.tried` on the disk |
| 6 | the next start | `never came up: back to the set before (base 1.1.0, hello 2.0.0)` before anything was typed; `pkg list` shows hello 2.0.0 and no set kept; then `pkg update /repo2` again |
| 7 | tried, then `poweroff` at once | `being tried`, then `came up`, then `stopping the services`, in that order; no `boot.tried` left |
| 8 | the next start | no `[pkgboot]` line (settled); `pkg list` still shows the kept set; `pkg rollback` by hand still works; `pkg update /repo2` again |
| 9 | tried, and left running past the grace | `being tried`, then `came up` by itself; `boot.good` on the disk |

Host tests in `pkg/src/switch/tests.rs`: an update tried once and kept once it came up; a start that never came up rolled back at the next; no update, nothing tried; an update during a trial tried at the next start; a stale `boot.tried` never rolling back a later update untried; the same update again tried again; and a cut at every step of a trial start with its coming up, and of a rolling-back start with its collection. After each cut, three more starts must find a whole set (the old or the new) and end settled.

## How I checked it

2026-12-15, under KVM (x86_64) and TCG (AArch64):

| | |
|---|---|
| `cd pkg && cargo test --features audited` | 59 passed |
| `update64-test`, first run | x86_64's boots 1-8 passed; boot 9 found bug 1, and the run was stopped |
| second run, bug 1 fixed | x86_64's boot 9 failed: `never saw "[pkgboot] the updated set came up"` (bug 2) |
| third run, both fixed | **passed**, 256 s, both CPUs. Boot 9: `being tried`, then `came up` by itself (x86_64 log lines 349 and 370, AArch64 293 and 308). No "not in its namespace" lines from `pkgboot` |
| `aarch64-test` (no disk) | passed |
| `boot64-test`, first run | failed: the shell's names (bug 3) |
| `boot64-test`, after bug 3's fix | failed: the leak check (bug 4) |
| `boot64-test` + `update64-test`, bug 4's first fix | `boot64-test` failed again: 146 and 145 channels |
| `boot64-test` + `update64-test`, bug 4 fixed | **both passed**, 845 s together (with `smp64-test` first). 145 channels in the first `ps` and the last |
| control: `at_boot` with its rollback taken out (`&& false`) | **failed** as it should, 163 s: x86_64's boot 6 `never saw "[pkgboot] the start before tried the updated set and never came up: back to the set before (base 1.1.0, hello 2.0.0)"` |

## Not done

- **In a start that rolls back, the packages service may read the newer set first.** It re-reads the list when it changes, so it switches to the old set moments later. Making the packages service wait for `pkgboot` would close that gap.
- **The power button or a reset within 15 s of a start counts as a failed start**, and rolls back the update. A clean `poweroff` or `reboot` does not.
- **A recovery start rolls back an update tried at the start before.** That is the point when the normal start failed, but it also happens if the recovery entry is chosen by hand.
- The kernel's A/B mark and the packages' mark are two files with one rule. One shared "booted good" record would need TheKernel's `boot.state` format changed.

## Rows

- J102's row (era-26) says what is on this branch.
- **K277 and K278** were done in entries 368 (`sched-19`) and 369 (`sched-21`), but their rows still read open. Corrected, and both taken out of `sched`'s lane in `docs/lanes.md`.
- **K227** (system information) is done by its own row (checked 2026-12-15), but still sat in `devices`' lane. Taken out. `tools/lanes-check.py` passes.

## Testing note

- `update64-test` boots each CPU nine times on one disk. Boot 5 is cut off on purpose: the script watches the log for `updated set is being tried` and sends `quit` to QEMU's monitor (`LOG.monitor`, there because the boot has KEYS). Both boot scripts make that socket, so the cut works the same on x86_64 and AArch64.
- Boot 9 waits up to 90 s (`see~~`) for `came up`, which comes 15 s after init's "up". On a slow host that is still well inside the wait.
- A `[pkgboot]` line in a boot that should be settled (boots 4 and 8) is a failure: a settled start says nothing.
