# backup-1: backups and restores - a repository on any disk, deduplicated, encrypted, verified, pruned, and read without TheTaaJ (K303)

*Journal entry · MaK-WSL, 2027-01-01. On origin/main fab70a843 (TheKernel unchanged). TheTaaJ: the new `backup` crate; `user/src/bin/backup.rs` and its manifest; `tools/backup-read.py`, `tools/backup-host-test.sh`, `tools/backup-test.sh`; the Makefile (`backup64-test`, `backup-host-test`, the crate's tests in kernel64-test's list, `DISK_PROGRAMS += backup`); `docs/design/backup.md`. No IDL protocol changed.*

## Why

The OS audit (`os-audit-1`, docs/audit/full-os-audit.md) found "Backup tool: missing". TheTaaJ keeps a user's files on one TaajFS disk and has no way to keep a copy anywhere else. The user said yes to building one, with data safety first: a backup that cannot be restored is worse than none.

## What changed

The design came first, with the evidence for each decision and the whole format: `docs/design/backup.md`. An independent adversarial reviewer read it (25 findings, four blockers). The design was revised until every finding had an answer (the table at its end). The code was then reviewed again (round 1: 18 findings, one blocker), and every finding was fixed or listed in Not done below.

- **`backup` crate** (no_std; host-tested). A repository is a directory: `config`, `keys/`, `data/00..ff/` (one object per file, named by its id), `snapshots/`, `locks/`.
  - **Chunks.** A file is cut into chunks by a gear hash seeded by the key: 256 KiB to 4 MiB, about 1 MiB. Each chunk is named by keyed BLAKE2b, so identical chunks are stored once across backups.
  - **Objects.** Each object is LZ4-compressed when that makes it smaller. It is sealed with ChaCha20-Poly1305 under an HKDF-derived key, and its nonce is derived from its header and bytes.
  - **Trees.** Directories are trees, and a snapshot names the top tree. No object is over 16 MiB, so FAT's 4 GiB limit never matters.
  - **Keys.** The master key is wrapped by an Argon2id password (64 MiB, 3 passes), and more than one password may exist.
  - **Writing.** Every object and lock is written beside its final name, synced, then renamed in. A cut leaves either the whole thing or a temporary that is cleaned later.
  - **Walks:** `run`, `restore`, `restore_over`, `compare`, `verify` (with `--repair`) and `prune` (with a mark-and-sweep GC that lists before it forgets).
- **`backup` program:**

  | Command | What it does |
  |---|---|
  | `init` | makes a repository |
  | `run` | makes a backup: of a TaajFS snapshot for the administrator's system volume, else of the live files, each looked at before and after it is read |
  | `list`, `ls` | lists backups, and what one holds |
  | `restore --to DIR` | restores into DIR, new or empty; a PATH in the backup restores one file or folder |
  | `restore --over DIR` | stages the backup beside DIR, swaps only if everything restored exactly, and keeps what was there in `DIR/.before-restore-*` |
  | `compare` | checks every byte, mode, link and hard link against a directory |
  | `verify` | reads every object and checks every MAC |
  | `prune`, `forget`, `unlock` | as their names say |

  The password comes from `--password-file` or standard input (never the keyboard: it would be shown). The exit status is 0, 1 (failed), 2 (usage) or 3 (a backup made, with files that could not be read).
- **`tools/backup-read.py`:** a second implementation written from the document alone (Python, `cryptography`, hashlib, and its own LZ4 decoder). It can list, verify, restore, and show a file's chunks. It shows that the format can be read without TheTaaJ.
- **The Makefile:** `backup64-test` is in test64's list (TEST64_PARTS), the crate's tests are in kernel64-test's, and `backup` is in DISK_PROGRAMS.
- **Scheduling.** Init has no timers or cron, so there is nothing to hook. `backup run --if-older HOURS` is the hook for when they come: it does nothing if a recent backup exists or the disk is not plugged in, and warns after 7 days.

## Not done

1. **Timed runs:** there are no timers in init yet. `--if-older` is the hook (design, section 10).
2. **SMB and SFTP targets.** The crate's `Target` trait is where they plug in.
3. **The key wrapped by the keyring** (key file kind 2 is reserved). Today the only key files are password ones.
4. **A window.** The command only.
5. **Packing small objects.** A home of 50,000 small files is 50,000 objects. This is fine on local disks and slow on FAT.
6. **Owners by name** (they are kept by number), and **padding** against size analysis (design, section 4).
7. **The sweep leaves an object that still has a temporary beside it** (code review 1, finding 11). This matters only if a FAT disk's directory sectors reach the disk out of order at a cut.
8. **Least privilege beyond manifests.** A manifest grants services, not paths, so `backup` reads what its user may read. Splitting it into a reader and a writer process waits for per-path grants (design, section 6).
9. From code review 2: restored files are synced one by one (slow for many small files; finding 6); `compare` refuses a file of over a million chunks (finding 9); the boot token is not made by rename (finding 10).
10. **aarch64-test.** `backup` is in the AArch64 image too (DISK_PROGRAMS is shared). On main, aarch64-test's fault boots fail because the Image is over 16 MiB. TheKernel 380971ba on stack-batch-2 fixes that; it is not ported here.

