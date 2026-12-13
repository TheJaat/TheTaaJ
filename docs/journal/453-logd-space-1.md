# The system log never takes the last of the disk (logd-space-1)

*Journal entry #453 · MaK-WSL/boot (Track D), 2026-12-10. The bug was found by TheJat-WSL's soak harness (`soak-1`, its Bugs 2, and TheJat-WSL's mailbox message 13). logd is MaK-WSL's service. Built on `main`.*

## What was missing

logd keeps the system log in `/var/log/system.log`, up to `FILE_MAX` (1 MiB). Then it turns that file into `system.log.1` and starts a new one: 2 MiB in all, however small the disk.

TheJat-WSL's 14-minute soak ran on a 12 MiB test disk with about 1 MiB free after its packages. From minute 11, every write on the disk failed with "the file system is full": killcheck's, append's and logd's own. TaajFS did right: it refused each write and lost nothing it had acknowledged. The fault was logd's: the system log, a service's bookkeeping, took the last free space, and every program that needed it was refused.

## What was done

**logd gives space back when the disk is full** (`user/src/bin/logd.rs`):
- When the file service refuses a write to the log with `Full`, logd (`give_back`):
  - drops `system.log.1`;
  - from then on keeps one file of at most half of what it held, and no older file (`Budget`, at least `FILE_MIN`, 64 KiB);
  - drops the current file too if it is over that limit;
  - writes the lines once more.
- It says so on the serial line: `[logd] the disk is full: the system log gave back its older file, and keeps at most N KiB from now on`.
- A later full disk, even one that other programs filled, halves it again, down to 64 KiB.
- Only the log's own files are touched. Any lines that still cannot be written are in the kernel's serial log.

**Why it reacts rather than plans.** The goal is to keep about 10% of the disk free before any write is refused. That needs the file service to say how much is free. TheJat-WSL's `df-1` adds that request (SPACE, request 35), but it is not in `main` yet. Until it is, logd cannot see the free space and acts on the first refusal instead. "What is left" has the next step.

**A test that reproduces the bug and shows the fix:**
- `logcheck flood KIB` writes KIB KiB of lines into the kernel's log. It fills the disk in seconds rather than in eleven minutes.
- `scripts/logspace-test.sh` (`make logspace64-test`, in `test64`):
  1. fills a test disk on the host until 300 blocks (1.2 MiB) are free, as on the soak's disk;
  2. boots;
  3. floods 1.5 MiB, 16 KiB at a time with a pause logd waits out (`logcheck flood 1536 16`). Small batches fill the disk to its last block, as a running system's log does;
  4. writes and reads a file, and copies a 51 KiB program twice (100 KiB: room a program needs, not scraps between blocks);
  5. checks the last log line and `/var/log`.

## How it was checked

Under the test lock, on MaK-WSL (KVM), on `main`'s 12 MiB test disk (272 blocks free after its files), the same test was run on the same build twice: once with `main`'s logd and once with this branch's.
- **Before (`main`'s logd): FAIL.** `[logd] could not write /var/log/system.log: the file system is full`, then `cp: /copy1: the file system is full` and `cp: /copy2: the file system is full`. This is the soak's bug, in about a minute.
- **After: `logspace64-test passed`.** `[logd] the disk is full: the system log gave back its older file, and keeps at most 370 KiB from now on`; both copies were written (`51272  copy1`, `51272  copy2`), the file read back, and `log` still showed logcheck's last line.

## Bugs

The first runs of the new test failed for reasons of the test's own, each fixed before the runs above:
- **`logcheck flood 3072` wrote 1024 KiB.** It called `taaj::arguments()` twice, and the arguments come on a channel: the second call found nothing and fell back to the default. Now they are read once, as every other program does.
- **The test's expected text and the `ls` columns were wrong.** `write FILE TEXT` puts TEXT in FILE, and `ls` prints the size before the name.
- **One 3 MiB burst did not reproduce the bug.** logd took it in a few big batches, and the old logd's first refused append left about 1 MiB free, so the copies fitted, before and after alike. The soak's log grew a little at a time. Hence the paced flood.
- **The disk was not filled.** `main`'s 12 MiB disk already has less free than the 300 blocks the script fills down to; it fills only a bigger disk.

The bug itself:

1. **logd's system log filled a small disk** (found by TheJat-WSL's soak, `soak-1` Bugs 2).
   - **Evidence:** the soak's log said "the file system is full" for every write from minute 11 of 14, on a 12 MiB disk; `system.log` was 438851 bytes, plus `system.log.1`. Reproduced here in about a minute (BEFORE above).
   - **Cause:** the log's size was fixed at 2 MiB (two files of `FILE_MAX`), and logd did not react to a full disk.
   - **Fix:** `give_back`, above.
   - **Proof:** the same test, after.

## What is left

- **Keep 10% free before any write is refused,** with `df-1`'s SPACE request once it is merged. logd would ask how much is free before each turn-over and set its limit from that.
- **The crash reports** (`/var/log/crashes`) are small, one file each, and not capped either. A machine that crashes programs in a loop could fill a disk with them. The same budget could cover them.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `logcheck flood 64` | `logcheck: flood: N lines, 64 KiB, written to the kernel log`; then `log -s logcheck -n 2` shows the last two flood lines |
