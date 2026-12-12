# The night's batch 5, built (night-b5)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-11, the test night. Asked for by the coordinator. On `night-b4` (0a83508d, TheKernel ee565cd, TheBootloader d7f804a), which holds batches 1 to 4. This is `docs/merge-plans/order.md`'s batch 5 (branch `night-order`, 70a45efe): TheJat-WSL's other file systems and small files, with their merge notes from mailbox posts 34 to 36, and their branches queued since post 34 whose base is in batch 4 or 5.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3, so each "keep both" was checked against the base. After each step `tools/marker-check.py` and `tools/lanes-check.py`; after each IDL change `make idl` then `make idl-check` (clean each time).

1. **`exfat-1`, `exfat-2`, `exfat-3`, `ext4-1`, `ntfs-1`.** The kernel was already in. Only `tools/coverage.py`'s crate list: night-b4's (with `gdbremote`), then `fat`, `ext4`, `ntfs`, one per step.
2. **`longnames-stores-1`** (TheKernel 370297f).
   - TheKernel's `kernel64/scripts/mnt-test.sh`: the keys keep both, so the 100-character names (cat, cp, mv, rm) and then night-b4's `ls /mnt/made`, `df`, `df /mnt /tmp`.
   - `idl/files.idl`: night-b4's requests (Space to Resize), and the Answer's comment says `25 NameTooLong`. The generated `protocols/` files from `make idl`.
3. **`smallfiles-1`**: no conflicts.
4. **`smallfiles-2`**, by TheJat-WSL's note:
   - `user/src/bin/common/serve.rs`: the scrub's and trim's wait (night-b4), then `times.lap(TOP)` and `times.done`; after a group, `tell_lives(...)`, then `times.lap(UPKEEP)`.
   - `user/src/bin/fs.rs`: `let mut region = Region::new(...); let discards = region.discard_info(); match DiskStore::mount(Cache::new(region, cache_blocks()))`. The note says `region.discards()`; night-b4's method is `discard_info()`, so that name.
   - The book's quotes (chapters 08 and 10): below.
5. **`smallfiles-3`** (files made answered before their commit):
   - `taajfs/src/cache.rs`, `device.rs`: both, so night-b4's `read_medium`, `discard`, `discards`, `blocks`, then `cache_counts`.
   - `serve.rs`: `use` with both `Access` and `Opened`; the times' line and `done(name, misses)`; the wait is the sooner of a scrub's or trim's step (at once) and the held files' commit (`wait.into_iter().chain(deferred).min()`).
   - When that wait ends with no request: the held files are committed (as smallfiles-3 does), then `scrub_step` and `trim_step`. So a step that ends the wait early also commits the held files then, and a scrub or trim step always runs on a committed volume, as before. The conservative choice: a held commit may come sooner than `DEFER_TICKS` while a scrub runs.
6. **`watch-sweep-1`** (TheKernel 87273a0).
   - `serve.rs`: the watches are `fileserver::watch::Watchers` (theirs: each watch's channel bound to the port under `WATCH`, swept when full). The live queries (J113, night-b4's snap-1) stay as they were, with `send_on` and their own `Liver`. After a group: `service.watchers.tell(...)`, then `tell_lives(...)`.
   - Bug 1 below.
7. **`smallfiles-4`** (queued after `watch-sweep-1`): `serve.rs`'s `times.done(name, cache_counts())` (theirs) with the merged wait.
8. **`write-whole-1`** (after `scrub-steps-1`, batch 4): `fileserver/src/nodes.rs` keeps both sides' tests, inside one closing brace of the tests module; `files.idl` gains `WriteWhole 107`. Bug 2 below.
9. **`cp-big-1`**: the Makefile keeps both targets, `smallfiles64-test` then `cpbig64-test`.
10. **`cp-big-2`**: `files.idl` gains `ReadIntoAt 108`.
11. **`fread-big-1`**: `libc/programs/clib.c`'s `main` calls `job_control()` and then `big_reads()`.
12. **`clib-count-1`**: no conflicts.

**TheJat-WSL's newer branches, where they went:** `smallfiles-4`, `write-whole-1`, `cp-big-1`, `cp-big-2`, `fread-big-1` and `clib-count-1` are here (bases in batches 4 and 5). `fat-short-1`, `ntfs-2` and `ntfs-3` are not: they carry `mnt-usb-1`, `fat-case-1` and `ext4-2` (batch 11), so they go into batch 11, after `ext4-2`.