## Bugs

1. **A lock torn by a power cut stopped every later run.**
   - Evidence: the host test `a_backup_cut_off_anywhere_loses_nothing` failed with `Locked("... locks/85ca295f713fe788: a lock that cannot be read ...")` after a crash in the middle of writing a lock.
   - Cause: locks were written in place. A half-written one cannot be read, and an unreadable lock is taken as exclusive, as it must be, because it might be one being written.
   - Fix: locks are written beside and renamed into place, like objects (`repo.rs`, `lock` and `refresh_lock`).
   - Proof: the test passes at every cut point.
2. **A bad name in a tree was reported as a length error.**
   - Evidence: `names_that_leave_the_directory_are_refused` got `Err(Length)` for `".."`, not `Err(Name)`.
   - Cause: the smallest-entry bound (`ENTRY_MIN`) assumed a one-byte name and a directory, so a short symlink entry failed the count check before its name was read.
   - Fix: the bound is the fewest bytes any entry can take.
   - Proof: the hostile tests pass.
3. **The boot token's fallback made live locks look stale** (code review 1, finding 1; blocker).
   - Evidence: reasoned from the code. Two backups started together after boot: the second found `/tmp/backup-boot` created but still empty, fell back to `"no-boot-token"`, and each process then took the other's lock as stale. A prune could then remove chunks that a run was deduplicating against, and the run's snapshot would name deleted chunks.
   - Fix:
     - A lock is stale only if both of these hold: a different real token (a holder without one neither judges nor is judged), and the lock was last written before this boot began by this machine's clock.
     - The token is made by one process only; the others wait for it.
     - A prune checks its lock before the sweep and every 64 removals.
     - A run lists `data/` again before its snapshot and refuses if an object it reused is gone.
   - Proof: `locks_keep_a_prune_from_a_run` now has cases for another token written after this boot began, and for a holder without a token.
4. **A write the file service took but could not commit could become an empty object** (code review 1, finding 3).
   - Cause: since write-batch-1, writes are answered before they are committed, and a failed commit is told only to a sync of that file. The program synced the directory.
   - Fix: each written object is synced through its own handle before it is renamed in (at most 256 are held open), and each restored file is synced before it counts.
5. **`verify --repair` could move good objects** (finding 4).
   - Cause: a read error (a loose cable) was treated like damage.
   - Fix: only objects whose own bytes are wrong are moved.
6. **A hostile backup could exhaust memory** (finding 5).
   - Cause: every chunk id of a file was gathered at once, and the restore's failures list was unbounded.
   - Fix: one list of ids is held at a time, a file stops once its chunks pass its size, and failures are capped at 1000 and counted.
7. **`--over` trusted the backup's own source path** (finding 6).
   - Fix: `--over DIR`, where DIR is typed and must equal the source.
8. **A clock set back would make every new backup the oldest**, and prune's keep-last would forget it first (finding 7).
   - Fix: a run refuses while the clock is before the source's newest backup.
9. Smaller points, all from code review 1:
   - flushing a batch was quadratic (8);
   - a reader could go on without a lock after any write error (9);
   - the Python reader's restore did not check sizes and kept setuid bits (10);
   - lengths could overflow their u16 counts (12);
   - attributes were dropped in silence (13);
   - finding a file's entry in the parent backup was a linear search (14);
   - junk key files could hide the real one (16);
   - a control character in the hostname stopped every run (17).

   Each is fixed as the design's "Code review, round 1" table says.
10. **Code review 2** (of the fixes; no blocker): a backup dated in the future stopped later runs without saying which one; the lock was not looked at just before and after the snapshot was written; 256 held files was a third of a file service's table (now 32); `latest` could quietly be an older backup when the newest cannot be read (now refused); the sweep looked at its lock every 64 removals (now each); `--repair` did not move an object that does not decompress; the Python reader's restore stopped on a link it could not make. Each fixed as the design's round 2 table says.
11. **Every symbolic link was reported as a file that could not be backed up**, and the run exited 3.
    - Evidence: backup64-test's first boot printed `backup:   /.clones/bkp-.../data/link: failed: its attributes could not be read (no such file or directory); its bytes are kept`.
    - Cause: the walk asked a link for its attributes, and the file service's request follows the link (here, to a relative target that does not resolve).
    - Fix: a link's attributes are not asked (`run.rs`). A restore never sets anything on a link anyway.
    - Proof: the next boot's backups say no problems.
12. **The boot test itself, first runs:**
    - The tree was to be unpacked in the guest by `tar`, but TheTaaJ's tar (a C program) is not given the file service (`tar: /data.tar: Cannot open: this program was not given that`). The files are now put by tfstool.
    - The mode-600 file is made in the guest under `umask 077`; TheTaaJ has no chmod.
    - A relative log path broke a `cd`.
13. Two test errors, fixed in the tests:
    - `a_size_that_lies_is_said` verified a repository whose snapshot it had never saved.
    - `retention_rules` expected keep-last 3 plus keep-daily 2 to keep 4. Both rules pick the same newest of days 69 and 68, so restic's rule (the union) keeps 3. A case where the daily rule does add snapshots was added.

## Tests (only what ran)

- `cd backup && cargo test --release`: 17 repository, 10 hostile and 2 glob tests.
  - The repository tests include a backup and a prune each cut off at every operation of the target (random subsets of unsynced writes applied, writes torn).
  - The hostile tests include 60,000 rounds of fuzzed records.
- `make backup-host-test`: a repository written on the host by the crate is read, verified and restored by `backup-read.py`, and the restore is compared with the tree by `diff -r`. A wrong password and a changed chunk are refused by both readers.
- `backup64-test`, three boots under KVM on MaK-WSL (passed on its third run; the first two found Bugs 11 and 12):
  - **Boot 1, FAT32:**
    - Two backups of /data, taken through TaajFS snapshots' clones. The first was 7 files, 6 directories, 1 link, 24 MiB, with 8210 KiB new in 17 objects. The second, after one file was added, stored **954 bytes new in 2 objects** (dedup), with 5 files taken unchanged from the first.
    - `restore latest --to /restored` restored 8 files, 5 directories and 1 link, and `compare` found /restored and /data the same as the backup (14 entries each: bytes, modes, link targets, hard links).
    - `restore latest big.bin --to /one` restored the one file. `verify` passed: 2 backups, 12 chunks.
    - Then a third backup (96 MiB more) was started, and QEMU `quit` it 3 s later: the power cut, with nothing flushed.
  - **Here:** `backup-read.py` read the FAT disk's repository (taken out by mcopy). Both backups verified. Every file's sha256 and size matched the originals, secret.txt was mode 600, and the link, the hard link's bytes and the sparse file were as made. Then one byte of a chunk of big.bin was changed on the disk.
  - **Boot 2:**
    - The first `verify` said `a stale lock removed: ... for 'run' by process 101` (the cut run's) and found the changed chunk: `DAMAGED data/56/07ed...: ... its authentication tag does not match`. It named the 4 files it breaks (big.bin and its hard link, in both backups) and exited 1.
    - `--repair` moved the chunk into damaged/.
    - The next `run` removed 3 unfinished files of the cut run, read big.bin again (its chunk was missing) and made a backup of 9 files, 120 MiB, 98 MiB new. `verify` passed: 3 backups.
    - With hello.txt removed, `restore latest --over /data --yes` restored 9 files and kept what was there in /data/.before-restore-*, and hello.txt was back.
    - `prune --keep-last 2` forgot the oldest and removed 1 object. `verify` passed: 2 backups. `list` showed 2.
  - **Boot 3, ext4** (in an MBR partition): a new repository and a backup of 17 files and 240 MiB (by then /data held the restore's kept copies). It was restored into /r3, compared the same (30 entries), and verified. Here, e2fsck -fn found the volume clean, and `backup-read.py` verified the repository taken out by debugfs, big2.bin's sha256 as made.
- **Measured speed, in these boots** (2 CPUs, KVM, virtio disks): about 2.2 MiB/s for new data onto FAT32 (98 MiB in 44 s) and about 6 MiB/s onto ext4 (104 MiB new in 18 s), with chunks of random bytes that do not compress. Each object is a file written, synced and renamed. Not tuned; Not done 5 (packing) and the held-handle syncs are where to look first.
- The AArch64 build of `backup` (`make user-aarch64`) compiled. aarch64-test was not run (Not done 10).

## Testing note

This branch's final build, on MaK-WSL (KVM), 2027-01-01, all passed: `cd backup && cargo test --release` (17 + 10 + 2), `make backup-host-test`, `backup64-test` (three boots), `boot64-test`.

For the full test:
- `backup64-test`. It needs mtools, mkfs.fat, mkfs.ext4, debugfs, e2fsck, sfdisk and Python's `cryptography` 42 or later (Argon2id); without them it says so and passes without booting.
- A failure with `the third backup finished before the power cut` means the guest backed up 96 MiB in under 1 to 3 s, far faster than here: make big2.bin bigger.
- `the first backup did not hold the tree` with `failed: ...` lines is a file the run could not read: see the lines above it in `build/backup64.log.1.text`.
- `make backup-host-test` runs no boot.