**The file protocol after this batch:** statuses to 25 NameTooLong; version-2 requests 99 to 104 (night-b4), 107 WRITE_WHOLE, 108 READ_INTO_AT. 105 and 106 are left for `locks-1` (batch 7).

**The book's quotes.** Each quote in a conflict was set again against the merged file: where its block is found once, there; where the quote elides (`// ...`), its first and last lines followed from night-b4's file to the merged one. 27 in chapter 10, 6 in chapter 08 (over smallfiles-2 and -3). Quotes outside the conflicts were left alone, as in night-b4.

**The startup handles** (night-b1's fix: the scheduler group is not a numbered handle; `taaj::startup_group()`). Audited: no line here adds a read of a startup handle by number, or a list of the handles a program holds. `fs` and `mnt` read 0 to 2 as before (`startup_handle` skips the group); `fsbench`, `watchcheck`, `cp`, `play` and C's programs use the file library or libc's `_start`.

## Bugs

1. **The live queries were not told of a held commit.**
   - Evidence: in the merged `serve.rs`, the commit made when the wait ends (smallfiles-3's files made, committed on their own) called `tell_watchers` only. The group's commit calls both.
   - Cause: smallfiles-3 was written before J113's live queries (night-b4), so its new commit path knew only the watches.
   - Fix: `tell_lives(...)` after `service.watchers.tell(...)` on that path too, with a comment.
   - Proof: `cargo check` of `user` (x86-64, AArch64, RISC-V). Not booted: `livecheck` in the night's tests runs the live queries.
2. **`taajfs`'s `Volume::device()` twice.**
   - Evidence: `cargo check` of `user`, E0592: duplicate definitions with name `device` (`taajfs/src/volume.rs`).
   - Cause: smallfiles-3 and write-whole-1 each added the same function at different places. Git merged both without a conflict, and wedged one's doc comment between `into_device`'s comment and its function.
   - Fix: one `device()`, its comment naming both uses; `into_device` has its own comment back.
   - Proof: `taajfs`' host tests and the `user` checks pass (Testing note).

3. **`write-whole-1`'s test expected the old status for a long name.**
   - Evidence: `fileserver`'s host test `a_whole_write_is_one_commit_and_refused_as_a_write`: left `NameTooLong`, right `BadName`.
   - Cause: write-whole-1 was written before `longnames-stores-1`, which made a name over 255 bytes `NameTooLong` (25) for every request. The test says "refused as WRITE is", and WRITE now says 25.
   - Fix: the test expects `NameTooLong`, as WRITE.
   - Proof: `fileserver`'s 145 host tests pass.

- **`coverage` failed in the batch's full test: `ntfs` 14.2% (floor 90), `fileserver` 85.3% (floor 88).**
  - *Evidence:* `test64`'s `coverage`, 2026-12-12, on MaK-WSL. The same log has `ntfs-check: mkntfs is not installed ... not checked`.
  - *Cause:* the machine, not the batch. `ntfs`'s tests make volumes with `mkntfs` and fill them through `ntfs-3g`; `fileserver`'s NTFS tests do too. Without those programs the tests skip themselves and pass, and the lines they would run are not counted. The batch was built on TheJat-WSL, which has them.
  - *Fix:* `ntfs-3g` and `exfatprogs` installed on the machine that tests. Unpacking the package is not enough: without root, `ntfs-3g` mounts only as the installed program, which is setuid root. The floors are left as they are.
  - *Proof:* with both installed (the user, 2026-12-12), on the same commit's tests: `ntfs` 90.9%, `fileserver` 90.1%, both above their floors.
- **`uefi-place64-test`: "with no place=random the kernel was not at its linked place, physical 0x100000, but at '0x1900000'".**
  - *Evidence:* the boot's own log: the kernel is 7470 KiB (0x74b818), so from 0x100000 it ends at 0x84b818, and the memory map has 0x800000-0x808000 as ACPI NVS. The batch before, 7130 KiB, ended 38 KiB below 0x800000.
  - *Cause:* the test, not the loader. OVMF keeps memory from 0x800000 up, so a kernel of more than 7 MiB cannot be at its linked place there. The loader asks for each place 2 MiB further up and took the first one free, as K135 made it to; the kernel ran from it and passed its self-tests.
  - *Fix:* `uefi-place-test.sh` reads the memory map the kernel prints. With nothing the firmware keeps in the kernel's way, the kernel must be at its linked place, as before. Otherwise it must say it was moved, and be clear of everything the firmware keeps.
  - *Proof:* the new check run on five logs: this boot's and night-b4's pass, and three altered ones are refused (moved and not said; put over the firmware's memory; moved with nothing in the way). The boot is in the batch's next test64.
- **`gui64-test`: "disk-room: build/gui64.log.disk has 158 blocks free of 4096".**
  - *Evidence:* the message; no other test disk made in that run is near the 160 asked for, but `logspace64`'s, which is filled on purpose.
  - *Cause:* that disk has five applications and the site on top of every program, and the programs grew with the batch.
  - *Fix:* 24 MiB for that disk alone.
  - *Proof:* the rule checks the disk where it is made; the boot is in the batch's next test64.

- **`taajfs` fell to 94.9% under coverage (floor 95) with `taajfs-cov-speed-1`.**
  - *Evidence:* the batch's third full test, and the same figure measured again by itself. Before, 95.0%.
  - *Cause:* it stood just above its floor, and the smaller rounds reach a few lines fewer.
  - *Fix:* two tests of TheJat-WSL's `taajfs-tests-1` (efe48455), unchanged, which merges later: a B-tree whose nodes are put together wrongly, and a names tree damaged under a change, are refused with the reason.
  - *Proof:* `tools/coverage.py taajfs`: 95.2%.

- **`riscv64-test`'s fault boots were stopped after a second.**
  - *Evidence:* fault-page, fault-null and fault-stack failed in the batch's second full test, and fault-nx in its retry, each with a log that just stops ("terminating on signal 15"). fault-nx's kernel was built at 18:43:53 and its log ended at 18:43:54, where the test should wait up to 120 s.
  - *Cause:* the script starts QEMU in the background with its output to the log, and looks in the log at once. The shell empties the file in the child, so the first look can come before that and read the last run's log, which has the line it waits for. It needs an old log, so a first run in a clean tree never shows it.
  - *Fix:* the old log is removed before QEMU starts, in `riscv64-test.sh`, and in `riscv64-disk-test.sh`, `riscv64-pci-test.sh` and `loongarch64-test.sh`, which wait in the same way. The other scripts that start QEMU themselves did it already.
  - *Proof:* the start of a background command and the first look at its log, 1000 times with an old log in place, 48 busy loops running beside it: the old way read the old log 167 times, with the log removed first 0; on an idle PC 0 both ways, which is why a test by itself passes. The changed loop boots fault-null, fault-nx and fault-stack four times each, all passed. `riscv64-test` whole is in the batch's next test64.

- **`aarch64-gui-test`: "counter was told Enter came up, but its down went to the terminal (K116)", three times running.**
  - *Cause and fix:* known: `focus-check-1`, which is in batch 8. The check took any Enter up for the fault, and some waits were met by an older line. Its kernel commit (561d52a, scripts only) is brought forward to this batch, as the test no longer passed on its retry.
  - *Proof:* `aarch64-gui-test` by itself with it: passed; and in the batch's next test64.

`taajfs-cov-speed-1` (TheJat-WSL) was merged in here, so that the rest of the queue has it. Under coverage only (`TAAJ_COVERAGE`, set by `tools/coverage.py`), taajfs's longest tests run fewer rounds and the crate is built at opt-level 1: 883 s of CPU to 315 s on TheJat-WSL, with its lines still at 95% or more. `cargo test` in `kernel64-test` runs them whole, so every cut is still tested on every night.

## Risks

- **`serve.rs` is joined by hand from four branches** (smallfiles-2 to -4, watch-sweep-1) on night-b4's scrub, trim and live queries. The tests that cover it: `taajfs`, `scrub`, `trim`, `livecheck`, `watchcheck`, `mnt64-test`, `smallfiles64-test` (not in test64).
- **`mnt-test.sh` (TheKernel) types more keys:** the long names and the `df` lines in one boot, within its 150 s (x86-64) and 200 s (AArch64).
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning (`Format`).
- **`libc`:** checked for x86-64 and AArch64.
- **Host tests:** `protocols` 41, `taajfs` 289 (one warning in a test from TheJat-WSL's branches: an unneeded `mut`), `fileserver` 145, `fat` 44, `ext4` 8, `ntfs` 7, `tfstool-rs` 12.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`; `tools/ready-check.py --full` under the test lock.
- **The night's boot tests** (order.md): their journals' (exFAT, ext4, NTFS, long names, small files, watch sweep, write-whole, cp-big); `boot64-test`, `aarch64-test`, `mnt64-test`, `longnames64-test`; `kernel64-test` (the host tests).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b4`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict; no test of this batch writes a disk size in.
